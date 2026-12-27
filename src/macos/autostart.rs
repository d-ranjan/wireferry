//! Start at sign-in: a LaunchAgent in the user's `Library/LaunchAgents`,
//! which macOS starts when they sign in. The file is the source of truth, as
//! the Run key is on Windows. Each profile has its own. macOS lists it in
//! System Settings → General → Login Items, where it can be switched off too.

use std::io;
use std::path::{Path, PathBuf};

use crate::config::profile;

fn label() -> String {
    match profile() {
        Some(p) => format!("in.drhost.wireferry.{p}"),
        None => "in.drhost.wireferry".into(),
    }
}

fn entry() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(
        home.join("Library/LaunchAgents")
            .join(format!("{}.plist", label())),
    )
}

/// A Mac has no portable version; `set` refuses to work from the disk image.
pub fn is_installed() -> bool {
    true
}

pub fn is_enabled() -> bool {
    entry().is_some_and(|p| p.is_file())
}

/// The entry starts this program minimized, with the current profile. Not
/// while it runs from the disk image or from where macOS put it to check it
/// (App Translocation): that place is gone by the next sign-in.
pub fn set(enable: bool) -> io::Result<()> {
    let path = entry().ok_or_else(|| io::Error::other("no home folder"))?;
    if !enable {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        };
    }
    let exe = std::env::current_exe()?;
    if is_temporary(&exe) {
        return Err(io::Error::other(
            "runs from the disk image or a temporary place",
        ));
    }
    let mut args = vec![exe.to_string_lossy().into_owned(), "--minimized".into()];
    if let Some(p) = profile() {
        args.extend(["--profile".into(), p]);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, plist(&label(), &args))
}

fn is_temporary(exe: &Path) -> bool {
    exe.starts_with("/Volumes") || exe.to_string_lossy().contains("/AppTranslocation/")
}

fn plist(label: &str, args: &[String]) -> String {
    let args: String = args
        .iter()
        .map(|a| format!("        <string>{}</string>\n", escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20   <key>Label</key>\n\
         \x20   <string>{}</string>\n\
         \x20   <key>ProgramArguments</key>\n\
         \x20   <array>\n{args}\
         \x20   </array>\n\
         \x20   <key>RunAtLoad</key>\n\
         \x20   <true/>\n\
         \x20   <key>ProcessType</key>\n\
         \x20   <string>Interactive</string>\n\
         </dict>\n\
         </plist>\n",
        escape(label)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_runs_the_program_minimized() {
        let text = plist(
            "in.drhost.wireferry",
            &["/Applications/A&B.app/x".into(), "--minimized".into()],
        );
        assert!(text.contains("<string>/Applications/A&amp;B.app/x</string>"));
        assert!(text.contains("<string>--minimized</string>"));
        assert!(text.contains("<key>RunAtLoad</key>\n    <true/>"));
    }

    #[test]
    fn the_disk_image_is_no_place_to_start_from() {
        assert!(is_temporary(Path::new(
            "/Volumes/WireFerry/WireFerry.app/Contents/MacOS/wireferry"
        )));
        assert!(is_temporary(Path::new(
            "/private/var/folders/x/AppTranslocation/1/d/WireFerry.app/Contents/MacOS/wireferry"
        )));
        assert!(!is_temporary(Path::new(
            "/Applications/WireFerry.app/Contents/MacOS/wireferry"
        )));
    }
}
