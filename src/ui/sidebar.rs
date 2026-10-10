//! The left panel: this PC, warnings, search and the device list.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use egui::{
    self, Align, Color32, FontId, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    TextEdit, pos2, vec2,
};
use egui_phosphor::regular as icon;
use lanshare::discovery;
use lanshare::model::{Compat, Delivery, Direction, Status, lock};

use super::contacts::{Activity, Contact};
use super::style::{Palette, semibold};
use super::widgets::{
    avatar, banner, banner_text, chip_button, empty_state, icon_button_sized, paint_avatar,
    truncated,
};
use super::{Action, App};

/// The round buttons next to this PC's name.
const HEADER_BUTTON: f32 = 30.0;

impl App {
    pub(super) fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        contacts: &[Contact],
        actions: &mut Vec<Action>,
    ) {
        let config = self.shared.config();
        if self.local_ips_at.elapsed() > Duration::from_secs(10) {
            self.local_ips = discovery::local_ips();
            self.local_ips_at = Instant::now();
        }
        let port = self.shared.listen_port.load(Ordering::Relaxed);
        let (status_icon, status, status_color) = match (self.local_ips.is_empty(), port) {
            (_, 0) => (icon::WARNING_CIRCLE, "Can't receive files", pal.danger),
            (true, _) => (icon::WIFI_SLASH, "Not connected to a network", pal.danger),
            (false, _) => (icon::WIFI_HIGH, "Ready to share", pal.accent),
        };

        Frame::new()
            .fill(pal.header)
            .inner_margin(Margin {
                left: 14,
                right: 10,
                top: 12,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    avatar(ui, 21.0, &config.name, &config.uuid, None, pal.header);
                    ui.add_space(4.0);
                    // The buttons share the name's line, so the status below has
                    // the whole width; a long name is cut short.
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.horizontal(|ui| {
                            let buttons = 2.0 * HEADER_BUTTON + 2.0 + ui.spacing().item_spacing.x;
                            let name_w = (ui.available_width() - buttons).max(0.0);
                            ui.allocate_ui_with_layout(
                                vec2(name_w, HEADER_BUTTON),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&config.name)
                                                .strong()
                                                .size(15.5)
                                                .color(pal.text),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                let quit = icon_button_sized(
                                    ui,
                                    icon::POWER,
                                    "Quit LANShare",
                                    HEADER_BUTTON,
                                    pal,
                                );
                                if quit.clicked() {
                                    actions.push(Action::Quit);
                                }
                                let settings = icon_button_sized(
                                    ui,
                                    icon::GEAR_SIX,
                                    "Settings",
                                    HEADER_BUTTON,
                                    pal,
                                );
                                if settings.clicked() {
                                    actions.push(Action::OpenSettings);
                                }
                            });
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{status_icon} {status}"))
                                    .size(12.5)
                                    .color(status_color),
                            )
                            .truncate(),
                        );
                    });
                });
            });

        for warning in lock(&self.shared.warnings).values() {
            Frame::new()
                .fill(pal.danger.gamma_multiply(0.14))
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_top(|ui| {
                        ui.label(RichText::new(icon::WARNING).size(15.0).color(pal.danger));
                        ui.add(
                            egui::Label::new(RichText::new(warning).size(12.5).color(pal.danger))
                                .wrap(),
                        );
                    });
                });
        }

        // Search field: a rounded pill with a magnifier.
        Frame::new()
            .inner_margin(Margin {
                left: 12,
                right: 12,
                top: 10,
                bottom: 6,
            })
            .show(ui, |ui| {
                Frame::new()
                    .fill(pal.header)
                    .corner_radius(18)
                    .inner_margin(Margin::symmetric(12, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(icon::MAGNIFYING_GLASS)
                                    .size(16.0)
                                    .color(pal.sub),
                            );
                            ui.add(
                                TextEdit::singleline(&mut self.filter)
                                    .hint_text("Search devices")
                                    .frame(Frame::NONE)
                                    .desired_width(f32::INFINITY),
                            );
                        });
                    });
            });

        if self.shared.is_update_master() {
            super::everyone::everyone_button(ui, pal, actions);
        }
        if self.shared.only_contacts() {
            privacy_strip(ui, self.shared.findable_for(), pal, actions);
        }

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let filter = self.filter.to_lowercase();
                let visible: Vec<&Contact> = contacts
                    .iter()
                    .filter(|c| filter.is_empty() || c.name.to_lowercase().contains(&filter))
                    .collect();
                // Contacts first, then everyone else, each in the list's order.
                let (mine, others): (Vec<&Contact>, Vec<&Contact>) =
                    visible.iter().partition(|c| c.in_contacts);
                let others_title = if mine.is_empty() {
                    "ON THE NETWORK"
                } else {
                    "OTHERS ON THE NETWORK"
                };
                for (title, group) in [("CONTACTS", &mine), (others_title, &others)] {
                    if group.is_empty() {
                        continue;
                    }
                    let online = group.iter().filter(|c| c.online).count();
                    section_title(ui, &format!("{title} · {online} ONLINE"), pal);
                    for c in group {
                        let selected = self.selected.as_deref() == Some(c.uuid.as_str());
                        if contact_row(ui, c, selected, pal).clicked() {
                            actions.push(Action::Select(c.uuid.clone()));
                        }
                    }
                }
                if contacts.is_empty() {
                    ui.add_space(36.0);
                    // No spinner: devices appear on their own as they announce themselves.
                    empty_state(
                        ui,
                        icon::BROADCAST,
                        "No devices nearby",
                        "Open LANShare on another PC on the same network.",
                        pal,
                    );
                } else if visible.is_empty() {
                    ui.add_space(24.0);
                    empty_state(ui, icon::MAGNIFYING_GLASS, "No matching devices", "", pal);
                }
            });
    }
}

