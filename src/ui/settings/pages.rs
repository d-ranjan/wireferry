//! The Settings pages. Each edits the draft; nothing is stored until Save.

use egui::{
    self, Align2, Color32, FontId, Margin, RichText, Sense, Stroke, StrokeKind, TextEdit, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::config::{Accent, Appearance, KeepHistory, Visibility};

use super::draft::SettingsDraft;
use super::firewall::{FirewallCheck, firewall_card};
use super::sound_test::SoundTestState;
use crate::ui::Action;
use crate::ui::style::{Palette, hex};
use crate::ui::widgets::{chip_button, number, toggle};

/// Width of the description column on settings pages.
const LABEL_W: f32 = 220.0;

pub fn general(ui: &mut egui::Ui, draft: &mut SettingsDraft, pal: &Palette) {
    rows(ui, "general", |ui| {
        label(ui, "Device name", "How other devices see this PC.", pal);
        ui.add(
            TextEdit::singleline(&mut draft.name)
                .desired_width(176.0)
                .background_color(pal.header)
                .margin(Margin::symmetric(10, 7)),
        );
        ui.end_row();

        label(ui, "Save files to", &draft.dir, pal);
        if ui
            .add(chip_button(icon::FOLDER_OPEN, "Change…", pal.accent))
            .clicked()
            && let Some(dir) = rfd::FileDialog::new()
                .set_directory(&draft.dir)
                .pick_folder()
        {
            draft.dir = dir.display().to_string();
        }
        ui.end_row();

        label(ui, "Keep history", "Applies from the next start.", pal);
        egui::ComboBox::from_id_salt("keep_history")
            .selected_text(draft.keep_history.label())
            .width(140.0)
            .show_ui(ui, |ui| {
                for option in KeepHistory::ALL {
                    ui.selectable_value(&mut draft.keep_history, option, option.label());
                }
            });
        ui.end_row();

        label(
            ui,
            "Start when I sign in",
            "Starts hidden in the tray.",
            pal,
        );
        toggle(ui, &mut draft.autostart, pal);
        ui.end_row();
    });
}

pub fn receiving(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    sound_test: SoundTestState,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    rows(ui, "receiving", |ui| {
        label(
            ui,
            "Ask before receiving",
            "Accept or decline each incoming transfer.",
            pal,
        );
        toggle(ui, &mut draft.ask_before_receiving, pal);
        ui.end_row();

        label(
            ui,
            "Ask for PCs not in contacts",
            "Always ask before receiving files from a PC that isn't one of your contacts.",
            pal,
        );
        toggle(ui, &mut draft.ask_unverified, pal);
        ui.end_row();

        match sound_test {
            SoundTestState::Failed => label_tinted(
                ui,
                "Play a sound",
                "No sound could be played. Check the speakers and volume.",
                pal.danger,
                pal,
            ),
            _ => label(
                ui,
                "Play a sound",
                "For new messages and incoming files.",
                pal,
            ),
        }
        ui.horizontal(|ui| {
            toggle(ui, &mut draft.sound, pal);
            ui.add_space(8.0);
            let button = match sound_test {
                SoundTestState::Idle => chip_button(icon::SPEAKER_HIGH, "Test", pal.accent),
                SoundTestState::Playing => chip_button(icon::SPEAKER_HIGH, "Playing…", pal.sub),
                SoundTestState::Played => chip_button(icon::CHECK, "Played", pal.accent),
                SoundTestState::Failed => chip_button(icon::SPEAKER_SLASH, "Test", pal.danger),
            };
            let playing = sound_test == SoundTestState::Playing;
            if ui.add_enabled(!playing, button).clicked() {
                actions.push(Action::TestSound);
            }
        });
        ui.end_row();

        label(
            ui,
            "Replace files with the same name",
            "Otherwise saved as “name (1)”.",
            pal,
        );
        toggle(ui, &mut draft.overwrite, pal);
        ui.end_row();
    });
}

/// On the update master there is nothing to choose: everyone sees it.
pub fn privacy(ui: &mut egui::Ui, draft: &mut SettingsDraft, master: bool, pal: &Palette) {
    if master {
        let text = "This PC publishes LANShare updates, so every PC on this network                     sees it and can send it messages and files.";
        ui.add(egui::Label::new(RichText::new(text).size(13.0).color(pal.sub)).wrap());
        return;
    }
    ui.label(
        RichText::new("Who can see this PC")
            .size(14.5)
            .color(pal.text),
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (value, glyph, text) in [
            (Visibility::Everyone, icon::USERS_THREE, "Everyone"),
            (Visibility::Contacts, icon::ADDRESS_BOOK, "Only contacts"),
        ] {
            if mode_tile(ui, glyph, text, draft.visible_to == value, pal).clicked() {
                draft.visible_to = value;
            }
        }
    });
    ui.add_space(14.0);
    let text = match draft.visible_to {
        Visibility::Everyone => {
            "Every PC on this network sees this PC and can send it messages and files."
        }
        Visibility::Contacts => {
            "Only your contacts see this PC. To everyone else it isn't there, and they \
             can't send it anything. You can still add contacts yourself; when someone \
             else needs to add you, press “Let people find me” above the device list."
        }
    };
    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(pal.sub)).wrap());
}

