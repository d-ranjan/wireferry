//! Shared folders, the files in them and their versions, in SQLite
//! (`cowork.db` next to the config).
//!
//! Every method logs a failure and returns an empty result instead of an
//! error: a database that can't be written must not take the engine down.
//! (A missing record just means the file is looked at again.)

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::model::lock;

const SCHEMA: &str = "
    CREATE TABLE folders (
        id    TEXT PRIMARY KEY,
        peer  TEXT NOT NULL,
        name  TEXT NOT NULL,
        path  TEXT,
        state TEXT NOT NULL
    );
    CREATE TABLE files (
        folder TEXT NOT NULL,
        key    TEXT NOT NULL,
        path   TEXT NOT NULL,
        size   INTEGER NOT NULL,
        mtime  INTEGER NOT NULL,
        hash   TEXT,
        agreed TEXT,
        PRIMARY KEY (folder, key)
    );
    CREATE INDEX files_by_hash ON files (folder, hash);
    CREATE TABLE versions (
        id      INTEGER PRIMARY KEY AUTOINCREMENT,
        folder  TEXT NOT NULL,
        key     TEXT NOT NULL,
        path    TEXT NOT NULL,
        stored  TEXT NOT NULL,
        at      INTEGER NOT NULL,
        deleted INTEGER NOT NULL
    );
    CREATE INDEX versions_by_file ON versions (folder, key);
    CREATE TABLE marks (
        folder TEXT NOT NULL,
        key    TEXT NOT NULL,
        PRIMARY KEY (folder, key)
    );
";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderState {
    /// This PC asked; the other hasn't answered.
    Offered,
    /// The other PC asked; the person here hasn't answered.
    Requested,
    Active,
    /// This PC stopped sharing; the other PC hasn't been told yet.
    Stopping,
}

impl FolderState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Offered => "offered",
            Self::Requested => "requested",
            Self::Active => "active",
            Self::Stopping => "stopping",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "offered" => Self::Offered,
            "requested" => Self::Requested,
            "stopping" => Self::Stopping,
            _ => Self::Active,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FolderRow {
    pub id: String,
    pub peer: String,
    /// The folder's name as the sharing PC calls it.
    pub name: String,
    /// Where it is on this PC (none until the request is accepted).
    pub path: Option<PathBuf>,
    pub state: FolderState,
}

/// What this PC knows about one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRow {
    pub key: String,
    /// The path in the case it was first seen in.
    pub path: String,
    pub size: u64,
    pub mtime: i64,
    /// The contents now (`None`: deleted here).
    pub hash: Option<String>,
    /// The contents both PCs last agreed on.
    pub agreed: Option<String>,
}

#[derive(Clone, Debug)]
pub struct VersionRow {
    pub id: i64,
    pub key: String,
    pub path: String,
    /// Where it is stored, relative to the folder's history.
    pub stored: String,
    /// When it was replaced (milliseconds since 1970).
    pub at: i64,
    pub deleted: bool,
}

pub struct Db {
    conn: Mutex<Connection>,
}

fn file_row(r: &Row) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        key: r.get(0)?,
        path: r.get(1)?,
        size: r.get::<_, i64>(2)? as u64,
        mtime: r.get(3)?,
        hash: r.get(4)?,
        agreed: r.get(5)?,
    })
}

fn version_row(r: &Row) -> rusqlite::Result<VersionRow> {
    Ok(VersionRow {
        id: r.get(0)?,
        key: r.get(1)?,
        path: r.get(2)?,
        stored: r.get(3)?,
        at: r.get(4)?,
        deleted: r.get::<_, i64>(5)? != 0,
    })
}

const FILE_COLUMNS: &str = "key, path, size, mtime, hash, agreed";
const VERSION_COLUMNS: &str = "id, key, path, stored, at, deleted";

/// Log a failed query and fall back to the default.
fn logged<T: Default>(what: &str, r: rusqlite::Result<T>) -> T {
    r.unwrap_or_else(|e| {
        log::warn!("co-work database: {what}: {e}");
        T::default()
    })
}

