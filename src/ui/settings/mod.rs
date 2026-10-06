//! The Settings window.

mod firewall;

use firewall::firewall_card;
pub use firewall::{FirewallCheck, FirewallStatus};

use std::path::PathBuf;
use std::time::Instant;

use egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, RichText, Sense,
    Shadow, Stroke, StrokeKind, TextEdit, Vec2, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::autostart;
use lanshare::config::{Appearance, KeepHistory};
use lanshare::model::lock;

use super::App;
use super::style::Palette;
use super::widgets::{chip_button, nav_item, number, pill, toggle};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Receiving,
    Network,
    Appearance,
}

impl SettingsTab {
    const ALL: [SettingsTab; 4] = [
        Self::General,
        Self::Receiving,
        Self::Network,
        Self::Appearance,
    ];

    fn icon(self) -> &'static str {
        match self {
            Self::General => icon::SLIDERS_HORIZONTAL,
            Self::Receiving => icon::TRAY_ARROW_DOWN,
            Self::Network => icon::NETWORK,
            Self::Appearance => icon::PALETTE,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Receiving => "Receiving",
            Self::Network => "Network",
            Self::Appearance => "Appearance",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Self::General => "Your device and where received files go.",
            Self::Receiving => "What happens when someone sends you files.",
            Self::Network => "How LANShare finds devices and receives files.",
            Self::Appearance => "Choose how LANShare looks.",
        }
    }
}

pub struct SettingsDraft {
    pub tab: SettingsTab,
    pub name: String,
    pub dir: String,
    pub appearance: Appearance,
    pub discovery_port: u16,
    pub transfer_port: u16,
    pub announce_interval: u64,
    pub offline_after: u64,
    pub autostart: bool,
    pub ask_before_receiving: bool,
    pub overwrite: bool,
    pub keep_history: KeepHistory,
}

