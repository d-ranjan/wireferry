//! Receiving straight into the download folder, for phones: Android keeps a
//! list of every file there, so moving a finished folder of many small files
//! out of staging takes seconds (`docs/android.md#receiving`).
//!
//! A file that arrives in one chunk is written where it belongs at once,
//! several at a time. A larger one grows in the staging folder and moves when
//! it is whole. So what is visible is complete, except for a folder that is
//! still being filled.
//!
//! A journal in the staging folder says where each file goes before it goes
//! there, and when it is whole: for resuming (also after Android ended the
//! app) and for undoing. Files are noted in the order they were sent.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex};

use serde::{Deserialize, Serialize};

use crate::media_list::MediaList;
use crate::model::lock;
use crate::proto::{CHUNK, Item, Resume};
use crate::util;

/// In the staging folder: one JSON [`Placed`] per line.
const JOURNAL: &str = "placed.jsonl";
/// In the staging folder: the path of each file given to [`MediaList`], as
/// JSON, one per line. Gone once those that never arrived are taken out again.
const REGISTERED: &str = "registered.jsonl";

/// Files added to Android's list at a time.
const BATCH: usize = 500;
/// How many may be in the list before they are created.
const AHEAD: usize = 500;
/// With fewer files adding them together gains nothing.
const FEW: usize = 8;

/// Names chosen by running transfers for what isn't there yet, so two can't
/// choose the same one.
static TAKEN: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Default, Debug)]
#[serde(rename_all = "lowercase")]
enum State {
    /// Being written.
    Half,
    #[default]
    Whole,
    /// Whole, from an earlier attempt that this one continues, but after the
    /// point where it continues. Sent again, but not written again.
    Earlier,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Placed {
    item: u32,
    size: u64,
    path: PathBuf,
    #[serde(default)]
    state: State,
}

impl Placed {
    fn is_there(&self) -> bool {
        self.state != State::Half
            && fs::metadata(&self.path).is_ok_and(|m| m.is_file() && m.len() == self.size)
    }
}

/// By item. A later line for the same item replaces the earlier one.
pub(super) type Journal = BTreeMap<u32, Placed>;

/// The folders a transfer made in the download folder, by the name they were
/// sent with (they can have got a ` (n)`).
pub(super) type Folders = BTreeMap<String, PathBuf>;

/// What an earlier attempt left. A line cut short by a crash is ignored: its
/// file wasn't created yet, or counts as incomplete.
pub(super) fn read_journal(staging: &Path) -> Journal {
    read_lines::<Placed>(&staging.join(JOURNAL))
        .map(|p| (p.item, p))
        .collect()
}

fn read_lines<T: serde::de::DeserializeOwned>(path: &Path) -> impl Iterator<Item = T> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<T> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    lines.into_iter()
}

/// The app ended while receiving, having started at `began`: removes the
/// files it was writing, and says where to continue.
pub(super) fn recover(journal: &mut Journal, began: Resume) -> Resume {
    let with_data = || journal.values().filter(|p| p.size > 0);
    let half = with_data().find(|p| p.state == State::Half);
    let last = with_data().rfind(|p| p.state == State::Whole && p.item >= began.item);
    let at = match (half, last) {
        (Some(half), _) => Resume {
            item: half.item,
            offset: 0,
        },
        (None, Some(last)) => Resume {
            item: last.item + 1,
            offset: 0,
        },
        (None, None) => began,
    };
    for p in journal.values().filter(|p| p.state == State::Half) {
        let _ = fs::remove_file(&p.path);
    }
    drop_unfinished(journal);
    at
}

/// Of an attempt that ended by itself: what it couldn't finish is gone.
pub(super) fn drop_unfinished(journal: &mut Journal) {
    journal.retain(|_, p| p.state != State::Half);
}

/// The app ended while files were in Android's list that hadn't arrived yet.
pub(super) fn forget_registered(staging: &Path, list: Option<&Arc<dyn MediaList>>) {
    let file = staging.join(REGISTERED);
    if let Some(list) = list {
        let gone: Vec<PathBuf> = read_lines::<PathBuf>(&file)
            .filter(|p| fs::symlink_metadata(p).is_err())
            .collect();
        if !gone.is_empty() {
            list.forget(&gone);
        }
    }
    let _ = fs::remove_file(file);
}