pub fn network(
    ui: &mut egui::Ui,
    draft: &mut SettingsDraft,
    firewall: &FirewallCheck,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    rows(ui, "network", |ui| {
        label(ui, "Discovery port", "UDP. The same on every device.", pal);
        number(ui, &mut draft.discovery_port, 1024..=65535, "");
        ui.end_row();

        label(
            ui,
            "Transfer port",
            "TCP. Files are received on this port.",
            pal,
        );
        number(ui, &mut draft.transfer_port, 1024..=65535, "");
        ui.end_row();

        label(
            ui,
            "Announce every",
            "How often this PC says it's here.",
            pal,
        );
        number(ui, &mut draft.announce_interval, 1..=60, " s");
        ui.end_row();

        label(
            ui,
            "Show offline after",
            "Silence before a device is marked offline.",
            pal,
        );
        number(ui, &mut draft.offline_after, 2..=600, " s");
        ui.end_row();
    });
    ui.add_space(14.0);
    let ports = (draft.discovery_port, draft.transfer_port);
    firewall_card(ui, firewall, ports, pal, actions);
}

/// `name` is the device name as currently typed on General; `id` is this PC's device ID.
pub fn about(ui: &mut egui::Ui, name: &str, id: &str, pal: &Palette, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        crate::ui::widgets::logo(ui, 64.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new("LANShare")
                    .size(22.0)
                    .strong()
                    .color(pal.text),
            );
            ui.label(
                RichText::new(format!("Version {}", lanshare::VERSION))
                    .size(13.0)
                    .color(pal.sub),
            );
            ui.label(
                RichText::new("Fast file sharing and messaging on your local network")
                    .size(13.0)
                    .color(pal.sub),
            );
        });
    });
    ui.add_space(20.0);
    let bits = if cfg!(target_pointer_width = "64") {
        "64-bit"
    } else {
        "32-bit"
    };
    egui::Grid::new("about")
        .num_columns(2)
        .spacing([24.0, 10.0])
        .show(ui, |ui| {
            for (name, value) in [
                ("Protocol", lanshare::proto::PROTOCOL.to_string()),
                ("Build", bits.to_string()),
                ("This PC", name.to_string()),
                ("Device ID", id.to_string()),
            ] {
                ui.label(RichText::new(name).size(13.5).color(pal.sub));
                ui.add(
                    egui::Label::new(RichText::new(value).size(13.5).color(pal.text))
                        .selectable(true),
                );
                ui.end_row();
            }
        });
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let settings = lanshare::config::data_file("config", "json")
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        for (glyph, text, dir) in [
            (icon::FOLDER_OPEN, "Settings folder", settings),
            (icon::FILE_TEXT, "Logs folder", lanshare::logging::dir()),
        ] {
            if let Some(dir) = dir
                && ui.add(chip_button(glyph, text, pal.accent)).clicked()
            {
                actions.push(Action::Open(dir));
            }
        }
    });
    ui.add_space(22.0);
    ui.label(RichText::new("Made by D.Ranjan").size(13.0).color(pal.sub));
}