impl App {
    pub(super) fn settings_modal(&mut self, ctx: &egui::Context, pal: &Palette) {
        let Some(draft) = self.settings.as_mut() else {
            return;
        };
        let (mut save, mut close) = (false, false);
        let screen = ctx.content_rect();
        let size = vec2(
            680.0_f32.min(screen.width() - 32.0),
            470.0_f32.min(screen.height() - 32.0),
        );
        const NAV_W: f32 = 190.0;

        let frame = Frame::new()
            .fill(pal.card)
            .corner_radius(16)
            .shadow(Shadow {
                offset: [0, 10],
                blur: 32,
                spread: 0,
                color: Color32::from_black_alpha(90),
            });
        let response = egui::Modal::new(Id::new("settings"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_min_size(size);
                ui.set_max_size(size);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.horizontal_top(|ui| {
                    // Navigation
                    Frame::new()
                        .fill(pal.header)
                        .corner_radius(CornerRadius {
                            nw: 16,
                            sw: 16,
                            ne: 0,
                            se: 0,
                        })
                        .inner_margin(Margin {
                            left: 12,
                            right: 12,
                            top: 22,
                            bottom: 16,
                        })
                        .show(ui, |ui| {
                            ui.set_width(NAV_W - 24.0);
                            ui.set_min_height(size.y - 38.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                ui.horizontal(|ui| {
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(icon::GEAR_SIX).size(20.0).color(pal.accent),
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new("Settings")
                                            .size(18.0)
                                            .strong()
                                            .color(pal.text),
                                    );
                                });
                                ui.add_space(18.0);
                                for tab in SettingsTab::ALL {
                                    if nav_item(ui, tab.icon(), tab.title(), draft.tab == tab, pal)
                                        .clicked()
                                    {
                                        draft.tab = tab;
                                    }
                                }
                            });
                        });

                    // Page
                    Frame::new()
                        .inner_margin(Margin {
                            left: 30,
                            right: 28,
                            top: 24,
                            bottom: 20,
                        })
                        .show(ui, |ui| {
                            let width = size.x - NAV_W - 58.0;
                            ui.set_width(width);
                            ui.set_min_height(size.y - 44.0);
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                                ui.label(
                                    RichText::new(draft.tab.title())
                                        .size(21.0)
                                        .strong()
                                        .color(pal.text),
                                );
                                ui.label(
                                    RichText::new(draft.tab.blurb()).size(13.0).color(pal.sub),
                                );
                                ui.add_space(22.0);

                                match draft.tab {
                                    SettingsTab::General => settings_rows(ui, "general", |ui| {
                                        setting_label(
                                            ui,
                                            "Device name",
                                            "How other devices see this PC.",
                                            pal,
                                        );
                                        ui.add(
                                            TextEdit::singleline(&mut draft.name)
                                                .desired_width(176.0)
                                                .background_color(pal.header)
                                                .margin(Margin::symmetric(10, 7)),
                                        );
                                        ui.end_row();

                                        setting_label(ui, "Save files to", &draft.dir, pal);
                                        if ui
                                            .add(chip_button(
                                                icon::FOLDER_OPEN,
                                                "Change…",
                                                pal.accent,
                                            ))
                                            .clicked()
                                            && let Some(dir) = rfd::FileDialog::new()
                                                .set_directory(&draft.dir)
                                                .pick_folder()
                                        {
                                            draft.dir = dir.display().to_string();
                                        }
                                        ui.end_row();

                                        setting_label(
                                            ui,
                                            "Keep history",
                                            "Applies from the next start.",
                                            pal,
                                        );
                                        egui::ComboBox::from_id_salt("keep_history")
                                            .selected_text(draft.keep_history.label())
                                            .width(140.0)
                                            .show_ui(ui, |ui| {
                                                for option in KeepHistory::ALL {
                                                    ui.selectable_value(
                                                        &mut draft.keep_history,
                                                        option,
                                                        option.label(),
                                                    );
                                                }
                                            });
                                        ui.end_row();

                                        setting_label(
                                            ui,
                                            "Start when I sign in",
                                            "Opens minimized in the background.",
                                            pal,
                                        );
                                        toggle(ui, &mut draft.autostart, pal);
                                        ui.end_row();
                                    }),
                                    SettingsTab::Receiving => {
                                        settings_rows(ui, "receiving", |ui| {
                                            setting_label(
                                                ui,
                                                "Ask before receiving",
                                                "Accept or decline each incoming transfer.",
                                                pal,
                                            );
                                            toggle(ui, &mut draft.ask_before_receiving, pal);
                                            ui.end_row();

                                            setting_label(
                                                ui,
                                                "Replace files with the same name",
                                                "Otherwise saved as “name (1)”.",
                                                pal,
                                            );
                                            toggle(ui, &mut draft.overwrite, pal);
                                            ui.end_row();
                                        })
                                    }
                                    SettingsTab::Network => {
                                        settings_rows(ui, "network", |ui| {
                                            setting_label(
                                                ui,
                                                "Discovery port",
                                                "UDP. The same on every device.",
                                                pal,
                                            );
                                            number(ui, &mut draft.discovery_port, 1024..=65535, "");
                                            ui.end_row();

                                            setting_label(
                                                ui,
                                                "Transfer port",
                                                "TCP. Files are received on this port.",
                                                pal,
                                            );
                                            number(ui, &mut draft.transfer_port, 1024..=65535, "");
                                            ui.end_row();

                                            setting_label(
                                                ui,
                                                "Announce every",
                                                "How often this PC says it's here.",
                                                pal,
                                            );
                                            number(ui, &mut draft.announce_interval, 1..=60, " s");
                                            ui.end_row();

                                            setting_label(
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
                                        firewall_card(ui, &self.firewall, ports, pal);
                                    }
                                    SettingsTab::Appearance => {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 12.0;
                                            for (value, ic, label) in [
                                                (Appearance::System, icon::MONITOR, "System"),
                                                (Appearance::Light, icon::SUN, "Light"),
                                                (Appearance::Dark, icon::MOON, "Dark"),
                                            ] {
                                                if mode_tile(
                                                    ui,
                                                    ic,
                                                    label,
                                                    draft.appearance == value,
                                                    pal,
                                                )
                                                .clicked()
                                                {
                                                    draft.appearance = value;
                                                }
                                            }
                                        });
                                        ui.add_space(14.0);
                                        ui.label(
                                            RichText::new(
                                                "System follows the Windows light/dark setting.",
                                            )
                                            .size(12.5)
                                            .color(pal.sub),
                                        );
                                    }
                                }

                                // Footer, pinned to the bottom of the page.
                                ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                                    ui.allocate_ui_with_layout(
                                        vec2(width, 36.0),
                                        Layout::right_to_left(Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            if ui.add(pill(icon::CHECK, "Save", pal)).clicked() {
                                                save = true;
                                            }
                                            let cancel = egui::Button::new(
                                                RichText::new("Cancel").color(pal.text),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .corner_radius(17)
                                            .min_size(vec2(0.0, 34.0));
                                            if ui.add(cancel).clicked() {
                                                close = true;
                                            }
                                        },
                                    );
                                });
                            });
                        });
                });
            });
        if save {
            let mut config = lock(&self.shared.config);
            let name = draft.name.trim();
            if !name.is_empty() {
                config.name = name.to_string();
            }
            let dir = draft.dir.trim();
            if !dir.is_empty() {
                config.download_dir = PathBuf::from(dir);
            }
            config.appearance = draft.appearance;
            config.discovery_port = draft.discovery_port;
            config.transfer_port = draft.transfer_port;
            config.announce_interval = draft.announce_interval;
            // A device that announces every N s must not look offline in between.
            config.offline_after = draft.offline_after.max(draft.announce_interval * 2);
            config.ask_before_receiving = draft.ask_before_receiving;
            config.overwrite = draft.overwrite;
            config.keep_history = draft.keep_history;
            config.save();
            let _ = std::fs::create_dir_all(&config.download_dir);
            drop(config);
            // Takes effect immediately; a port that can't be used shows a warning.
            lanshare::apply_ports(&self.shared);
            if draft.autostart != autostart::is_enabled()
                && autostart::set(draft.autostart).is_err()
            {
                self.toast = Some((
                    "Couldn't change “Start when I sign in”".into(),
                    Instant::now(),
                ));
            }
        }
        if save || close || response.should_close() {
            self.settings = None;
        }
    }
}

/// A two-column grid of settings: description on the left, control on the right.
fn settings_rows(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([24.0, 24.0])
        .show(ui, add);
}

/// Width of the description column on settings pages.
const SETTING_LABEL_W: f32 = 220.0;

fn setting_label(ui: &mut egui::Ui, title: &str, hint: &str, pal: &Palette) {
    ui.vertical(|ui| {
        ui.set_width(SETTING_LABEL_W);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).size(14.5).color(pal.text));
        if !hint.is_empty() {
            ui.add(egui::Label::new(RichText::new(hint).size(12.0).color(pal.sub)).truncate());
        }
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
