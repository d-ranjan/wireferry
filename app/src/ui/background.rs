//! Things that run beside the window and report back: the Windows Firewall
//! check in Settings → Network, and the Test button next to "Play a sound".
//! `wake` asks the window to show the result.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lanshare::firewall;
use lanshare::model::lock;

/// Asks the window to fill itself in again, from any thread.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Whether LANShare's firewall rules are in place for a pair of ports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FirewallStatus {
    #[default]
    Checking,
    Allowed,
    NotAllowed,
    /// The rules are being replaced (the UAC prompt may be showing).
    Applying,
}

#[derive(Default)]
struct State {
    /// Ports `status` is for; `None` checks again on the next look.
    ports: Option<(u16, u16)>,
    status: FirewallStatus,
    /// Result of the last [`FirewallCheck::allow`], reported once.
    outcome: Option<&'static str>,
}

/// Firewall status, kept up to date by background threads that run netsh
/// (it takes a moment, and replacing rules waits for the UAC prompt).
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

    /// The status for these ports. Starts a check when they differ from the
    /// last ones; `wake` is called when it finishes.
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

    /// Replace the rules for these ports (shows the UAC prompt), then check again.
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
                Ok(()) if allowed => "LANShare is allowed through Windows Firewall",
                Err(e) if e == "cancelled" => "Windows Firewall wasn't changed",
                _ => "Couldn't change Windows Firewall",
            });
            drop(s);
            wake();
        });
    }

    /// What the last [`Self::allow`] achieved, once, for a toast.
    pub fn take_outcome(&self) -> Option<&'static str> {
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

/// The state of the last sound test. Clones share it.
#[derive(Clone, Default)]
pub struct SoundTest(Arc<Mutex<(SoundTestState, Option<Instant>)>>);

impl SoundTest {
    /// Play the sound now; `wake` is called when it has finished.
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
            let played = lanshare::sound::play();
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
