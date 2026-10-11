//! A transfer bubble, drawn like a WhatsApp document message.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    self, Align2, Color32, FontId, Frame, Margin, RichText, Sense, Stroke, Vec2, pos2, vec2,
};
use egui_phosphor::{fill, regular as icon};
use lanshare::model::{Direction, Snapshot, Status, Transfer};
use lanshare::util;

use super::bubble::{
    bubble_frame, deleted_bubble, menu_before, meta_width, paint_meta, remember_rect,
};
use crate::ui::Action;
use crate::ui::contacts::Contact;
use crate::ui::style::{Palette, READ_TICKS, fill_font, hex, semibold};
use crate::ui::widgets::truncated;

/// Recent transfer speeds, for the time-left estimate.
#[derive(Default)]
pub struct Rates(HashMap<String, Rate>);

/// Progress is bursty (whole chunks arrive at once), so the speed is taken
/// over the last few seconds and smoothed again, and the estimate only
/// changes about once a second.
struct Rate {
    /// (when, bytes done) over the last `WINDOW`.
    samples: VecDeque<(Instant, u64)>,
    bps: f64,
    shown: Option<(Instant, Duration)>,
}

const WINDOW: Duration = Duration::from_secs(10);
/// No estimate before this much has been seen.
const MIN_SPAN: Duration = Duration::from_secs(3);

impl Rates {
    /// The time left for a transfer with `total` bytes of which `done` are
    /// done; `None` while it is too early to say.
    fn eta(&mut self, id: &str, done: u64, total: u64) -> Option<Duration> {
        let now = Instant::now();
        let r = self.0.entry(id.to_string()).or_insert_with(|| Rate {
            samples: VecDeque::new(),
            bps: 0.0,
            shown: None,
        });
        if r.samples
            .back()
            .is_none_or(|(t, _)| now.duration_since(*t) >= Duration::from_millis(250))
        {
            r.samples.push_back((now, done));
            while r
                .samples
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > WINDOW)
            {
                r.samples.pop_front();
            }
            let (t0, b0) = *r.samples.front()?;
            let span = now.duration_since(t0);
            if span >= MIN_SPAN {
                let instant = done.saturating_sub(b0) as f64 / span.as_secs_f64();
                r.bps = if r.bps == 0.0 {
                    instant
                } else {
                    r.bps * 0.8 + instant * 0.2
                };
            }
        }
        if r.bps <= 0.0 {
            return None;
        }
        // Keep showing the same estimate for a second, counting down.
        let fresh = Duration::from_secs_f64(total.saturating_sub(done) as f64 / r.bps);
        match r.shown {
            Some((at, shown)) if now.duration_since(at) < Duration::from_secs(1) => Some(shown),
            _ => {
                r.shown = Some((now, fresh));
                Some(fresh)
            }
        }
    }
}

/// A transfer, drawn like a WhatsApp document message: a tinted card with
/// the file icon (a progress ring while it runs), name and details, the
/// time underneath and, when there's something to do, an action row.
pub fn transfer_bubble(
    ui: &mut egui::Ui,
    t: &Arc<Transfer>,
    c: &Contact,
    tail: bool,
    rates: &mut Rates,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let s = t.snapshot();
    let out = t.direction == Direction::Outgoing;
    if t.is_deleted() {
        deleted_bubble(ui, out, tail, &t.created, pal);
        return;
    }
    let width = (ui.available_width() * 0.6).clamp(280.0, 380.0);
    let eta = if s.status == Status::Running {
        rates.eta(&t.id, s.done, s.total)
    } else {
        None
    };
    // A finished transfer: click to open it. Right click one that has
    // ended (or waits for its device) to delete it here; one this PC sent
    // that arrived can also be deleted on both PCs (only the sender can).
    let finished = s.status == Status::Done;
    let click = finished.then(|| click_action(t, &s)).flatten();
    let has_menu = s.status.is_finished() || s.status == Status::Waiting;
    if has_menu {
        let mut picked = None;
        let response = menu_before(ui, &t.id, |ui| {
            if ui
                .button(format!("{}  Delete for me", icon::TRASH))
                .clicked()
            {
                picked = Some(Action::DeleteTransfer(t.clone(), false));
                ui.close();
            }
            if out
                && finished
                && ui
                    .button(format!("{}  Delete for everyone", icon::TRASH))
                    .clicked()
            {
                picked = Some(Action::DeleteTransfer(t.clone(), true));
                ui.close();
            }
        });
        actions.extend(picked);
        if let Some(mut response) = response {
            let speed = finished
                .then(|| s.speed())
                .flatten()
                .map(|bps| format!("Speed: {}", util::format_rate(bps)));
            let tip: Vec<String> = speed
                .into_iter()
                .chain(click.as_ref().map(|(_, tip)| tip.to_string()))
                .collect();
            if !tip.is_empty() {
                response = response.on_hover_text(tip.join("\n"));
            }
            if let Some((action, _)) = click
                && response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                actions.push(action);
            }
        }
    }
    bubble_frame(ui, out, tail, Margin::same(4), pal, |ui| {
        ui.set_width(width);
        let shown = ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            document_card(ui, t, &s, c, eta, width, pal, actions);
            document_footer(ui, t, &s, c, width, pal, actions);
        });
        if has_menu {
            remember_rect(ui, &t.id, shown.response.rect);
        }
    });
}