impl Db {
    /// The database at `path`, or in memory (tests) for `None`.
    pub fn open(path: Option<&Path>) -> rusqlite::Result<Db> {
        let conn = match path {
            Some(path) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                Connection::open(path)?
            }
            None => Connection::open_in_memory()?,
        };
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        // Every query is prepared once and reused.
        conn.set_prepared_statement_cache_capacity(32);
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 {
            conn.execute_batch(SCHEMA)?;
            conn.pragma_update(None, "user_version", 1)?;
        }
        Ok(Db {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        lock(&self.conn)
    }

    // Folders

    pub fn folders(&self) -> Vec<FolderRow> {
        let c = self.conn();
        logged(
            "folders",
            (|| {
                let mut q = c.prepare_cached("SELECT id, peer, name, path, state FROM folders")?;
                q.query_map([], |r| {
                    Ok(FolderRow {
                        id: r.get(0)?,
                        peer: r.get(1)?,
                        name: r.get(2)?,
                        path: r.get::<_, Option<String>>(3)?.map(PathBuf::from),
                        state: FolderState::parse(&r.get::<_, String>(4)?),
                    })
                })?
                .collect()
            })(),
        )
    }

    pub fn put_folder(&self, f: &FolderRow) {
        let path = f.path.as_ref().map(|p| p.to_string_lossy().into_owned());
        logged(
            "save folder",
            self.conn().prepare_cached("INSERT OR REPLACE INTO folders (id, peer, name, path, state) VALUES (?1, ?2, ?3, ?4, ?5)").and_then(|mut q| q.execute(params![f.id, f.peer, f.name, path, f.state.as_str()])),
        );
    }

    /// The folder and everything recorded about it.
    pub fn delete_folder(&self, id: &str) {
        let c = self.conn();
        for table in ["files", "versions", "marks"] {
            logged(
                "delete folder data",
                c.prepare_cached(&format!("DELETE FROM {table} WHERE folder = ?1"))
                    .and_then(|mut q| q.execute([id])),
            );
        }
        logged(
            "delete folder",
            c.prepare_cached("DELETE FROM folders WHERE id = ?1")
                .and_then(|mut q| q.execute([id])),
        );
    }

    // Files

    pub fn file(&self, folder: &str, key: &str) -> Option<FileRow> {
        let c = self.conn();
        logged(
            "read file",
            c.prepare_cached(&format!(
                "SELECT {FILE_COLUMNS} FROM files WHERE folder = ?1 AND key = ?2"
            ))
            .and_then(|mut q| q.query_row(params![folder, key], file_row))
            .optional(),
        )
    }

    pub fn files(&self, folder: &str) -> Vec<FileRow> {
        let c = self.conn();
        logged(
            "read files",
            (|| {
                let mut q = c.prepare_cached(&format!(
                    "SELECT {FILE_COLUMNS} FROM files WHERE folder = ?1 ORDER BY key"
                ))?;
                q.query_map([folder], file_row)?.collect()
            })(),
        )
    }

    /// A present file with this content, if any (to copy instead of fetch).
    pub fn file_with_hash(&self, folder: &str, hash: &str) -> Option<FileRow> {
        let c = self.conn();
        logged(
            "find by hash",
            c.prepare_cached(&format!(
                "SELECT {FILE_COLUMNS} FROM files WHERE folder = ?1 AND hash = ?2 LIMIT 1"
            ))
            .and_then(|mut q| q.query_row(params![folder, hash], file_row))
            .optional(),
        )
    }

    pub fn put_file(&self, folder: &str, f: &FileRow) {
        logged(
            "save file",
            self.conn().prepare_cached("INSERT OR REPLACE INTO files (folder, key, path, size, mtime, hash, agreed) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)").and_then(|mut q| q.execute(params![folder, f.key, f.path, f.size as i64, f.mtime, f.hash, f.agreed])),
        );
    }

    /// Save many rows in one transaction.
    pub fn put_files(&self, folder: &str, rows: &[FileRow]) {
        let mut c = self.conn();
        logged(
            "save files",
            (|| {
                let tx = c.transaction()?;
                {
                    let mut q = tx.prepare_cached(
                    "INSERT OR REPLACE INTO files (folder, key, path, size, mtime, hash, agreed) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                    for f in rows {
                        q.execute(params![
                            folder,
                            f.key,
                            f.path,
                            f.size as i64,
                            f.mtime,
                            f.hash,
                            f.agreed
                        ])?;
                    }
                }
                tx.commit()
            })(),
        );
    }

    pub fn delete_file(&self, folder: &str, key: &str) {
        logged(
            "delete file",
            self.conn()
                .prepare_cached("DELETE FROM files WHERE folder = ?1 AND key = ?2")
                .and_then(|mut q| q.execute(params![folder, key])),
        );
    }

    // Versions

    pub fn add_version(
        &self,
        folder: &str,
        key: &str,
        path: &str,
        stored: &str,
        at: i64,
        deleted: bool,
    ) {
        logged(
            "save version",
            self.conn().prepare_cached("INSERT INTO versions (folder, key, path, stored, at, deleted) VALUES (?1, ?2, ?3, ?4, ?5, ?6)").and_then(|mut q| q.execute(params![folder, key, path, stored, at, deleted as i64])),
        );
    }

    /// The versions of one file, newest first.
    pub fn versions_of(&self, folder: &str, key: &str) -> Vec<VersionRow> {
        let c = self.conn();
        logged(
            "read versions",
            (|| {
                let mut q = c.prepare_cached(&format!(
                "SELECT {VERSION_COLUMNS} FROM versions WHERE folder = ?1 AND key = ?2 ORDER BY at DESC, id DESC"
            ))?;
                q.query_map(params![folder, key], version_row)?.collect()
            })(),
        )
    }

    pub fn all_versions(&self, folder: &str) -> Vec<VersionRow> {
        let c = self.conn();
        logged(
            "read versions",
            (|| {
                let mut q = c.prepare_cached(&format!(
                "SELECT {VERSION_COLUMNS} FROM versions WHERE folder = ?1 ORDER BY key, at DESC, id DESC"
            ))?;
                q.query_map([folder], version_row)?.collect()
            })(),
        )
    }

    pub fn version(&self, id: i64) -> Option<VersionRow> {
        let c = self.conn();
        logged(
            "read version",
            c.prepare_cached(&format!(
                "SELECT {VERSION_COLUMNS} FROM versions WHERE id = ?1"
            ))
            .and_then(|mut q| q.query_row([id], version_row))
            .optional(),
        )
    }

    pub fn delete_version(&self, id: i64) {
        logged(
            "delete version",
            self.conn()
                .prepare_cached("DELETE FROM versions WHERE id = ?1")
                .and_then(|mut q| q.execute([id])),
        );
    }

    // Read-only marks LANShare set on files

    pub fn marks(&self, folder: &str) -> Vec<String> {
        let c = self.conn();
        logged(
            "read marks",
            (|| {
                let mut q = c.prepare_cached("SELECT key FROM marks WHERE folder = ?1")?;
                q.query_map([folder], |r| r.get(0))?.collect()
            })(),
        )
    }

    pub fn add_mark(&self, folder: &str, key: &str) {
        logged(
            "save mark",
            self.conn()
                .prepare_cached("INSERT OR IGNORE INTO marks (folder, key) VALUES (?1, ?2)")
                .and_then(|mut q| q.execute(params![folder, key])),
        );
    }

    pub fn remove_mark(&self, folder: &str, key: &str) {
        logged(
            "delete mark",
            self.conn()
                .prepare_cached("DELETE FROM marks WHERE folder = ?1 AND key = ?2")
                .and_then(|mut q| q.execute(params![folder, key])),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &str, hash: Option<&str>, agreed: Option<&str>) -> FileRow {
        FileRow {
            key: key.into(),
            path: key.to_uppercase(),
            size: 3,
            mtime: 7,
            hash: hash.map(Into::into),
            agreed: agreed.map(Into::into),
        }
    }

    #[test]
    fn folders_files_versions_and_marks_round_trip() {
        let db = Db::open(None).unwrap();
        let folder = FolderRow {
            id: "f1".into(),
            peer: "ana".into(),
            name: "Reports".into(),
            path: Some(PathBuf::from("C:/Reports")),
            state: FolderState::Active,
        };
        db.put_folder(&folder);
        let back = db.folders();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].state, FolderState::Active);
        assert_eq!(back[0].path, folder.path);

        db.put_files(
            "f1",
            &[row("a", Some("h1"), None), row("b", None, Some("h2"))],
        );
        assert_eq!(db.file("f1", "a").unwrap().hash.as_deref(), Some("h1"));
        assert_eq!(db.file("f1", "b").unwrap().agreed.as_deref(), Some("h2"));
        assert_eq!(db.file_with_hash("f1", "h1").unwrap().key, "a");
        assert!(db.file_with_hash("f1", "zzz").is_none());
        assert!(db.file("f2", "a").is_none());
        db.delete_file("f1", "a");
        assert_eq!(db.files("f1").len(), 1);

        db.add_version("f1", "b", "B", "x/B 1", 100, false);
        db.add_version("f1", "b", "B", "x/B 2", 200, true);
        let versions = db.versions_of("f1", "b");
        assert_eq!(
            versions.iter().map(|v| v.at).collect::<Vec<_>>(),
            [200, 100]
        );
        assert!(versions[0].deleted);
        db.delete_version(versions[0].id);
        assert_eq!(db.all_versions("f1").len(), 1);

        db.add_mark("f1", "b");
        db.add_mark("f1", "b");
        assert_eq!(db.marks("f1"), ["b"]);
        db.remove_mark("f1", "b");
        assert!(db.marks("f1").is_empty());

        db.delete_folder("f1");
        assert!(db.folders().is_empty());
        assert!(db.files("f1").is_empty());
        assert!(db.all_versions("f1").is_empty());
    }
}
