//! The Settings window: tabs on the left, the selected page on the right,
//! Save and Cancel at the bottom. Edits go to a [`SettingsDraft`] and are only
//! stored on Save.

mod draft;
mod firewall;
mod pages;
mod publish;
mod sound_test;

pub use draft::SettingsDraft;
pub use firewall::FirewallCheck;
#[cfg(test)]
pub use firewall::FirewallStatus;
pub use publish::Publisher;
#[cfg(test)]
pub use publish::Step as PublishStep;
pub use sound_test::SoundTest;

use egui::{self, Align, Color32, CornerRadius, Frame, Id, Layout, Margin, RichText, Shadow, vec2};
use egui_phosphor::regular as icon;
use lanshare::model::lock;
use lanshare::{autostart, logging};

use super::style::Palette;
use super::widgets::{icon_button, nav_item, pill};
use super::{Action, App};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Receiving,
    Privacy,
    Network,
    Appearance,
    /// Only on the update master.
    Updates,
    About,
}

impl SettingsTab {
    const ALL: [SettingsTab; 7] = [
        Self::General,
        Self::Receiving,
        Self::Privacy,
        Self::Network,
        Self::Appearance,
        Self::Updates,
        Self::About,
    ];

    fn icon(self) -> &'static str {
        match self {
            Self::General => icon::SLIDERS_HORIZONTAL,
            Self::Receiving => icon::TRAY_ARROW_DOWN,
            Self::Privacy => icon::EYE_SLASH,
            Self::Network => icon::NETWORK,
            Self::Appearance => icon::PALETTE,
            Self::Updates => icon::PACKAGE,
            Self::About => icon::INFO,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Receiving => "Receiving",
            Self::Privacy => "Privacy",
            Self::Network => "Network",
            Self::Appearance => "Appearance",
            Self::Updates => "Updates",
            Self::About => "About",
        }
    }

    fn blurb(self) -> &'static str {
        match self {
            Self::General => "Your device and where received files go.",
            Self::Receiving => "What happens when someone sends you files.",
            Self::Privacy => "Who sees this PC on the network.",
            Self::Network => "How LANShare finds devices and receives files.",
            Self::Appearance => "Choose how LANShare looks.",
            Self::Updates => "Publish a new LANShare for every PC.",
            Self::About => "App infomations.",
        }
    }
}

/// The open Settings window: the page shown and the values being edited.
pub struct SettingsWindow {
    pub tab: SettingsTab,
    pub draft: SettingsDraft,
    /// The Test button next to "Play a sound".
    pub sound_test: SoundTest,
    /// Settings → Updates (on the update master).
    pub publisher: Publisher,
}

impl App {
    /// Open Settings on its first page with the current values.
    pub(super) fn open_settings(&mut self) {
        // Firewall rules may have changed outside LANShare since the last look.
        self.firewall.refresh();
        let draft = SettingsDraft::from_config(&self.shared.config(), autostart::is_enabled());
        let publisher = if self.shared.is_update_master() {
            Publisher::load()
        } else {
            Publisher::default()
        };
        self.settings = Some(SettingsWindow {
            tab: SettingsTab::General,
            draft,
            sound_test: SoundTest::default(),
            publisher,
        });
    }

    /// Ask for the new installer and publish it (Settings → Updates).
    pub(super) fn publish_update(&self, ctx: &egui::Context) {
        let Some(window) = &self.settings else {
            return;
        };
        if let Some(installer) = rfd::FileDialog::new()
            .set_title("Choose the new LANShare-Setup file")
            .add_filter("LANShare installer", &["exe"])
            .pick_file()
        {
            window.publisher.start(self.shared.clone(), installer, ctx);
        }
    }

    /// Store the edited values and close Settings. Everything takes effect
    /// immediately; a port that can't be used shows a warning.
    pub(super) fn save_settings(&mut self) {
        let Some(SettingsWindow { draft, .. }) = self.settings.take() else {
            return;
        };
        let mut config = lock(&self.shared.config);
        draft.apply_to(&mut config);
        config.save();
        let _ = std::fs::create_dir_all(&config.download_dir);
        drop(config);
        lanshare::apply_ports(&self.shared);
        if draft.autostart != autostart::is_enabled() && autostart::set(draft.autostart).is_err() {
            self.show_toast("Couldn't change “Start when I sign in”");
        }
    }

