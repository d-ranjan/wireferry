//! Start at sign-in: a `.desktop` file in the user's autostart folder (the
//! freedesktop way every desktop follows). The file is the source of truth,
//! as the Run key is on Windows. Each profile has its own.

use std::io;
use std::path::PathBuf;

use crate::config::profile;

fn entry() -> Option<PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    let name = match profile() {
        Some(p) => format!("antarshare-{p}.desktop"),
        None => "antarshare.desktop".into(),
    };
    Some(config.join("autostart").join(name))
}

/// Nothing to take over: LANShare never ran on Linux.
pub fn take_over_old_entry() {}

/// A desktop can switch an entry off with `Hidden=true` instead of deleting it.
pub fn is_enabled() -> bool {
    entry()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|text| !text.lines().any(|l| l.trim() == "Hidden=true"))
}

/// The entry starts this executable minimized, with the current profile.
pub fn set(enable: bool) -> io::Result<()> {
    let path = entry().ok_or_else(|| io::Error::other("no home folder"))?;
    if !enable {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    let mut exec = format!(
        "{} --minimized",
        quote(&std::env::current_exe()?.to_string_lossy())
    );
    if let Some(p) = profile() {
        exec += &format!(" --profile {}", quote(&p));
    }
    let name = match profile() {
        Some(p) => format!("AntarShare ({p})"),
        None => "AntarShare".into(),
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        &path,
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon=antarshare\n\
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_arguments_are_quoted() {
        assert_eq!(quote("/usr/bin/antarshare"), "\"/usr/bin/antarshare\"");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote("50%"), "\"50%%\"");
        assert_eq!(quote("$x"), "\"\\\\$x\"");
    }
}