/// Above the device list of a hidden PC: that only contacts see it, or how
/// long everyone else still can.
fn privacy_strip(
    ui: &mut egui::Ui,
    findable: Option<Duration>,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let (glyph, color, text, button, action) = match findable {
        None => (
            icon::EYE_SLASH,
            pal.sub,
            "Only your contacts can see this PC".to_string(),
            "Let people find me",
            Action::LetPeopleFind,
        ),
        Some(left) => {
            // Whole minutes, rounded up; the text changes when the minute does.
            let minutes = left.as_secs().div_ceil(60).max(1);
            let until_next = Duration::from_secs(left.as_secs() % 60 + 1);
            ui.ctx().request_repaint_after(until_next);
            let text = match minutes {
                1 => "Others can find you for 1 more minute".to_string(),
                n => format!("Others can find you for {n} more minutes"),
            };
            (icon::EYE, pal.accent, text, "Stop", Action::StopFindable)
        }
    };
    banner(ui, color, glyph, pal, |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            banner_text(ui, text, pal);
            if ui
                .add(chip_button(icon::BROADCAST, button, color))
                .clicked()
            {
                actions.push(action);
            }
        });
    });
}

fn section_title(ui: &mut egui::Ui, title: &str, pal: &Palette) {
    Frame::new()
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 6,
            bottom: 4,
        })
        .show(ui, |ui| {
            ui.label(RichText::new(title).size(11.0).color(pal.sub));
        });
}

