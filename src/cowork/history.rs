//! Old versions of files, kept inside the shared folder
//! (`.lanshare\history\<path>\Report 2026-10-07 14.32.docx`).
//!
//! Every PC keeps its own history; it never syncs. A version is kept whenever
//! syncing replaces or deletes a file, and nothing is overwritten or deleted
//! without first being moved here.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};

use super::db::Db;
use super::fsx;
use super::paths::{self, META_DIR};

/// An old version is kept this long after it was replaced.
const KEEP_REPLACED_DAYS: i64 = 7;
/// A deleted file is kept this long.
const KEEP_DELETED_DAYS: i64 = 30;
/// At most this many versions of one file.
const MAX_VERSIONS: usize = 10;
const DAY_MS: i64 = 86_400_000;

pub fn dir(root: &Path) -> PathBuf {
    root.join(META_DIR).join("history")
}

/// `Report.docx` at 14:32 -> `Report 2026-10-07 14.32.docx` (made unique).
fn stored_name(history: &Path, rel: &str, at_ms: i64) -> String {
    let when = Local
        .timestamp_millis_opt(at_ms)
        .single()
        .unwrap_or_else(Local::now);
    let name = paths::name(rel);
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let parent = paths::parent(rel);
    let join = |file: String| {
        if parent.is_empty() {
            file
        } else {
            format!("{parent}/{file}")
        }
    };
    let first = join(format!("{stem} {}{ext}", when.format("%Y-%m-%d %H.%M")));
    if !history.join(&first).exists() {
        return first;
    }
    let seconds = join(format!("{stem} {}{ext}", when.format("%Y-%m-%d %H.%M.%S")));
    if !history.join(&seconds).exists() {
        return seconds;
    }
    (2..)
        .map(|n| {
            join(format!(
                "{stem} {} ({n}){ext}",
                when.format("%Y-%m-%d %H.%M.%S")
            ))
        })
        .find(|candidate| !history.join(candidate).exists())
        .expect("an unused name exists")
}

/// Move the file at `path` (`rel` inside the folder `root`) into history.
/// Fails without changing anything when another program has it open.
pub fn keep(
    db: &Db,
    folder: &str,
    root: &Path,
    rel: &str,
    path: &Path,
    deleted: bool,
) -> io::Result<()> {
    let history = dir(root);
    let now = fsx::now_ms();
    let stored = stored_name(&history, rel, now);
    let target = history.join(&stored);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::rename(path, &target)?;
    db.add_version(folder, &paths::fold(rel), rel, &stored, now, deleted);
    Ok(())
}

/// Delete versions past their retention (call at startup and once a day).
pub fn apply_retention(db: &Db, folder: &str, root: &Path, now_ms: i64) {
    let history = dir(root);
    let versions = db.all_versions(folder);
    let mut seen_per_file = 0usize;
    let mut current = String::new();
    for v in versions {
        // Versions come grouped by file, newest first.
        if v.key != current {
            current = v.key.clone();
            seen_per_file = 0;
        }
        seen_per_file += 1;
        let limit = if v.deleted {
            KEEP_DELETED_DAYS
        } else {
            KEEP_REPLACED_DAYS
        };
        if now_ms - v.at > limit * DAY_MS || seen_per_file > MAX_VERSIONS {
            let _ = fs::remove_file(history.join(&v.stored));
            db.delete_version(v.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_versions_get_dated_unique_names_and_retention_applies() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = Db::open(None).unwrap();
        let file = root.join("Report.docx");
        for i in 0..3 {
            fs::write(&file, format!("v{i}")).unwrap();
            keep(&db, "f", root, "Report.docx", &file, false).unwrap();
        }
        let versions = db.versions_of("f", "report.docx");
        assert_eq!(versions.len(), 3);
        let mut names: Vec<_> = versions.iter().map(|v| v.stored.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 3, "names are unique");
        assert!(names[0].starts_with("Report 20") && names[0].ends_with(".docx"));
        assert!(!file.exists());
        assert!(history_file_exists(root, &names[0]));

        // Nested paths keep their folder.
        fs::create_dir_all(root.join("a")).unwrap();
        let nested = root.join("a").join("b");
        fs::write(&nested, "x").unwrap();
        keep(&db, "f", root, "a/b", &nested, true).unwrap();
        let v = &db.versions_of("f", "a/b")[0];
        assert!(v.stored.starts_with("a/b 20") && v.deleted);

        // Old replaced versions go after 7 days, deleted ones after 30.
        let now = fsx::now_ms();
        apply_retention(&db, "f", root, now + 8 * DAY_MS);
        assert_eq!(db.versions_of("f", "report.docx").len(), 0);
        assert_eq!(db.versions_of("f", "a/b").len(), 1);
        apply_retention(&db, "f", root, now + 31 * DAY_MS);
        assert_eq!(db.versions_of("f", "a/b").len(), 0);
        assert!(!history_file_exists(root, &names[0]));
    }

    #[test]
    fn at_most_ten_versions_are_kept_oldest_first_out() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(None).unwrap();
        for i in 0..13 {
            db.add_version("f", "x", "x", &format!("x {i}"), 1000 + i, false);
        }
        apply_retention(&db, "f", dir.path(), 2000);
        let left = db.versions_of("f", "x");
        assert_eq!(left.len(), 10);
        assert_eq!(left.last().unwrap().at, 1003);
    }

    fn history_file_exists(root: &Path, stored: &str) -> bool {
        super::dir(root).join(stored).exists()
    }
}