/// Whether everything before `at` is still where it was put.
pub(super) fn intact(journal: &Journal, at: Resume) -> bool {
    journal
        .values()
        .filter(|p| p.item < at.item || p.size == 0)
        .all(Placed::is_there)
}

struct Target {
    /// For one directly in the download folder, before it gets a free name.
    path: PathBuf,
    /// Directly in the download folder.
    loose: bool,
}

/// Files in Android's list that aren't created yet.
#[derive(Default)]
struct Registered {
    files: BTreeMap<u32, String>,
    /// Items before this one have had their turn.
    upto: usize,
    /// Nothing more will be written.
    over: bool,
}

pub(super) struct InPlace {
    staging: PathBuf,
    folders: Folders,
    /// Every folder in them, and they themselves.
    dirs: Vec<PathBuf>,
    targets: Vec<Target>,
    /// Where one that arrives alone, or several, can be shown.
    dest: PathBuf,
    log: Mutex<(File, Journal)>,
    /// Names given to loose files before they are created.
    names: Mutex<BTreeMap<u32, PathBuf>>,
    /// What it has in [`TAKEN`].
    taken: Mutex<Vec<PathBuf>>,
    list: Option<Arc<dyn MediaList>>,
    /// The first item this attempt receives.
    first: usize,
    registered: Mutex<Registered>,
    wake: Condvar,
}

impl Drop for InPlace {
    fn drop(&mut self) {
        let mut taken = lock(&TAKEN);
        for path in lock(&self.taken).drain(..) {
            taken.remove(&path);
        }
    }
}

