//! The clipboard on Linux, through `arboard`: X11, which GNOME and KDE also
//! offer under Wayland and keep in step with it. macOS uses it too (its
//! pasteboard, where Finder puts copied files).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use wireferry::model::lock;

/// One for the whole run: on X11 what was copied is served by the program
/// that copied it, for as long as its clipboard lives.
fn clipboard() -> Option<&'static Mutex<arboard::Clipboard>> {
    static CLIPBOARD: OnceLock<Option<Mutex<arboard::Clipboard>>> = OnceLock::new();
    CLIPBOARD
        .get_or_init(|| match arboard::Clipboard::new() {
            Ok(c) => Some(Mutex::new(c)),
            Err(e) => {
                log::warn!("no clipboard: {e}");
                None
            }
        })
        .as_ref()
}

pub fn set_text(text: &str) {
    if let Some(c) = clipboard()
        && let Err(e) = lock(c).set_text(text)
    {
        log::warn!("couldn't copy: {e}");
    }
}

/// What was copied in the file manager, if the clipboard holds files;
/// empty otherwise.
pub fn files() -> Vec<PathBuf> {
    clipboard()
        .and_then(|c| lock(c).get().file_list().ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(clean)
        .collect()
}

/// GNOME Files under Wayland ends the last path with a carriage return
/// (seen through the X11 clipboard), which no file name has.
fn clean(path: PathBuf) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\r', '\n', '\0']);
    if trimmed.is_empty() {
        None
    } else if trimmed.len() == text.len() {
        Some(path)
    } else {
        Some(PathBuf::from(trimmed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_are_dropped_from_pasted_paths() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(clean(p("/home/a/x.deb\r")), Some(p("/home/a/x.deb")));
        assert_eq!(clean(p("/home/a/x.deb")), Some(p("/home/a/x.deb")));
        assert_eq!(clean(p("\r")), None);
    }
}
