//! The panel of one shared folder, beside the conversation: what needs
//! attention, what is being transferred, the files, and old versions.

use std::collections::BTreeMap;

use egui::{self, Align, Frame, Layout, Margin, RichText, ScrollArea, Stroke};
use egui_phosphor::regular as icon;
use lanshare::cowork::{Attention, FileState, FileView, Folder, Progress, VersionView};
use lanshare::util::format_bytes;

use super::{CoworkAction, CoworkUi, Tone, act, file_name, headline};
use crate::ui::style::{Palette, semibold};
use crate::ui::widgets::{chip_button, icon_button};
use crate::ui::{Action, App};

/// Files listed before "and N more".
const FILE_LIMIT: usize = 300;
/// Old versions listed.
const VERSION_LIMIT: usize = 60;

pub fn folder_panel(
    ui: &mut egui::Ui,
    ui_state: &mut CoworkUi,
    folder: &Folder,
    peer_name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    let view = folder.view();
    let (status, tone) = headline(folder, peer_name);
    Frame::new()
        .fill(pal.header)
        .inner_margin(Margin {
            left: 6,
            right: 16,
            top: 14,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if icon_button(ui, icon::X, "Close", pal).clicked() {
                    actions.push(act(CoworkAction::ClosePanel));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new(&folder.name)
                            .font(semibold(15.5))
                            .color(pal.text),
                    );
                    let color = if tone == Tone::Problem {
                        pal.danger
                    } else {
                        pal.sub
                    };
                    ui.label(RichText::new(status).size(12.5).color(color));
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .add(chip_button(icon::FOLDER_OPEN, "Open folder", pal.accent))
                    .clicked()
                {
                    actions.push(Action::Open(folder.path.clone()));
                }
                if ui
                    .add(chip_button(icon::LINK_BREAK, "Stop sharing", pal.danger))
                    .clicked()
                {
                    actions.push(act(CoworkAction::AskStop(
                        folder.id.clone(),
                        folder.name.clone(),
                    )));
                }
            });
        });

    let (files, versions) = ui_state.lists(folder);
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            attention(ui, folder, &view.attention, peer_name, pal, actions);
            if view.locked && !view.remote_editing.is_empty() || folder.has_marks() {
                locked_note(ui, folder, peer_name, pal, actions);
            }
            transfers(ui, view.downloading.as_ref(), view.uploading.as_ref(), pal);
            files_section(ui, files, pal);
            versions_section(ui, folder, versions, pal, actions);
            ui.add_space(16.0);
        });
}

fn heading(ui: &mut egui::Ui, text: &str, pal: &Palette) {
    ui.add_space(14.0);
    Frame::new()
        .inner_margin(Margin::symmetric(16, 4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text.to_uppercase())
                    .size(11.5)
                    .strong()
                    .color(pal.sub),
            );
        });
}

fn row(ui: &mut egui::Ui, pal: &Palette, content: impl FnOnce(&mut egui::Ui)) {
    let shown = Frame::new()
        .inner_margin(Margin::symmetric(16, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
    let rect = shown.response.rect;
    ui.painter().hline(
        rect.left() + 16.0..=rect.right(),
        rect.bottom() - 0.5,
        Stroke::new(1.0_f32, pal.line),
    );
}

fn attention(
    ui: &mut egui::Ui,
    folder: &Folder,
    items: &[Attention],
    peer_name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    if items.is_empty() {
        return;
    }
    heading(ui, "Needs your attention", pal);
    for item in items {
        row(ui, pal, |ui| match item {
            Attention::Conflict { path, copy } => {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "You and {peer_name} both changed {}. Your version was saved as {}.",
                            file_name(path),
                            file_name(copy)
                        ))
                        .size(13.0)
                        .color(pal.text),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                if ui
                    .add(chip_button(icon::FOLDER_OPEN, "Show the copy", pal.accent))
                    .clicked()
                {
                    actions.push(Action::Reveal(folder.path.join(copy.replace('/', "\\"))));
                }
            }
            Attention::Waiting(path) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "Waiting for {} to close. The new version comes in once it is.",
                            file_name(path)
                        ))
                        .size(13.0)
                        .color(pal.text),
                    )
                    .wrap(),
                );
            }
            Attention::Deletions(n) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!(
                            "{peer_name} deleted {n} files. Delete them here too?"
                        ))
                        .size(13.0)
                        .color(pal.text),
                    )
                    .wrap(),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(chip_button(icon::TRASH, "Delete them", pal.danger))
                        .clicked()
                    {
                        actions.push(act(CoworkAction::ApproveDeletes(folder.id.clone())));
                    }
                    if ui
                        .add(chip_button(
                            icon::ARROW_COUNTER_CLOCKWISE,
                            "Keep them",
                            pal.accent,
                        ))
                        .clicked()
                    {
                        actions.push(act(CoworkAction::KeepFiles(folder.id.clone())));
                    }
                });
            }
            Attention::Problem { path, text } => {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{}: {text}", file_name(path)))
                            .size(13.0)
                            .color(pal.danger),
                    )
                    .wrap(),
                );
            }
        });
    }
}

/// Files are read-only while the other PC edits them; if it went away,
/// they can be unlocked.
fn locked_note(
    ui: &mut egui::Ui,
    folder: &Folder,
    peer_name: &str,
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    if !folder.has_marks() {
        return;
    }
    heading(ui, "Locked while it's being edited", pal);
    row(ui, pal, |ui| {
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "Files {peer_name} has open are read-only here, so you don't both \
                     change them."
                ))
                .size(13.0)
                .color(pal.text),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        if ui
            .add(chip_button(icon::LOCK_SIMPLE_OPEN, "Unlock", pal.accent))
            .on_hover_text("Edit anyway, for example when the other PC is switched off")
            .clicked()
        {
            actions.push(act(CoworkAction::Unlock(folder.id.clone())));
        }
    });
}

