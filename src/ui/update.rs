//! The update screen: while an update waits to be installed, it is all the
//! window shows (docs/updates.md#the-update-screen).

use egui::{self, RichText};
use egui_phosphor::regular as icon;
use lanshare::update::Install;

use super::Action;
use super::style::Palette;
use super::widgets::pill;

pub fn update_screen(
    ui: &mut egui::Ui,
    version: &str,
    install: &Install,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 2.0 - 150.0).max(24.0));
        super::widgets::logo(ui, 84.0);
        ui.add_space(20.0);
        ui.label(
            RichText::new("LANShare needs to update")
                .size(26.0)
                .strong()
                .color(pal.text),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("Version {version} is ready."))
                .size(15.0)
                .color(pal.sub),
        );
        ui.label(
            RichText::new("LANShare can be used again once it has been updated.")
                .size(15.0)
                .color(pal.sub),
        );
        ui.add_space(28.0);
        let waiting = match install {
            Install::Idle | Install::Failed(_) => None,
            Install::WaitingForTransfers => Some("Waiting for transfers to finish…"),
            Install::Starting => Some("Waiting for Windows…"),
            Install::Started => Some("Updating…"),
        };
        match waiting {
            Some(text) => {
                ui.add(egui::Spinner::new().size(20.0).color(pal.sub));
                ui.add_space(8.0);
                ui.label(RichText::new(text).size(15.0).color(pal.sub));
            }
            None => {
                if ui
                    .add(pill(icon::ARROW_CIRCLE_UP, "Update now", pal))
                    .on_hover_text("Windows asks for permission once")
                    .clicked()
                {
                    actions.push(Action::InstallUpdate);
                }
            }
        }
        if let Install::Failed(why) = install {
            ui.add_space(14.0);
            ui.label(RichText::new(why).size(13.5).color(pal.danger));
        }
    });
}
