//! See `docs/cowork.md#paths`.

use std::io;
use std::path::{Path, PathBuf};

/// The hidden folder inside a shared folder (ID file, incoming files, history).
pub const META_DIR: &str = ".lanshare";
const MAX_LEN: usize = 400;

pub fn check(rel: &str) -> Result<(), &'static str> {
    if rel.is_empty() {
        return Err("empty path");
    }
    if rel.chars().count() > MAX_LEN {
        return Err("path too long");
    }
    if rel.starts_with('/') || rel.starts_with('\\') {
        return Err("absolute path");
    }
    if rel.contains('\\') {
        return Err("backslash in path");
    }
    for (i, part) in rel.split('/').enumerate() {
        if part.is_empty() || part == "." || part == ".." {
            return Err("bad path part");
        }
        if part.ends_with('.') || part.ends_with(' ') {
            return Err("path part ends in a dot or space");
        }
        if part
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return Err("character not allowed");
        }
        if is_reserved(part) {
            return Err("reserved name");
        }
        if is_short_name(part) {
            return Err("short 8.3 name");
        }
        if i == 0 && part.eq_ignore_ascii_case(META_DIR) {
            return Err("inside the AntarShare folder");
        }
    }
    Ok(())
}

/// `CON`, `NUL`, `COM1`... with or without an extension.
fn is_reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']))
        })
}

/// Looks like an 8.3 short name (`REPORT~1.DOC`), which Windows can resolve
/// to a different file.
fn is_short_name(part: &str) -> bool {
    let (base, ext) = part.rsplit_once('.').unwrap_or((part, ""));
    if base.len() > 8 || ext.len() > 3 {
        return false;
    }
    match base.rsplit_once('~') {
        Some((head, digits)) => {
            !head.is_empty() && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

/// Windows treats names that differ only in case as the same file.
pub fn fold(rel: &str) -> String {
    rel.to_lowercase()
}

/// Every part that already exists must be a plain file or folder: junctions
/// and links are refused, so a path can't lead out of `root`.
///
/// On Linux, where names differ in capitals, a part that doesn't exist as
/// written is the one there that differs only in capitals (the first, as
/// files are sorted, when there are several: see [`is_case_twin`]), so a path
/// from the other PC finds its file.
pub fn resolve(root: &Path, rel: &str) -> io::Result<PathBuf> {
    resolve_in(root, rel, true)
}

/// Exactly as written: for what was found on this PC.
pub fn resolve_exact(root: &Path, rel: &str) -> io::Result<PathBuf> {
    resolve_in(root, rel, false)
}

fn resolve_in(root: &Path, rel: &str, any_case: bool) -> io::Result<PathBuf> {
    check(rel).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        path.push(part);
        if any_case
            && cfg!(unix)
            && std::fs::symlink_metadata(&path).is_err()
            && let Some(found) = path.parent().and_then(|dir| same_but_case(dir, part))
        {
            path.set_file_name(found);
        }
        match std::fs::symlink_metadata(&path) {
            Ok(m) if super::fsx::is_reparse_point(&m) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "link inside the shared folder",
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(path)
}

/// The first name in `dir`, as files are sorted, that is `part` in other
/// capitals.
fn same_but_case(dir: &Path, part: &str) -> Option<std::ffi::OsString> {
    let folded = fold(part);
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| n.to_str().is_some_and(|n| fold(n) == folded))
        .min()
}

/// Linux: a part of `rel` has a name in its folder that differs only in
/// capitals and comes first as files are sorted. Windows can't hold both, so
/// only the first is shared.
#[cfg(unix)]
pub fn is_case_twin(root: &Path, rel: &str) -> bool {
    let mut dir = root.to_path_buf();
    for part in rel.split('/') {
        if same_but_case(&dir, part)
            .is_some_and(|first| first.as_os_str() < std::ffi::OsStr::new(part))
        {
            return true;
        }
        dir.push(part);
    }
    false
}

/// The path on this PC, part by part.
pub fn native(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(rel.split('/'));
    path
}

/// `a/b/c.txt`; `None` outside `root`.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

pub fn name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Empty for the top level.
pub fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(p, _)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_pass() {
        for ok in [
            "a.txt",
            "Reports/2026/Q3 report.docx",
            "dir/.hidden",
            "ünïcode/файл.txt",
            "a b/c d",
            "CONSOLE.txt",
            "report~.doc",
            ".lanshare-notes/x",
        ] {
            assert_eq!(check(ok), Ok(()), "{ok}");
        }
    }

    #[test]
    fn every_rule_refuses() {
        let bad = [
            "",
            "/etc/passwd",
            "\\\\server\\share\\x",
            "\\\\?\\C:\\x",
            "C:/x",
            "C:x",
            "a/../b",
            "../a",
            "a/./b",
            "a//b",
            "a/",
            "a.",
            "a /b",
            "a/b ",
            "a<b",
            "a>b",
            "a:b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "a\u{1}b",
            "a\\b",
            "CON",
            "con.txt",
            "dir/NUL.tar.gz",
            "COM1",
            "lpt9.x",
            "REPORT~1.DOC",
            "PROGRA~1",
            "a/PROGR~12/x",
            ".lanshare/id",
            ".LANSHARE/history/x",
        ];
        for b in bad {
            assert!(check(b).is_err(), "{b:?} should be refused");
        }
        assert!(check(&"a".repeat(401)).is_err());
        assert!(check(&"a".repeat(400)).is_ok());
    }

    #[test]
    fn fold_ignores_case_only() {
        assert_eq!(fold("Reports/A.DOCX"), fold("reports/a.docx"));
        assert_ne!(fold("a"), fold("b"));
    }

    #[test]
    fn resolve_stays_inside_and_refuses_junctions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        assert_eq!(resolve(&root, "sub/f.txt").unwrap(), root.join("sub/f.txt"));
        assert!(resolve(&root, "../outside").is_err());
        // A link pointing out of the folder.
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, root.join("jump")).is_ok();
        // A junction pointing out of the folder.
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(root.join("jump"))
            .arg(&outside)
            .output()
            .unwrap()
            .status
            .success();
        if made {
            assert!(resolve(&root, "jump/x.txt").is_err());
        }
    }

    #[test]
    fn relative_and_parts() {
        let root = Path::new("C:/r");
        assert_eq!(
            relative(root, Path::new("C:/r/a/b.txt")).as_deref(),
            Some("a/b.txt")
        );
        assert_eq!(relative(root, Path::new("C:/r")), None);
        assert_eq!(relative(root, Path::new("C:/x/a")), None);
        assert_eq!(name("a/b/c.txt"), "c.txt");
        assert_eq!(parent("a/b/c.txt"), "a/b");
        assert_eq!(parent("c.txt"), "");
    }
}