impl InPlace {
    /// Makes the folders and empty files. `earlier`: what the attempt this
    /// one continues left, and where it continues.
    pub(super) fn start(
        staging: &Path,
        dest: &Path,
        items: &[Item],
        comps: &[Vec<String>],
        earlier: Option<(Folders, Journal, Resume)>,
        list: Option<Arc<dyn MediaList>>,
    ) -> Result<Self, String> {
        let failed = |path: &Path, e: io::Error| format!("Couldn't create {}: {e}", path.display());
        fs::create_dir_all(staging).map_err(|e| failed(staging, e))?;
        let journal = staging.join(JOURNAL);
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&journal)
            .map_err(|e| failed(&journal, e))?;
        let (folders, placed, first) = match earlier {
            Some((folders, placed, at)) => (folders, placed, at.item),
            None => Default::default(),
        };
        let again: Vec<Placed> = placed
            .values()
            .filter(|p| p.item >= first && p.size > 0 && p.state == State::Whole)
            .cloned()
            .collect();
        let small = |i: &&Item| !i.dir && i.size > 0 && i.size <= CHUNK;
        let many = items.iter().skip(first as usize).filter(small).count() >= FEW;
        let mut this = Self {
            staging: staging.to_path_buf(),
            folders,
            dirs: Vec::new(),
            targets: Vec::new(),
            dest: dest.to_path_buf(),
            log: Mutex::new((log, placed)),
            names: Mutex::default(),
            taken: Mutex::default(),
            list: list.filter(|_| many),
            first: first as usize,
            registered: Mutex::default(),
            wake: Condvar::new(),
        };
        for p in again {
            this.note(p.item, p.size, &p.path, State::Earlier)
                .map_err(|e| failed(&journal, e))?;
        }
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
                let path = self.place(i);
                self.note(i, 0, &path, State::Half)
                    .map_err(|e| self.error(i, e))?;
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
        let path = self.free_name(&self.dest, top);
        fs::create_dir(&path).map_err(|e| format!("Couldn't create {}: {e}", path.display()))?;
        self.folders.insert(top.to_string(), path.clone());
        self.dirs.push(path.clone());
        Ok(path)
    }

    /// `name`, or `name (1)`, `name (2)`…: one that is free, and stays so for
    /// this transfer.
    fn free_name(&self, dir: &Path, name: &str) -> PathBuf {
        let mut taken = lock(&TAKEN);
        let mut candidate = dir.join(name);
        let mut n = 1;
        while taken.contains(&candidate) || fs::symlink_metadata(&candidate).is_ok() {
            candidate = dir.join(util::with_suffix(name, n));
            n += 1;
        }
        taken.insert(candidate.clone());
        lock(&self.taken).push(candidate.clone());
        candidate
    }

    /// Another name in the same folder.
    fn other_name(&self, path: &Path) -> PathBuf {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.free_name(path.parent().unwrap_or(&self.dest), &name)
    }

    /// Where `item` goes.
    fn place(&self, item: u32) -> PathBuf {
        let target = &self.targets[item as usize];
        if !target.loose {
            return target.path.clone();
        }
        lock(&self.names)
            .entry(item)
            .or_insert_with(|| self.other_name(&target.path))
            .clone()
    }

    fn note(&self, item: u32, size: u64, path: &Path, state: State) -> io::Result<()> {
        let placed = Placed {
            item,
            size,
            path: path.to_path_buf(),
            state,
        };
        let mut line = serde_json::to_vec(&placed)?;
        line.push(b'\n');
        let mut log = lock(&self.log);
        log.0.write_all(&line)?;
        log.1.insert(item, placed);
        Ok(())
    }

    fn noted(&self, item: u32) -> Option<Placed> {
        lock(&self.log).1.get(&item).cloned()
    }

    /// Adds the small files to Android's list, ahead of the data. In a thread
    /// of its own; ends when all are in it or nothing more is written.
    pub(super) fn register_ahead(&self, items: &[Item]) {
        let Some(list) = &self.list else { return };
        let small = |i: &usize| {
            let item = &items[*i];
            let there = || self.noted(*i as u32).is_some_and(|p| p.is_there());
            !item.dir && item.size > 0 && item.size <= CHUNK && !there()
        };
        let mut note = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.staging.join(REGISTERED));
        let mut upto = self.first;
        while upto < items.len() {
            let mut batch = Vec::with_capacity(BATCH);
            while upto < items.len() && batch.len() < BATCH {
                if small(&upto) {
                    batch.push(upto as u32);
                }
                upto += 1;
            }
            let paths: Vec<PathBuf> = batch.iter().map(|&i| self.place(i)).collect();
            // Noted first, for when the app ends before they are created.
            let noted = note.as_mut().is_ok_and(|file| {
                let lines: Result<String, _> = paths
                    .iter()
                    .map(|p| serde_json::to_string(p).map(|line| line + "\n"))
                    .collect();
                lines.is_ok_and(|lines| file.write_all(lines.as_bytes()).is_ok())
            });
            let uris = if noted && !paths.is_empty() {
                list.register(&paths)
            } else {
                Vec::new()
            };
            let mut r = lock(&self.registered);
            for (item, uri) in batch.into_iter().zip(uris) {
                if let Some(uri) = uri {
                    r.files.insert(item, uri);
                }
            }
            r.upto = upto;
            self.wake.notify_all();
            while !r.over && r.files.len() >= AHEAD {
                r = self.wake.wait(r).unwrap_or_else(|e| e.into_inner());
            }
            if r.over {
                return;
            }
        }
    }

    /// Nothing more will be claimed.
    pub(super) fn stop_registering(&self) {
        lock(&self.registered).over = true;
        self.wake.notify_all();
    }

    /// Takes files that didn't arrive out of Android's list. Once every
    /// writer has ended.
    pub(super) fn forget_rest(&self) {
        let Some(list) = &self.list else { return };
        let rest = std::mem::take(&mut lock(&self.registered).files);
        let paths: Vec<PathBuf> = rest.keys().map(|&item| self.place(item)).collect();
        if !paths.is_empty() {
            list.forget(&paths);
        }
        let _ = fs::remove_file(self.staging.join(REGISTERED));
    }

    /// Whether `item` is in Android's list, waiting for its turn if need be.
    fn is_registered(&self, item: u32) -> bool {
        if self.list.is_none() {
            return false;
        }
        let mut r = lock(&self.registered);
        while !r.over && r.upto <= item as usize {
            r = self.wake.wait(r).unwrap_or_else(|e| e.into_inner());
        }
        r.files.contains_key(&item)
    }

    fn take_registered(&self, item: u32) -> Option<String> {
        self.list.as_ref()?;
        let uri = lock(&self.registered).files.remove(&item);
        self.wake.notify_all();
        uri
    }

    /// Notes where `item` goes before it goes there, in the order the items
    /// were sent. `false`: it is there already, from an earlier attempt.
    pub(super) fn claim(&self, item: u32, size: u64) -> Result<bool, String> {
        if let Some(p) = self.noted(item)
            && p.is_there()
        {
            return self
                .note(item, size, &p.path, State::Whole)
                .map(|()| false)
                .map_err(|e| self.error(item, e));
        }
        let mut path = self.place(item);
        // Someone put a file of that name in the folder. (Android keeps the
        // name of a registered one free.)
        if !self.is_registered(item) && fs::symlink_metadata(&path).is_ok() {
            path = self.other_name(&path);
        }
        self.note(item, size, &path, State::Half)
            .map(|()| true)
            .map_err(|e| self.error(item, e))
    }

    /// A whole file that was claimed. Several threads may do this at once.
    pub(super) fn save(&self, item: u32, data: &[u8]) -> Result<(), String> {
        self.write(item, data).map_err(|e| self.error(item, e))
    }

    fn write(&self, item: u32, data: &[u8]) -> io::Result<()> {
        let size = data.len() as u64;
        let mut path = self
            .noted(item)
            .map_or_else(|| self.place(item), |p| p.path);
        let mut file = None;
        if let (Some(list), Some(uri)) = (&self.list, self.take_registered(item)) {
            match list.create(&uri) {
                Ok(f) => file = Some(f),
                Err(e) => {
                    log::warn!("Android didn't create a registered file: {e}");
                    list.forget(std::slice::from_ref(&path));
                }
            }
        }
        let mut file = match file {
            Some(f) => f,
            None => loop {
                // Never over a file that is there.
                match OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(f) => break Box::new(f) as Box<dyn Write + Send>,
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        path = self.other_name(&path);
                        self.note(item, size, &path, State::Half)?;
                    }
                    Err(e) => return Err(e),
                }
            },
        };
        let written = file.write_all(data);
        drop(file);
        if let Err(e) = written {
            // Half a file isn't left to be seen.
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        self.note(item, size, &path, State::Whole)
    }

    /// A file that is whole now, from the staging folder.
    pub(super) fn move_in(&self, item: u32, size: u64, from: &Path) -> Result<(), String> {
        if !self.claim(item, size)? {
            let _ = fs::remove_file(from);
            return Ok(());
        }
        let moved = (|| {
            let path = self
                .noted(item)
                .map_or_else(|| self.place(item), |p| p.path);
            // A small one that came in several chunks after all.
            if let (Some(list), Some(_)) = (&self.list, self.take_registered(item)) {
                list.forget(std::slice::from_ref(&path));
            }
            fs::rename(from, &path)?;
            self.note(item, size, &path, State::Whole)
        })();
        moved.map_err(|e| self.error(item, e))
    }

    pub(super) fn error(&self, item: u32, e: io::Error) -> String {
        let path = &self.targets[item as usize].path;
        format!("Couldn't write {}: {e}", path.display())
    }

    /// For describing a failed attempt.
    pub(super) fn left(&self) -> (Folders, Journal) {
        let mut journal = lock(&self.log).1.clone();
        drop_unfinished(&mut journal);
        (self.folders.clone(), journal)
    }

    /// Like `finalize`: where to find it, and what deleting it removes.
    pub(super) fn result(&self) -> (PathBuf, Vec<PathBuf>) {
        let mut tops: Vec<PathBuf> = self.folders.values().cloned().collect();
        tops.extend(
            lock(&self.log)
                .1
                .values()
                .filter(|p| self.targets[p.item as usize].loose && p.state != State::Half)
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
            if p.state != State::Half {
                let _ = fs::remove_file(&p.path);
            }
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
