//! Receiving straight into the download folder, for phones: Android keeps a
//! list of every file there, so moving a finished folder of many small files
//! out of staging takes seconds (`docs/android.md#receiving`).
//!
//! A file that arrives in one chunk is written where it belongs at once. A
//! larger one grows in the staging folder and moves when it is whole. So what
//! is visible is complete, except for a folder that is still being filled.
//!
//! A journal in the staging folder says where each file went, before it goes
//! there: for resuming (also after Android ended the app) and for undoing.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::unique_in;
use crate::model::lock;
use crate::proto::{Item, Resume};

/// In the staging folder: one JSON [`Placed`] per line.
const JOURNAL: &str = "placed.jsonl";

/// Held from choosing a free name until the file or folder exists, so two
/// transfers can't choose the same one.
static NAMING: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Placed {
    item: u32,
    size: u64,
    path: PathBuf,
}

/// By item. A later line for the same item replaces the earlier one.
pub(super) type Journal = BTreeMap<u32, Placed>;

/// The folders a transfer made in the download folder, by the name they were
/// sent with (they can have got a ` (n)`).
pub(super) type Folders = BTreeMap<String, PathBuf>;

/// What an earlier attempt left. A line cut short by a crash is ignored: its
/// file wasn't created yet.
pub(super) fn read_journal(staging: &Path) -> Journal {
    let text = fs::read_to_string(staging.join(JOURNAL)).unwrap_or_default();
    text.lines()
        .filter_map(|line| serde_json::from_str::<Placed>(line).ok())
        .map(|p| (p.item, p))
        .collect()
}

/// Where to continue when the app ended while receiving, having started at
/// `began`. The last file may be incomplete, so it is received again.
pub(super) fn reached(journal: &Journal, began: Resume) -> Resume {
    match journal.values().rfind(|p| p.size > 0) {
        Some(last) if last.item >= began.item => Resume {
            item: last.item,
            offset: 0,
        },
        _ => began,
    }
}

/// From `at` on, files are written again, in the same place unless that
/// isn't there any more (its name can belong to something else by now).
pub(super) fn forget_missing(journal: &mut Journal, at: Resume) {
    journal.retain(|_, p| p.size == 0 || p.item < at.item || p.path.is_file());
}

/// Whether everything before `at` is still where it was put.
pub(super) fn intact(journal: &Journal, at: Resume) -> bool {
    journal
        .values()
        .filter(|p| p.item < at.item || p.size == 0)
        .all(|p| fs::metadata(&p.path).is_ok_and(|m| m.is_file() && m.len() == p.size))
}

struct Target {
    /// For one directly in the download folder, before it gets a free name.
    path: PathBuf,
    /// Directly in the download folder.
    loose: bool,
}

pub(super) struct InPlace {
    folders: Folders,
    /// Every folder in them, and they themselves.
    dirs: Vec<PathBuf>,
    targets: Vec<Target>,
    /// Where one that arrives alone, or several, can be shown.
    dest: PathBuf,
    log: Mutex<(File, Journal)>,
}