/// What clicking a finished transfer does: open a file of a kind that is safe
/// to open, otherwise show it in its folder (a folder is opened). `None` when
/// it isn't there any more.
fn click_action(t: &Transfer, s: &Snapshot) -> Option<(Action, &'static str)> {
    let path = match t.direction {
        Direction::Incoming => s.location.clone()?,
        Direction::Outgoing => match t.sources.as_slice() {
            [one] => one.clone(),
            _ => return None,
        },
    };
    if path.is_dir() {
        Some((Action::Open(path), "Click to open the folder"))
    } else if path.is_file() {
        if util::opens_safely(&path) {
            Some((Action::Open(path), "Click to open"))
        } else {
            Some((Action::Reveal(path), "Click to show in its folder"))
        }
    } else {
        None
    }
}

/// The tinted card at the top of a transfer bubble.
#[allow(clippy::too_many_arguments)]
fn document_card(
    ui: &mut egui::Ui,
    t: &Arc<Transfer>,
    s: &Snapshot,
    c: &Contact,
    eta: Option<Duration>,
    width: f32,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let out = t.direction == Direction::Outgoing;
    let accent = if out { pal.out_accent } else { pal.accent };
    Frame::new()
        .fill(pal.tile)
        .corner_radius(6)
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_width(width - 20.0);
            ui.horizontal(|ui| {
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::click());
                let center = rect.center();
                let busy = matches!(
                    s.status,
                    Status::Preparing | Status::Connecting | Status::Running | Status::Waiting
                );
                if busy {
                    // Progress ring with a cancel cross inside, as WhatsApp does.
                    ui.painter().circle_stroke(
                        center,
                        18.0,
                        Stroke::new(2.5_f32, pal.sub.gamma_multiply(0.35)),
                    );
                    let (from, sweep) = if s.status == Status::Running && s.total > 0 {
                        (0.0, s.done as f32 / s.total as f32)
                    } else if s.status == Status::Waiting {
                        // Possibly for days: an empty ring, nothing going round.
                        (0.0, 0.0)
                    } else {
                        // Not started yet: a short arc going round.
                        ((ui.input(|i| i.time) as f32 * 1.2) % 1.0, 0.25)
                    };
                    let points: Vec<egui::Pos2> = (0..=48)
                        .map(|i| {
                            let a = std::f32::consts::TAU * (from + sweep * i as f32 / 48.0)
                                - std::f32::consts::FRAC_PI_2;
                            center + vec2(a.cos(), a.sin()) * 18.0
                        })
                        .collect();
                    if sweep > 0.0 {
                        ui.painter()
                            .add(egui::Shape::line(points, Stroke::new(2.5_f32, accent)));
                    }
                    let hover = resp.hovered();
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        icon::X,
                        FontId::proportional(16.0),
                        if hover { pal.danger } else { pal.sub },
                    );
                    if resp
                        .on_hover_text("Cancel")
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        actions.push(Action::Cancel(t.clone()));
                    }
                } else {
                    let (glyph, color) = file_kind(&s.title, s.files);
                    ui.painter()
                        .text(center, Align2::CENTER_CENTER, glyph, fill_font(34.0), color);
                }
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(
                        egui::Label::new(RichText::new(&s.title).size(14.5).color(pal.text))
                            .truncate()
                            .selectable(false),
                    );
                    let detail = match &s.status {
                        Status::Preparing => "Preparing…".to_string(),
                        Status::Connecting if out => format!("Waiting for {}…", c.name),
                        Status::Connecting => "Starting…".to_string(),
                        Status::Waiting => format!("Sends when {} is online", c.name),
                        Status::Running => {
                            let mut line = format!(
                                "{} of {}",
                                util::format_bytes(s.done),
                                util::format_bytes(s.total)
                            );
                            if let Some(eta) = eta {
                                line += &format!("  ·  {} left", util::format_duration(eta));
                            }
                            line
                        }
                        _ => {
                            let mut line = format!(
                                "{}  ·  {}",
                                kind_label(&s.title, s.files),
                                util::format_bytes(s.total)
                            );
                            if s.status == Status::Done && !s.elapsed.is_zero() {
                                // Not "0.0s" for one that was over at once.
                                let took = s.elapsed.max(Duration::from_millis(100));
                                line += &format!("  ·  {}", util::format_duration(took));
                            }
                            line
                        }
                    };
                    ui.add(
                        egui::Label::new(RichText::new(detail).size(12.5).color(pal.sub))
                            .truncate()
                            .selectable(false),
                    );
                });
            });
        });
}

