//! The Windows Firewall card in Settings → Network.

use std::sync::{Arc, Mutex};

use egui::{self, Align, Frame, Layout, Margin, RichText};
use egui_phosphor::regular as icon;
use lanshare::firewall;
use lanshare::model::lock;

use crate::ui::style::Palette;
use crate::ui::widgets::pill;

/// Windows Firewall state for the ports shown in Settings → Network.
#[derive(Clone, Copy, PartialEq, Default)]
pub enum FirewallStatus {
    #[default]
    Checking,
    Allowed,
    NotAllowed,
    Applying,
}

/// Shared with the background threads that run netsh.
#[derive(Default)]
pub struct FirewallCheck {
    /// Ports the status is for (None: check again).
    pub ports: Option<(u16, u16)>,
    pub status: FirewallStatus,
    /// Outcome of "Allow", shown once as a toast.
    pub outcome: Option<&'static str>,
}

/// Windows Firewall status for these ports, with a button that fixes it.
/// Checking and fixing run netsh on a background thread.
pub fn firewall_card(
    ui: &mut egui::Ui,
    fw: &Arc<Mutex<FirewallCheck>>,
    ports: (u16, u16),
    pal: &Palette,
) {
    let status = {
        let mut f = lock(fw);
        if f.status != FirewallStatus::Applying && f.ports != Some(ports) {
            f.ports = Some(ports);
            f.status = FirewallStatus::Checking;
            let (fw, ctx) = (fw.clone(), ui.ctx().clone());
            std::thread::spawn(move || {
                let allowed = firewall::is_allowed(ports.0, ports.1);
                let mut f = lock(&fw);
                if f.ports == Some(ports) && f.status == FirewallStatus::Checking {
                    f.status = if allowed {
                        FirewallStatus::Allowed
                    } else {
                        FirewallStatus::NotAllowed
                    };
                }
                ctx.request_repaint();
            });
        }
        f.status
    };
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
                            allow_firewall(ui.ctx(), fw, ports);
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

/// Replace the firewall rules (UAC prompt), then check them again.
fn allow_firewall(ctx: &egui::Context, fw: &Arc<Mutex<FirewallCheck>>, ports: (u16, u16)) {
    {
        let mut f = lock(fw);
        f.ports = Some(ports);
        f.status = FirewallStatus::Applying;
    }
    let (fw, ctx) = (fw.clone(), ctx.clone());
    std::thread::spawn(move || {
        let result = firewall::allow(ports.0, ports.1);
        let allowed = firewall::is_allowed(ports.0, ports.1);
        let mut f = lock(&fw);
        f.status = if allowed {
            FirewallStatus::Allowed
        } else {
            FirewallStatus::NotAllowed
        };
        f.outcome = Some(match result {
            Ok(()) if allowed => "LANShare is allowed through Windows Firewall",
            Err(e) if e == "cancelled" => "Windows Firewall wasn't changed",
            _ => "Couldn't change Windows Firewall",
        });
        ctx.request_repaint();
    });
}
