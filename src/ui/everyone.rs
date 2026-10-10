//! Send to everyone, on the update master only: the button above the device
//! list and its dialog (docs/updates.md#send-to-everyone).

use egui::{
    self, Align, Align2, Color32, FontId, Frame, Id, Layout, Margin, RichText, Sense, Shadow,
    Stroke, TextEdit, Vec2, vec2,
};
use egui_phosphor::regular as icon;

use super::Action;
use super::composer::MAX_MESSAGE_CHARS;
use super::style::Palette;
use super::widgets::{chip_button, pill};

/// The button under the search field.
pub fn everyone_button(ui: &mut egui::Ui, pal: &Palette, actions: &mut Vec<Action>) {
    Frame::new()
        .inner_margin(Margin {
            left: 12,
            right: 12,
            top: 2,
            bottom: 6,
        })
        .show(ui, |ui| {
            if ui
                .add(chip_button(icon::MEGAPHONE, "Send to everyone", pal.accent))
                .clicked()
            {
                actions.push(Action::OpenEveryone);
            }
        });
}

/// The dialog: a message, or files or a folder, for every device.
/// `devices` is how many there are; `offline` how many of them get it later.
pub fn everyone_modal(
    ctx: &egui::Context,
    text: &mut String,
    devices: usize,
    offline: usize,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let frame = Frame::new()
        .fill(pal.card)
        .corner_radius(16)
        .inner_margin(Margin::same(24))
        .shadow(Shadow {
            offset: [0, 10],
            blur: 32,
            spread: 0,
            color: Color32::from_black_alpha(90),
        });
    let response = egui::Modal::new(Id::new("everyone"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(440.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                ui.painter()
                    .circle_filled(rect.center(), 20.0, pal.accent.gamma_multiply(0.14));
                ui.painter().text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon::MEGAPHONE,
                    FontId::proportional(20.0),
                    pal.accent,
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Send to everyone")
                        .size(17.0)
                        .strong()
                        .color(pal.text),
                );
            });
            ui.add_space(12.0);
            let who = match (devices, offline) {
                (0, _) => "There are no devices to send to yet.".to_string(),
                (1, 0) => "Goes to the one device on the list.".to_string(),
                (n, 0) => format!("Goes to all {n} devices on the list."),
                (n, 1) => format!(
                    "Goes to all {n} devices on the list. The one that is offline gets it \
                     when it's back online."
                ),
                (n, off) => format!(
                    "Goes to all {n} devices on the list. The {off} that are offline get it \
                     when they're back online."
                ),
            };
            ui.add(egui::Label::new(RichText::new(who).size(13.0).color(pal.sub)).wrap());
            ui.add_space(14.0);

            Frame::new()
                .fill(pal.header)
                .corner_radius(10)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(text)
                            .hint_text("Message")
                            .frame(Frame::NONE)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY)
                            .char_limit(MAX_MESSAGE_CHARS),
                    );
                });
            ui.add_space(16.0);

            let can_send = devices > 0;
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if ui
                        .add_enabled(can_send, chip_button(icon::FILES, "Files…", pal.accent))
                        .clicked()
                    {
                        actions.push(Action::EveryoneFiles);
                    }
                    if ui
                        .add_enabled(
                            can_send,
                            chip_button(icon::FOLDER_SIMPLE, "Folder…", pal.accent),
                        )
                        .clicked()
                    {
                        actions.push(Action::EveryoneFolder);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let has_text = !text.trim().is_empty();
                        let send = ui.add_enabled(
                            can_send && has_text,
                            pill(icon::PAPER_PLANE_RIGHT, "Send", pal),
                        );
                        if send.clicked() {
                            actions.push(Action::EveryoneText(text.trim().to_string()));
                        }
                        let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(17)
                            .min_size(vec2(0.0, 34.0));
                        let r = ui.add(cancel);
                        super::widgets::hover_ring(ui, &r, pal);
                        if r.clicked() {
                            actions.push(Action::CloseEveryone);
                        }
                    });
                },
            );
        });
    if response.should_close() {
        actions.push(Action::CloseEveryone);
    }
}

/// What the toast says after sending to everyone.
pub fn sent_text(sending: usize, waiting: usize) -> String {
    let devices = |n: usize| match n {
        1 => "1 device".to_string(),
        n => format!("{n} devices"),
    };
    match (sending, waiting) {
        (0, 0) => "There was no device to send to".into(),
        (s, 0) => format!("Sending to {}", devices(s)),
        (0, 1) => "1 device gets it when it's back online".into(),
        (0, w) => format!("{w} devices get it when they're back online"),
        (s, 1) => format!(
            "Sending to {}; 1 more gets it when it's back online",
            devices(s)
        ),
        (s, w) => format!(
            "Sending to {}; {} more get it when they're back online",
            devices(s),
            w
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::sent_text;

    #[test]
    fn the_toast_says_who_gets_it_now_and_later() {
        assert_eq!(sent_text(3, 0), "Sending to 3 devices");
        assert_eq!(sent_text(1, 0), "Sending to 1 device");
        assert_eq!(sent_text(0, 2), "2 devices get it when they're back online");
        assert_eq!(sent_text(0, 1), "1 device gets it when it's back online");
        assert_eq!(
            sent_text(2, 1),
            "Sending to 2 devices; 1 more gets it when it's back online"
        );
        assert_eq!(
            sent_text(4, 2),
            "Sending to 4 devices; 2 more get it when they're back online"
        );
    }
}