fn contact_row(ui: &mut egui::Ui, c: &Contact, selected: bool, pal: &Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 72.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect);
    let bg = if selected {
        pal.selected
    } else if resp.hovered() {
        pal.hover
    } else {
        pal.side
    };
    p.rect_filled(rect, 0.0, bg);
    paint_avatar(
        &p,
        pos2(rect.left() + 14.0 + 21.0, rect.center().y),
        21.0,
        &c.name,
        &c.uuid,
        Some(c.online),
        bg,
    );

    let x = rect.left() + 71.0;
    let right = rect.right() - 15.0;
    let time = c
        .last
        .as_ref()
        .map(|t| short_time(t.created()))
        .unwrap_or_default();
    let time_color = if c.unread > 0 { pal.accent } else { pal.sub };
    let time_g = p.layout_no_wrap(time, FontId::proportional(12.0), time_color);
    let time_w = time_g.size().x;
    p.galley(pos2(right - time_w, rect.top() + 16.0), time_g, time_color);

    let name_g = truncated(
        &p,
        &c.name,
        FontId::proportional(16.5),
        pal.text,
        right - x - time_w - 8.0,
    );
    p.galley(pos2(x, rect.top() + 13.0), name_g, pal.text);

    let (sub, sub_color) = contact_subtitle(c, pal);
    let badge = (c.unread > 0).then(|| {
        p.layout_no_wrap(
            c.unread.min(999).to_string(),
            semibold(12.0),
            Color32::WHITE,
        )
    });
    let badge_w = badge
        .as_ref()
        .map_or(0.0, |g| g.size().x.max(8.0) + 12.0 + 8.0);
    let sub_g = truncated(
        &p,
        &sub,
        FontId::proportional(14.0),
        sub_color,
        right - x - badge_w,
    );
    p.galley(pos2(x, rect.top() + 39.0), sub_g, sub_color);

    if let Some(g) = badge {
        // A pill in the accent colour, at least a circle.
        let size = vec2((g.size().x + 12.0).max(20.0), 20.0);
        let pill = egui::Rect::from_min_size(pos2(right - size.x, rect.top() + 39.0), size);
        p.rect_filled(pill, 10.0, pal.accent);
        p.galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
    }
    p.hline(
        x..=rect.right(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, pal.line),
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn contact_subtitle(c: &Contact, pal: &Palette) -> (String, Color32) {
    // A device that can't be reached because of its LANShare version says so
    // first: nothing else about it matters until that's fixed.
    if c.online {
        match c.compat {
            Compat::Older => {
                return (
                    format!("{} Has an older LANShare", icon::WARNING_CIRCLE),
                    pal.danger,
                );
            }
            Compat::Newer => {
                return (
                    format!("{} Has a newer LANShare", icon::WARNING_CIRCLE),
                    pal.danger,
                );
            }
            Compat::Same => {}
        }
    }
    if let Some(Activity::Message(m)) = &c.last {
        if m.is_deleted() {
            return (
                format!("{} This message was deleted", icon::PROHIBIT),
                pal.sub,
            );
        }
        let text = m.text();
        let first_line = text.lines().next().unwrap_or_default();
        return match (m.direction, m.delivery()) {
            (Direction::Incoming, _) => (first_line.to_string(), pal.sub),
            (_, Delivery::Sending | Delivery::Waiting) => {
                (format!("{} {first_line}", icon::CLOCK), pal.sub)
            }
            (_, Delivery::Delivered) => (format!("{} {first_line}", icon::CHECKS), pal.sub),
            (_, Delivery::Failed(_)) => {
                (format!("{} {first_line}", icon::WARNING_CIRCLE), pal.danger)
            }
        };
    }
    let Some(Activity::Transfer(t)) = &c.last else {
        return if c.online {
            (format!("{} online", icon::DESKTOP), pal.sub)
        } else {
            (format!("{} offline", icon::WIFI_SLASH), pal.sub)
        };
    };
    if t.is_deleted() {
        return (
            format!("{} This message was deleted", icon::PROHIBIT),
            pal.sub,
        );
    }
    let s = t.snapshot();
    let arrow = if t.direction == Direction::Outgoing {
        icon::ARROW_UP
    } else {
        icon::ARROW_DOWN
    };
    match s.status {
        Status::Running => {
            let pct = (s.done.saturating_mul(100))
                .checked_div(s.total)
                .unwrap_or(100);
            (format!("{arrow} {} · {pct}%", s.title), pal.accent)
        }
        Status::Done => (format!("{} {}", icon::CHECK, s.title), pal.sub),
        Status::Failed(_) => (
            format!("{} {} failed", icon::WARNING_CIRCLE, s.title),
            pal.danger,
        ),
        Status::Cancelled => (format!("{} {}", icon::X_CIRCLE, s.title), pal.sub),
        Status::Declined => (format!("{} {}", icon::PROHIBIT, s.title), pal.sub),
        Status::Pending => (
            format!("{} {} · wants to send", icon::TRAY_ARROW_DOWN, s.title),
            pal.accent,
        ),
        Status::Preparing | Status::Connecting | Status::Waiting => {
            (format!("{} {} · waiting", icon::CLOCK, s.title), pal.sub)
        }
    }
}

fn short_time(t: DateTime<Local>) -> String {
    if t.date_naive() == Local::now().date_naive() {
        t.format("%H:%M").to_string()
    } else {
        t.format("%d/%m/%y").to_string()
    }
}