impl InPlace {
    /// Makes the folders and empty files. `earlier`: what the attempt this
    /// one continues left.
    pub(super) fn start(
        staging: &Path,
        dest: &Path,
        items: &[Item],
        comps: &[Vec<String>],
        earlier: Option<(Folders, Journal)>,
    ) -> Result<Self, String> {
        let failed = |path: &Path, e: io::Error| format!("Couldn't create {}: {e}", path.display());
        fs::create_dir_all(staging).map_err(|e| failed(staging, e))?;
        let journal = staging.join(JOURNAL);
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&journal)
            .map_err(|e| failed(&journal, e))?;
        let (folders, placed) = earlier.unwrap_or_default();
        let mut this = Self {
            folders,
            dirs: Vec::new(),
            targets: Vec::new(),
            dest: dest.to_path_buf(),
            log: Mutex::new((log, placed)),
        };
        let made = this.make(items, comps);
        if made.is_err() {
            this.undo();
        }
        made.map(|()| this)
    }

    fn make(&mut self, items: &[Item], comps: &[Vec<String>]) -> Result<(), String> {
        let mut made = HashSet::new();
        for (item, c) in items.iter().zip(comps) {
            let loose = c.len() == 1 && !item.dir;
            let path = if loose {
                self.dest.join(&c[0])
            } else {
                let mut path = self.folder(&c[0])?;
                path.extend(&c[1..]);
                let dir = if item.dir {
                    path.clone()
                } else {
                    path.parent().unwrap_or(&self.dest).to_path_buf()
                };
                if made.insert(dir.clone()) {
                    fs::create_dir_all(&dir)
                        .map_err(|e| format!("Couldn't create {}: {e}", dir.display()))?;
                    self.dirs.push(dir);
                }
                path
            };
            self.targets.push(Target { path, loose });
        }
        for (i, item) in items.iter().enumerate() {
            let i = i as u32;
            if !item.dir && item.size == 0 && !lock(&self.log).1.contains_key(&i) {
                self.save(i, &[])?;
            }
        }
        Ok(())
    }

    /// The folder for `top`, made under a free name the first time.
    fn folder(&mut self, top: &str) -> Result<PathBuf, String> {
        if let Some(path) = self.folders.get(top) {
            return Ok(path.clone());
        }
        let _naming = lock(&NAMING);
        let path = unique_in(&self.dest, top);
        fs::create_dir(&path).map_err(|e| format!("Couldn't create {}: {e}", path.display()))?;
        self.folders.insert(top.to_string(), path.clone());
        self.dirs.push(path.clone());
        Ok(path)
    }

    /// Notes where `item` goes before it goes there. With `NAMING` held.
    fn claim(&self, item: u32, size: u64) -> io::Result<PathBuf> {
        let mut log = lock(&self.log);
        if let Some(p) = log.1.get(&item) {
            return Ok(p.path.clone());
        }
        let target = &self.targets[item as usize];
        let path = match target.path.file_name() {
            Some(name) if target.loose => unique_in(&self.dest, &name.to_string_lossy()),
            _ => target.path.clone(),
        };
        let placed = Placed { item, size, path };
        let mut line = serde_json::to_vec(&placed)?;
        line.push(b'\n');
        log.0.write_all(&line)?;
        let path = placed.path.clone();
        log.1.insert(item, placed);
        Ok(path)
    }

    /// A whole file.
    pub(super) fn save(&self, item: u32, data: &[u8]) -> Result<(), String> {
        let result = (|| {
            let naming = lock(&NAMING);
            let path = self.claim(item, data.len() as u64)?;
            let mut file = File::create(&path)?;
            drop(naming);
            let written = file.write_all(data);
            if written.is_err() {
                // Half a file isn't left to be seen.
                drop(file);
                let _ = fs::remove_file(&path);
            }
            written
        })();
        result.map_err(|e| self.error(item, e))
    }

    /// A file that is whole now, from the staging folder.
    pub(super) fn move_in(&self, item: u32, size: u64, from: &Path) -> Result<(), String> {
        let _naming = lock(&NAMING);
        self.claim(item, size)
            .and_then(|path| fs::rename(from, path))
            .map_err(|e| self.error(item, e))
    }

    pub(super) fn error(&self, item: u32, e: io::Error) -> String {
        let path = &self.targets[item as usize].path;
        format!("Couldn't write {}: {e}", path.display())
    }

    /// For describing a failed attempt.
    pub(super) fn left(&self) -> (Folders, Journal) {
        (self.folders.clone(), lock(&self.log).1.clone())
    }

    /// Like `finalize`: where to find it, and what deleting it removes.
    pub(super) fn result(&self) -> (PathBuf, Vec<PathBuf>) {
        let mut tops: Vec<PathBuf> = self.folders.values().cloned().collect();
        tops.extend(
            lock(&self.log)
                .1
                .values()
                .filter(|p| self.targets[p.item as usize].loose)
                .map(|p| p.path.clone()),
        );
        let location = match tops.as_slice() {
            [one] => one.clone(),
            _ => self.dest.clone(),
        };
        (location, tops)
    }

    /// Removes the files it placed, and its folders unless something else
    /// was put in them.
    pub(super) fn undo(&self) {
        for p in lock(&self.log).1.values() {
            let _ = fs::remove_file(&p.path);
        }
        self.remove_empty_folders();
    }

    /// A failed transfer doesn't leave empty folders; one that continues it
    /// makes them again.
    pub(super) fn remove_empty_folders(&self) {
        let mut dirs: Vec<&PathBuf> = self.dirs.iter().collect();
        dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
        for dir in dirs {
            // Fails, as it should, when there is something in it.
            let _ = fs::remove_dir(dir);
        }
    }
}