pub fn appearance(ui: &mut egui::Ui, draft: &mut SettingsDraft, pal: &Palette) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (value, glyph, text) in [
            (Appearance::System, icon::MONITOR, "System"),
            (Appearance::Light, icon::SUN, "Light"),
            (Appearance::Dark, icon::MOON, "Dark"),
        ] {
            if mode_tile(ui, glyph, text, draft.appearance == value, pal).clicked() {
                draft.appearance = value;
            }
        }
    });
    ui.add_space(14.0);
    ui.label(
        RichText::new("System follows the Windows light/dark setting.")
            .size(12.5)
            .color(pal.sub),
    );
    ui.add_space(26.0);
    ui.label(RichText::new("Accent colour").size(14.5).color(pal.text));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for accent in Accent::ALL {
            let picked = draft.accent == accent;
            if swatch(ui, accent, picked, pal).clicked() {
                draft.accent = accent;
            }
        }
    });
}

/// A round colour to pick, ringed when it is the chosen one.
fn swatch(ui: &mut egui::Ui, accent: Accent, picked: bool, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let color = hex(accent.rgb());
    let center = rect.center();
    if picked {
        ui.painter()
            .circle_stroke(center, 17.0, Stroke::new(2.0_f32, color));
    }
    let radius = if picked || resp.hovered() { 13.0 } else { 12.0 };
    ui.painter().circle_filled(center, radius, color);
    if picked {
        ui.painter().text(
            center,
            Align2::CENTER_CENTER,
            icon::CHECK,
            FontId::proportional(15.0),
            pal.on_accent,
        );
    }
    resp.on_hover_text(accent.label())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A two-column grid of settings: description on the left, control on the right.
pub(super) fn rows(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([24.0, 24.0])
        .show(ui, add);
}

/// A setting's name with a one-line hint underneath.
pub(super) fn label(ui: &mut egui::Ui, title: &str, hint: &str, pal: &Palette) {
    ui.vertical(|ui| {
        ui.set_width(LABEL_W);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(14.5).color(pal.text));
        if !hint.is_empty() {
            ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(pal.sub)).truncate());
        }
    });
}

/// [`label`] with a problem to point out instead of the hint, in full.
fn label_tinted(ui: &mut egui::Ui, title: &str, hint: &str, hint_color: Color32, pal: &Palette) {
    ui.vertical(|ui| {
        ui.set_width(LABEL_W);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(14.5).color(pal.text));
        ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(hint_color)).wrap());
    });
}

/// A selectable card with a big icon (appearance modes).
fn mode_tile(
    ui: &mut egui::Ui,
    glyph: &str,
    label: &str,
    selected: bool,
    pal: &Palette,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(124.0, 96.0), Sense::click());
    let bg = if resp.hovered() && !selected {
        pal.button_hover
    } else {
        pal.header
    };
    ui.painter().rect_filled(rect, 12.0, bg);
    let stroke = if selected {
        Stroke::new(2.0_f32, pal.accent)
    } else {
        Stroke::new(1.0_f32, pal.line)
    };
    ui.painter()
        .rect_stroke(rect, 12.0, stroke, StrokeKind::Inside);
    let color = if selected { pal.accent } else { pal.text };
    ui.painter().text(
        rect.center() - vec2(0.0, 12.0),
        Align2::CENTER_CENTER,
        glyph,
        FontId::proportional(30.0),
        color,
    );
    ui.painter().text(
        rect.center() + vec2(0.0, 24.0),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(14.0),
        color,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