/// Below the card: a short status (only when it adds something), the time
/// and ticks, and an action row for requests, failures and received files.
fn document_footer(
    ui: &mut egui::Ui,
    t: &Arc<Transfer>,
    s: &Snapshot,
    c: &Contact,
    width: f32,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let out = t.direction == Direction::Outgoing;
    let accent = if out { pal.out_accent } else { pal.accent };
    let (note, note_color, hover): (Option<String>, Color32, Option<&str>) = match &s.status {
        Status::Pending => (
            Some(format!("{} wants to send you this", c.name)),
            pal.text,
            None,
        ),
        Status::Failed(msg) => (
            Some(format!("{} {}", icon::WARNING_CIRCLE, friendly_error(msg))),
            pal.danger,
            Some(msg.as_str()),
        ),
        Status::Cancelled => (Some("Cancelled".into()), pal.sub, None),
        Status::Declined => (Some("Declined".into()), pal.sub, None),
        _ => (None, pal.sub, None),
    };
    let ticks = out.then(|| transfer_ticks(&s.status, pal));
    let (rect, _) = ui.allocate_exact_size(vec2(width, 22.0), Sense::hover());
    if let Some(note) = note {
        let max = width - meta_width(ui, &t.created, ticks.is_some()) - 24.0;
        let g = truncated(
            ui.painter(),
            &note,
            FontId::proportional(12.5),
            note_color,
            max,
        );
        let note_rect = egui::Rect::from_min_size(
            pos2(rect.left() + 6.0, rect.center().y - g.size().y / 2.0),
            g.size(),
        );
        ui.painter().galley(note_rect.min, g, note_color);
        if let Some(full) = hover {
            ui.interact(note_rect, ui.id().with((&t.id, "why")), Sense::hover())
                .on_hover_text(full);
        }
    }
    paint_meta(
        ui,
        pos2(rect.right() - 6.0, rect.bottom() - 4.0),
        &t.created,
        ticks,
        pal,
    );

    let mut labels: Vec<(&str, Action)> = Vec::new();
    match &s.status {
        Status::Pending => {
            labels.push(("Decline", Action::Decide(t.clone(), false)));
            labels.push(("Accept", Action::Decide(t.clone(), true)));
        }
        Status::Failed(_) if out && c.cannot_send().is_none() => {
            labels.push(("Retry", Action::Retry(t.clone())))
        }
        Status::Cancelled if out && c.cannot_send().is_none() => {
            labels.push(("Send again", Action::Retry(t.clone())))
        }
        _ => {}
    }
    if labels.is_empty() {
        return;
    }
    let texts: Vec<&str> = labels.iter().map(|(l, _)| *l).collect();
    if let Some(i) = action_row(ui, &t.id, width, &texts, accent, pal) {
        actions.push(labels.swap_remove(i).1);
    }
}

