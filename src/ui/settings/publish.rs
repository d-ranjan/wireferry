//! Settings → Updates, shown on the update master only: the update it hands
//! out, and publishing a new one on a background thread (the installer is
//! copied and hashed).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{self, RichText};
use egui_phosphor::regular as icon;
use lanshare::model::{Shared, lock};
use lanshare::update;

use super::pages::{label, rows};
use crate::ui::Action;
use crate::ui::style::Palette;
use crate::ui::widgets::chip_button;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Step {
    #[default]
    Idle,
    Publishing,
    /// This version was just published.
    Published(String),
    /// Why publishing didn't work.
    Failed(String),
}

#[derive(Default)]
struct State {
    /// The version handed out, if any.
    published: Option<String>,
    step: Step,
}

/// The update handed out and the last publishing. Clones share it.
#[derive(Clone, Default)]
pub struct Publisher(Arc<Mutex<State>>);

impl Publisher {
    /// Knowing the update published so far.
    pub fn load() -> Self {
        let published = update::published().map(|p| p.release.version);
        Self(Arc::new(Mutex::new(State {
            published,
            step: Step::Idle,
        })))
    }

    /// Publish `installer`; `ctx` is repainted when that has finished.
    pub fn start(&self, shared: Arc<Shared>, installer: PathBuf, ctx: &egui::Context) {
        {
            let mut s = lock(&self.0);
            if s.step == Step::Publishing {
                return;
            }
            s.step = Step::Publishing;
        }
        let (state, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = match shared.update_master.get() {
                Some(master) => master.publish(&installer),
                None => Err("This PC can't publish updates.".into()),
            };
            let mut s = lock(&state);
            s.step = match &result {
                Ok(package) => {
                    let version = package.release.version.clone();
                    s.published = Some(version.clone());
                    Step::Published(version)
                }
                Err(e) => Step::Failed(e.clone()),
            };
            drop(s);
            // This PC updates to it too (the update screen follows).
            if let Ok(package) = result {
                update::after_publishing(&shared, package);
            }
            ctx.request_repaint();
        });
    }

    pub fn published(&self) -> Option<String> {
        lock(&self.0).published.clone()
    }

    pub fn step(&self) -> Step {
        lock(&self.0).step.clone()
    }

    /// Pretend this was published and how the last publishing went (screenshots).
    #[cfg(test)]
    pub fn set(&self, published: Option<&str>, step: Step) {
        let mut s = lock(&self.0);
        s.published = published.map(String::from);
        s.step = step;
    }
}

pub fn updates(ui: &mut egui::Ui, publisher: &Publisher, pal: &Palette, actions: &mut Vec<Action>) {
    let step = publisher.step();
    rows(ui, "updates", |ui| {
        label(ui, "Published update", "Every PC updates to it.", pal);
        let published = publisher.published();
        ui.label(
            RichText::new(published.as_deref().unwrap_or("None yet"))
                .size(14.5)
                .color(pal.text),
        );
        ui.end_row();

        label(
            ui,
            "Publish update",
            "Choose the new LANShare-Setup file.",
            pal,
        );
        if step == Step::Publishing {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(16.0).color(pal.sub));
                ui.label(RichText::new("Publishing…").size(13.5).color(pal.sub));
            });
        } else if ui
            .add(chip_button(icon::PACKAGE, "Choose…", pal.accent))
            .clicked()
        {
            actions.push(Action::PublishUpdate);
        }
        ui.end_row();
    });
    let (glyph, color, text) = match step {
        Step::Published(version) => (
            icon::CHECK_CIRCLE,
            pal.accent,
            format!("LANShare {version} is published. Every PC will update to it."),
        ),
        Step::Failed(why) => (icon::WARNING_CIRCLE, pal.danger, why),
        Step::Idle | Step::Publishing => return,
    };
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).size(16.0).color(color));
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(color)).wrap());
    });
}