    pub(super) fn settings_modal(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let Some(window) = self.settings.as_mut() else {
            return;
        };
        let firewall = &self.firewall;
        let shared = &self.shared;
        let master = shared.is_update_master();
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
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                ui.horizontal_top(|ui| {
                    navigation(ui, &mut window.tab, master, size.y, NAV_W, pal, actions);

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
                                let tab = window.tab;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(tab.title())
                                            .size(21.0)
                                            .strong()
                                            .color(pal.text),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(ui, icon::X, "Close", pal).clicked() {
                                            actions.push(Action::CloseSettings);
                                        }
                                    });
                                });
                                ui.label(RichText::new(tab.blurb()).size(13.0).color(pal.sub));
                                ui.add_space(22.0);

                                let draft = &mut window.draft;
                                match tab {
                                    SettingsTab::General => pages::general(ui, draft, pal),
                                    SettingsTab::Receiving => pages::receiving(
                                        ui,
                                        draft,
                                        window.sound_test.state(),
                                        pal,
                                        actions,
                                    ),
                                    SettingsTab::Privacy => pages::privacy(ui, draft, master, pal),
                                    SettingsTab::Network => {
                                        pages::network(ui, draft, firewall, pal, actions)
                                    }
                                    SettingsTab::Appearance => pages::appearance(ui, draft, pal),
                                    SettingsTab::Updates => {
                                        publish::updates(ui, &window.publisher, pal, actions)
                                    }
                                    SettingsTab::About => {
                                        let id = lock(&shared.config).uuid.clone();
                                        pages::about(ui, &draft.name, &id, pal, actions)
                                    }
                                }
                                footer(ui, width, pal, actions);
                            });
                        });
                });
            });
        if response.should_close() {
            actions.push(Action::CloseSettings);
        }
    }
}

/// The tab list, with the version and a link to the logs at the bottom.
/// Updates is only listed on the update master.
fn navigation(
    ui: &mut egui::Ui,
    tab: &mut SettingsTab,
    master: bool,
    height: f32,
    width: f32,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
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
            ui.set_width(width - 24.0);
            ui.set_min_height(height - 38.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(icon::GEAR_SIX).size(20.0).color(pal.accent));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Settings")
                            .size(18.0)
                            .strong()
                            .color(pal.text),
                    );
                });
                ui.add_space(18.0);
                for t in SettingsTab::ALL {
                    if t == SettingsTab::Updates && !master {
                        continue;
                    }
                    if nav_item(ui, t.icon(), t.title(), *tab == t, pal).clicked() {
                        *tab = t;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("LANShare {}", lanshare::VERSION))
                                .size(12.5)
                                .color(pal.sub),
                        );
                    });
                    if let Some(dir) = logging::dir() {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            let link = egui::Button::new(
                                RichText::new(format!("{}  Open logs", icon::FILE_TEXT))
                                    .size(12.5)
                                    .color(pal.accent),
                            )
                            .frame(false);
                            if ui
                                .add(link)
                                .on_hover_text("For finding out what went wrong")
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                            {
                                actions.push(Action::Open(dir));
                            }
                        });
                    }
                });
            });
        });
}

/// Save and Cancel, pinned to the bottom of the page.
fn footer(ui: &mut egui::Ui, width: f32, pal: &Palette, actions: &mut Vec<Action>) {
    ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
        ui.allocate_ui_with_layout(
            vec2(width, 36.0),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if ui.add(pill(icon::CHECK, "Save", pal)).clicked() {
                    actions.push(Action::SaveSettings);
                }
                let cancel = egui::Button::new(RichText::new("Cancel").color(pal.text))
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(17)
                    .min_size(vec2(0.0, 34.0));
                let r = ui.add(cancel);
                crate::ui::widgets::hover_ring(ui, &r, pal);
                if r.clicked() {
                    actions.push(Action::CloseSettings);
                }
            },
        );
    });
}