/// Equal-width text buttons under a thin rule, like WhatsApp's "Open | Save as".
/// Returns the index of the clicked button.
fn action_row(
    ui: &mut egui::Ui,
    id: &str,
    width: f32,
    labels: &[&str],
    color: Color32,
    pal: &Palette,
) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 38.0), Sense::hover());
    let rule = pal.text.gamma_multiply(0.12);
    ui.painter()
        .hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0_f32, rule));
    let cell_w = width / labels.len() as f32;
    let mut clicked = None;
    for (i, label) in labels.iter().enumerate() {
        let cell = egui::Rect::from_min_size(
            pos2(rect.left() + cell_w * i as f32, rect.top() + 1.0),
            vec2(cell_w, 37.0),
        );
        let resp = ui
            .interact(cell, ui.id().with((id, i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.hovered() {
            ui.painter()
                .rect_filled(cell.shrink(2.0), 6.0, color.gamma_multiply(0.10));
        }
        if i > 0 {
            ui.painter().vline(
                cell.left(),
                cell.y_range().shrink(9.0),
                Stroke::new(1.0_f32, rule),
            );
        }
        ui.painter().text(
            cell.center(),
            Align2::CENTER_CENTER,
            *label,
            semibold(14.0),
            color,
        );
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

fn transfer_ticks(status: &Status, pal: &Palette) -> (&'static str, Color32) {
    match status {
        Status::Preparing | Status::Connecting | Status::Pending | Status::Waiting => {
            (icon::CLOCK, pal.sub)
        }
        Status::Running => (icon::CHECK, pal.sub),
        Status::Done => (icon::CHECKS, READ_TICKS),
        Status::Failed(_) | Status::Cancelled | Status::Declined => {
            (icon::WARNING_CIRCLE, pal.danger)
        }
    }
}

/// "PDF", "ISO", "96 files"…, for a document's detail line.
fn kind_label(title: &str, files: usize) -> String {
    if files > 1 {
        return format!("{files} files");
    }
    title
        .rsplit_once('.')
        .filter(|(stem, e)| !stem.is_empty() && (1..=5).contains(&e.len()))
        .map(|(_, e)| e.to_ascii_uppercase())
        .unwrap_or_else(|| "File".into())
}

/// Filled Phosphor icon and colour for a transfer's file type.
fn file_kind(title: &str, files: usize) -> (&'static str, Color32) {
    if files > 1 {
        return (fill::FOLDER, hex(0xf0a030));
    }
    let ext = title
        .rsplit_once('.')
        .filter(|(stem, e)| !stem.is_empty() && (1..=4).contains(&e.len()))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => (fill::FILE_PDF, hex(0xe5534b)),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "svg" => {
            (fill::FILE_IMAGE, hex(0x3fa3e0))
        }
        "mp4" | "mkv" | "mov" | "avi" | "webm" => (fill::FILE_VIDEO, hex(0x9b59d0)),
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => (fill::FILE_AUDIO, hex(0xe8890c)),
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" => (fill::FILE_ZIP, hex(0xb5835a)),
        "doc" | "docx" | "odt" | "rtf" => (fill::FILE_DOC, hex(0x4a7fe0)),
        "txt" | "md" | "log" => (fill::FILE_TEXT, hex(0x6b7c8a)),
        "xls" | "xlsx" | "ods" | "csv" => (fill::FILE_XLS, hex(0x2e9d5b)),
        "rs" | "py" | "js" | "ts" | "c" | "cpp" | "h" | "java" | "go" | "html" | "css" | "json" => {
            (fill::FILE_CODE, hex(0x0aa5b8))
        }
        "iso" | "img" | "dmg" => (fill::DISC, hex(0x7f8c8d)),
        _ => (fill::FILE, hex(0x00a884)),
    }
}

/// Plain-language version of an engine error (the full text stays in the tooltip).
fn friendly_error(msg: &str) -> String {
    let file_name = |path: &str| {
        std::path::Path::new(path.trim())
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.trim().to_string())
    };
    if let Some(rest) = msg.strip_prefix("Couldn't connect to ") {
        return format!("Couldn't reach {}", rest.split(": ").next().unwrap_or(rest));
    }
    if msg.contains(lanshare::proto::VERSION_MISMATCH) {
        return "LANShare versions differ. Update it on both PCs.".into();
    }
    if msg.contains("Not enough space") {
        return "Not enough disk space".into();
    }
    if let Some((who, _)) = msg.split_once(" refused the transfer") {
        return format!("{who} couldn't accept these files");
    }
    if let Some(at) = msg.find("Couldn't ") {
        // "Couldn't read C:\dir\file.txt: <OS error>" -> "Couldn't read file.txt"
        let rest = &msg[at + "Couldn't ".len()..];
        if let Some((verb, target)) = rest.split_once(' ') {
            let target = target.rsplit_once(": ").map_or(target, |(t, _)| t);
            return format!("Couldn't {verb} {}", file_name(target));
        }
    }
    if let Some(path) = msg.strip_suffix(" changed while sending") {
        return format!("{} changed while sending", file_name(path));
    }
    if msg.contains("Network error") || msg.contains("stalled") {
        return "Connection lost".into();
    }
    if msg.contains("Protocol error")
        || msg.contains("incomplete")
        || msg.contains("internal error")
    {
        return "Something went wrong. Try again.".into();
    }
    msg.to_string()
}
