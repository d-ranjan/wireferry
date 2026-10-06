//! The Windows Firewall card in Settings → Network, and the background
//! checks behind it.

use std::sync::{Arc, Mutex};

use egui::{self, Align, Frame, Layout, Margin, RichText};
use egui_phosphor::regular as icon;
use lanshare::firewall;
use lanshare::model::lock;

use crate::ui::Action;
use crate::ui::style::Palette;
use crate::ui::widgets::pill;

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
/// Clones share the same state.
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
    /// last ones; `ctx` is repainted when it finishes.
    pub fn status(&self, ports: (u16, u16), ctx: &egui::Context) -> FirewallStatus {
        let mut s = lock(&self.0);
        if s.status != FirewallStatus::Applying && s.ports != Some(ports) {
            s.ports = Some(ports);
            s.status = FirewallStatus::Checking;
            let (state, ctx) = (self.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                let allowed = firewall::is_allowed(ports.0, ports.1);
                let mut s = lock(&state);
                if s.ports == Some(ports) && s.status == FirewallStatus::Checking {
                    s.status = status_of(allowed);
                }
                ctx.request_repaint();
            });
        }
        s.status
    }

    /// Replace the rules for these ports (shows the UAC prompt), then check again.
    pub fn allow(&self, ports: (u16, u16), ctx: &egui::Context) {
        {
            let mut s = lock(&self.0);
            s.ports = Some(ports);
            s.status = FirewallStatus::Applying;
        }
        let (state, ctx) = (self.0.clone(), ctx.clone());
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
            ctx.request_repaint();
        });
    }

    /// What the last [`Self::allow`] achieved, once, for a toast.
    pub fn take_outcome(&self) -> Option<&'static str> {
        lock(&self.0).outcome.take()
    }

    /// Pretend a check for these ports already finished (screenshots).
    #[cfg(test)]
    pub fn set(&self, ports: (u16, u16), status: FirewallStatus) {
        let mut s = lock(&self.0);
        s.ports = Some(ports);
        s.status = status;
    }
}

fn status_of(allowed: bool) -> FirewallStatus {
    if allowed {
        FirewallStatus::Allowed
    } else {
        FirewallStatus::NotAllowed
    }
}

/// The firewall status for these ports, with an Allow button when needed.
pub fn firewall_card(
    ui: &mut egui::Ui,
    firewall: &FirewallCheck,
    ports: (u16, u16),
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let status = firewall.status(ports, ui.ctx());
    let (glyph, color, text) = match status {
        FirewallStatus::Checking => (icon::SHIELD, pal.sub, "Checking…"),
        FirewallStatus::Allowed => (
            icon::SHIELD_CHECK,
            pal.accent,
            "Other PCs can reach LANShare.",
        ),
        FirewallStatus::NotAllowed => (
            icon::SHIELD_WARNING,
            pal.danger,
            "Other PCs may be blocked.",
        ),
        FirewallStatus::Applying => (icon::SHIELD, pal.sub, "Waiting for Windows…"),
    };
    Frame::new()
        .fill(color.gamma_multiply(0.10))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new(glyph).size(24.0).color(color));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new("Windows Firewall")
                            .size(14.0)
                            .strong()
                            .color(pal.text),
                    );
                    ui.label(RichText::new(text).size(12.5).color(pal.sub));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| match status {
                    FirewallStatus::NotAllowed => {
                        let button = ui
                            .add(pill(icon::SHIELD_CHECK, "Allow", pal))
                            .on_hover_text("Windows asks for permission once");
                        if button.clicked() {
                            actions.push(Action::AllowFirewall(ports));
                        }
                    }
                    FirewallStatus::Checking | FirewallStatus::Applying => {
                        ui.add(egui::Spinner::new().size(16.0).color(pal.sub));
                    }
                    FirewallStatus::Allowed => {}
                });
            });
        });
}
