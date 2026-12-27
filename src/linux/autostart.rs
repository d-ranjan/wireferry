//! Start at sign-in: a `.desktop` file in the user's autostart folder (the
//! freedesktop way every desktop follows). The file is the source of truth,
//! as the Run key is on Windows. Each profile has its own.

use std::io;
use std::path::{Path, PathBuf};

use crate::config::profile;

fn entry() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    let name = match profile() {
        Some(p) => format!("wireferry-{p}.desktop"),
        None => "wireferry.desktop".into(),
    };
    Some(config.join("autostart").join(name))
}

/// A desktop can switch an entry off with `Hidden=true` instead of deleting it.
pub fn is_enabled() -> bool {
    entry()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|text| !text.lines().any(|l| l.trim() == "Hidden=true"))
}

/// Points an entry that is switched on at this program, when the one it starts
/// is gone or an AppImage: a new version is a new file, wherever the person
/// put it. True when the entry changed.
pub fn refresh() -> io::Result<bool> {
    let Some(path) = entry().filter(|_| is_enabled()) else {
        return Ok(false);
    };
    let Some(old) = started_by(&std::fs::read_to_string(path)?) else {
        return Ok(false);
    };
    if old == program()? || (old.exists() && !is_appimage(&old)) {
        return Ok(false);
    }
    set(true).map(|()| true)
}

/// Not an AppImage.
pub fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| running_appimage(&exe).is_none())
}

/// The file that starts WireFerry again.
fn program() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(running_appimage(&exe).unwrap_or(exe))
}

fn running_appimage(exe: &Path) -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let dir = var("APPDIR").and_then(|d| d.canonicalize().ok());
    appimage_of(exe, var("APPIMAGE"), dir)
}

/// The AppImage `exe` runs from, if any: the program in it is in a folder that
/// is there only while it runs. The variables alone don't tell, as whatever an
/// AppImage starts (a file manager, say) inherits them.
fn appimage_of(exe: &Path, appimage: Option<PathBuf>, dir: Option<PathBuf>) -> Option<PathBuf> {
    exe.starts_with(dir?).then_some(appimage?)
}

fn is_appimage(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("appimage"))
}

/// The entry starts this program minimized, with the current profile.
pub fn set(enable: bool) -> io::Result<()> {
    let path = entry().ok_or_else(|| io::Error::other("no home folder"))?;
    if !enable {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    let mut exec = format!("{} --minimized", quote(&program()?.to_string_lossy()));
    if let Some(p) = profile() {
        exec += &format!(" --profile {}", quote(&p));
    }
    let name = match profile() {
        Some(p) => format!("WireFerry ({p})"),
        None => "WireFerry".into(),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        &path,
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon=wireferry\n\
             X-GNOME-Autostart-enabled=true\nNoDisplay=true\n"
        ),
    )
}

/// An `Exec` argument: in double quotes, with `"`, `` ` ``, `$` and `\`
/// escaped, and `%` doubled (desktop entry specification).
fn quote(arg: &str) -> String {
    let mut out = String::from("\"");
    for c in arg.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The program an entry written by `set` starts: undoes `quote`.
fn started_by(entry: &str) -> Option<PathBuf> {
    let exec = entry.lines().find_map(|l| l.strip_prefix("Exec=\""))?;
    let mut out = String::new();
    let mut chars = exec.chars();
    loop {
        match chars.next()? {
            '"' => return Some(out.into()),
            '\\' => {
                chars.next()?;
                out.push(chars.next()?);
            }
            '%' => {
                chars.next()?;
                out.push('%');
            }
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_arguments_are_quoted() {
        assert_eq!(quote("/usr/bin/wireferry"), "\"/usr/bin/wireferry\"");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote("50%"), "\"50%%\"");
        assert_eq!(quote("$x"), "\"\\\\$x\"");
    }

    #[test]
    fn the_program_of_an_entry_is_read_back() {
        for path in ["/usr/bin/wireferry", "/home/a b/50% \"$x\" `y`\\z.AppImage"] {
            let entry = format!("[Desktop Entry]\nExec={} --minimized\n", quote(path));
            assert_eq!(started_by(&entry), Some(path.into()));
        }
        assert_eq!(started_by("[Desktop Entry]\nExec=wireferry\n"), None);
        assert_eq!(started_by("Exec=\"/cut off"), None);
    }

    #[test]
    fn an_appimage_is_started_instead_of_the_program_in_it() {
        let image = || Some(PathBuf::from("/home/me/WireFerry.AppImage"));
        let dir = || Some(PathBuf::from("/tmp/.mount_WireFe1"));
        let inside = Path::new("/tmp/.mount_WireFe1/usr/bin/wireferry");
        assert_eq!(appimage_of(inside, image(), dir()), image());
        // Installed, and started by another program's AppImage.
        let installed = Path::new("/usr/bin/wireferry");
        assert_eq!(appimage_of(installed, image(), dir()), None);
        assert_eq!(appimage_of(inside, None, None), None);
        assert!(is_appimage(&image().unwrap()));
        assert!(!is_appimage(installed));
    }
}
