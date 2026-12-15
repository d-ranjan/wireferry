//! The firewall check in Settings → Network and the sound Test button run
//! beside the window; `wake` asks the window to show the result.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wireferry::firewall;
use wireferry::model::lock;

/// From any thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FirewallStatus {
    #[default]
    Checking,
    Allowed,
    NotAllowed,
    /// The UAC prompt may be showing.
    Applying,
}

#[derive(Default)]
struct State {
    /// Ports `status` is for; `None` checks again on the next look.
    ports: Option<(u16, u16)>,
    status: FirewallStatus,
    /// Reported once.
    outcome: Option<String>,
}

/// Kept up to date by threads that run netsh: it takes a moment, and
/// replacing rules waits for the UAC prompt.
#[derive(Clone, Default)]
pub struct FirewallCheck(Arc<Mutex<State>>);

impl FirewallCheck {
    /// Check again on the next look, unless the rules are being replaced.
    pub fn refresh(&self) {
        let mut s = lock(&self.0);
        if s.status != FirewallStatus::Applying {
            s.ports = None;
        }
    }

    /// Starts a check when the ports differ from the last ones.
    pub fn status(&self, ports: (u16, u16), wake: &Wake) -> FirewallStatus {
        let mut s = lock(&self.0);
        if s.status != FirewallStatus::Applying && s.ports != Some(ports) {
            s.ports = Some(ports);
            s.status = FirewallStatus::Checking;
            let (state, wake) = (self.0.clone(), wake.clone());
            std::thread::spawn(move || {
                let allowed = firewall::is_allowed(ports.0, ports.1);
                let mut s = lock(&state);
                if s.ports == Some(ports) && s.status == FirewallStatus::Checking {
                    s.status = status_of(allowed);
                }
                drop(s);
                wake();
            });
        }
        s.status
    }

    /// Shows the UAC prompt, then checks again.
    pub fn allow(&self, ports: (u16, u16), wake: &Wake) {
        {
            let mut s = lock(&self.0);
            s.ports = Some(ports);
            s.status = FirewallStatus::Applying;
        }
        let (state, wake) = (self.0.clone(), wake.clone());
        std::thread::spawn(move || {
            let result = firewall::allow(ports.0, ports.1);
            let allowed = firewall::is_allowed(ports.0, ports.1);
            let mut s = lock(&state);
            s.status = status_of(allowed);
            s.outcome = Some(match result {
                Ok(()) if allowed && cfg!(windows) => {
                    format!("{} is allowed through Windows Firewall", wireferry::NAME)
                }
                Ok(()) if allowed => {
                    format!("{} is allowed through the firewall", wireferry::NAME)
                }
                Err(e) if e == "cancelled" && cfg!(windows) => {
                    "Windows Firewall wasn't changed".into()
                }
                Err(e) if e == "cancelled" => "The firewall wasn't changed".into(),
                _ if cfg!(windows) => "Couldn't change Windows Firewall".into(),
                _ => "Couldn't change the firewall".into(),
            });
            drop(s);
            wake();
        });
    }

    /// Once, for a toast.
    pub fn take_outcome(&self) -> Option<String> {
        lock(&self.0).outcome.take()
    }
}

fn status_of(allowed: bool) -> FirewallStatus {
    if allowed {
        FirewallStatus::Allowed
    } else {
        FirewallStatus::NotAllowed
    }
}

/// How long "Played" stays on the button.
pub const SHOW_PLAYED: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SoundTestState {
    #[default]
    Idle,
    Playing,
    Played,
    /// Windows couldn't play anything (no audio device, for instance).
    Failed,
}

/// Clones share it.
#[derive(Clone, Default)]
pub struct SoundTest(Arc<Mutex<(SoundTestState, Option<Instant>)>>);

impl SoundTest {
    pub fn play(&self, wake: &Wake) {
        {
            let mut s = lock(&self.0);
            if s.0 == SoundTestState::Playing {
                return;
            }
            *s = (SoundTestState::Playing, None);
        }
        let (state, wake) = (self.0.clone(), wake.clone());
        std::thread::spawn(move || {
            let played = wireferry::sound::play();
            *lock(&state) = (
                if played {
                    SoundTestState::Played
                } else {
                    SoundTestState::Failed
                },
                Some(Instant::now()),
            );
            wake();
            // Back to "Test" once "Played" has been shown.
            std::thread::sleep(SHOW_PLAYED);
            wake();
        });
    }

    pub fn state(&self) -> SoundTestState {
        let mut s = lock(&self.0);
        if s.0 == SoundTestState::Played && s.1.is_some_and(|at| at.elapsed() >= SHOW_PLAYED) {
            *s = (SoundTestState::Idle, None);
        }
        s.0
    }
}