fn transfers(ui: &mut egui::Ui, down: Option<&Progress>, up: Option<&Progress>, pal: &Palette) {
    if down.is_none() && up.is_none() {
        return;
    }
    heading(ui, "In progress", pal);
    for (glyph, p) in [(icon::DOWNLOAD_SIMPLE, down), (icon::UPLOAD_SIMPLE, up)] {
        let Some(p) = p else { continue };
        row(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(glyph).size(16.0).color(pal.accent));
                ui.add(
                    egui::Label::new(RichText::new(file_name(&p.path)).size(13.0).color(pal.text))
                        .truncate(),
                );
            });
            let fraction = if p.total == 0 {
                1.0
            } else {
                p.done as f32 / p.total as f32
            };
            ui.add_space(4.0);
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_height(6.0)
                    .fill(pal.accent),
            );
            ui.label(
                RichText::new(format!(
                    "{} of {}",
                    format_bytes(p.done),
                    format_bytes(p.total)
                ))
                .size(12.0)
                .color(pal.sub),
            );
        });
    }
}

fn files_section(ui: &mut egui::Ui, files: &[FileView], pal: &Palette) {
    heading(ui, "Files", pal);
    if files.is_empty() {
        row(ui, pal, |ui| {
            ui.label(
                RichText::new("Nothing in this folder yet.")
                    .size(13.0)
                    .color(pal.sub),
            );
        });
        return;
    }
    for f in files.iter().take(FILE_LIMIT) {
        row(ui, pal, |ui| {
            ui.horizontal(|ui| {
                let glyph = if f.dir {
                    icon::FOLDER_SIMPLE
                } else {
                    icon::FILE
                };
                ui.label(RichText::new(glyph).size(16.0).color(pal.sub));
                ui.add(
                    egui::Label::new(RichText::new(&f.path).size(13.0).color(pal.text)).truncate(),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, color) = match f.state {
                        FileState::Synced if f.dir => (String::new(), pal.sub),
                        FileState::Synced => (format_bytes(f.size), pal.sub),
                        FileState::Sending => ("Sending".into(), pal.accent),
                        FileState::Fetching => ("Receiving".into(), pal.accent),
                        FileState::Editing => ("Being edited".into(), pal.accent),
                        FileState::Waiting => ("New".into(), pal.accent),
                    };
                    ui.label(RichText::new(text).size(12.0).color(color));
                });
            });
        });
    }
    if files.len() > FILE_LIMIT {
        row(ui, pal, |ui| {
            ui.label(
                RichText::new(format!("and {} more", files.len() - FILE_LIMIT))
                    .size(13.0)
                    .color(pal.sub),
            );
        });
    }
}

fn versions_section(
    ui: &mut egui::Ui,
    folder: &Folder,
    versions: &[VersionView],
    pal: &Palette,
    actions: &mut Vec<Action>,
) {
    heading(ui, "Older versions", pal);
    if versions.is_empty() {
        row(ui, pal, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "When a file here is replaced or deleted by the other PC, the old \
                         version is kept for a while.",
                    )
                    .size(13.0)
                    .color(pal.sub),
                )
                .wrap(),
            );
        });
        return;
    }
    // Newest first.
    let mut newest: BTreeMap<std::cmp::Reverse<(&str, i64)>, &VersionView> = BTreeMap::new();
    for v in versions {
        newest.insert(std::cmp::Reverse((v.when.as_str(), v.id)), v);
    }
    for v in newest.values().take(VERSION_LIMIT) {
        row(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if v.deleted { icon::TRASH } else { icon::FILE })
                        .size(16.0)
                        .color(pal.sub),
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(
                        egui::Label::new(RichText::new(&v.path).size(13.0).color(pal.text))
                            .truncate(),
                    );
                    let what = if v.deleted { "Deleted" } else { "Replaced" };
                    ui.label(
                        RichText::new(format!("{what} {}", v.when))
                            .size(12.0)
                            .color(pal.sub),
                    );
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .add(chip_button(
                        icon::ARROW_COUNTER_CLOCKWISE,
                        "Restore",
                        pal.accent,
                    ))
                    .clicked()
                {
                    actions.push(act(CoworkAction::Restore(folder.id.clone(), v.id)));
                }
                if ui.add(chip_button(icon::FILE, "Open", pal.sub)).clicked() {
                    actions.push(act(CoworkAction::OpenVersion(folder.id.clone(), v.id)));
                }
            });
        });
    }
}

impl App {
    /// The open folder's panel, if its folder still exists.
    pub(in crate::ui) fn cowork_panel(
        &mut self,
        ui: &mut egui::Ui,
        peer: &str,
        pal: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let Some(engine) = self.cowork_engine() else {
            return;
        };
        let Some(id) = self.cowork.panel.clone() else {
            return;
        };
        let Some(folder) = engine.folder(&id).filter(|f| f.peer == peer) else {
            return;
        };
        let name = engine.peer_name(peer);
        let width = (ui.available_width() * 0.4).clamp(280.0, 380.0);
        egui::Panel::right("cowork_panel")
            .resizable(false)
            .default_size(width)
            .size_range(width..=width)
            .frame(Frame::new().fill(pal.side))
            .show_inside(ui, |ui| {
                folder_panel(ui, &mut self.cowork, &folder, &name, pal, actions)
            });
    }
}
