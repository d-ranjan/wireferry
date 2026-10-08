//! The Test button next to "Play a sound" in Settings → Receiving: the sound
//! plays on a background thread, and the button shows how it went.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lanshare::model::lock;

/// How long "Played" stays on the button.
const SHOW_PLAYED: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SoundTestState {
    #[default]
    Idle,
    Playing,
    Played,
    /// Windows couldn't play anything (no audio device, for instance).
    Failed,
}

/// The state of the last test. Clones share it.
#[derive(Clone, Default)]
pub struct SoundTest(Arc<Mutex<(SoundTestState, Option<Instant>)>>);

impl SoundTest {
    /// Play the sound now; `ctx` is repainted when it has finished.
    pub fn play(&self, ctx: &egui::Context) {
        {
            let mut s = lock(&self.0);
            if s.0 == SoundTestState::Playing {
                return;
            }
            *s = (SoundTestState::Playing, None);
        }
        let (state, ctx) = (self.0.clone(), ctx.clone());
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
            ctx.request_repaint();
            // Back to "Test" once "Played" has been shown.
            ctx.request_repaint_after(SHOW_PLAYED);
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
