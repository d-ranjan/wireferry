//! See `docs/network.md#windows-firewall`.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const APP_RULE: &str = "AntarShare";
const UDP_RULE: &str = "AntarShare discovery (UDP)";
const TCP_RULE: &str = "AntarShare transfers (TCP)";
/// The rules' names while the app was called LANShare (0.1.7 and older):
/// removed whenever ours are replaced or removed.
const OLD_RULES: [&str; 3] = [
    "LANShare",
    "LANShare discovery (UDP)",
    "LANShare transfers (TCP)",
];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether the rules for this program and these ports are in place.
/// Errors (netsh missing, odd output) count as "not allowed".
pub fn is_allowed(discovery_port: u16, transfer_port: u16) -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    rule_mentions(UDP_RULE, |text| has_number(text, discovery_port))
        && rule_mentions(TCP_RULE, |text| has_number(text, transfer_port))
        && rule_mentions(APP_RULE, |text| program_allowed(text, &exe))
}

/// Replace the rules, showing the UAC prompt. Blocks until netsh finishes.
pub fn allow(discovery_port: u16, transfer_port: u16) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let script = script(&exe, discovery_port, transfer_port);
    let code = run_elevated(&cmd_exe(), &format!("/c \"{script}\""))
        .inspect_err(|e| log::warn!("firewall: not changed: {e}"))?;
    if code == 0 {
        log::info!("firewall: rules set for ports {discovery_port}/UDP and {transfer_port}/TCP");
        Ok(())
    } else {
        log::warn!("firewall: netsh exited with code {code}");
        Err(format!("netsh exited with code {code}"))
    }
}

/// [`allow`] for a process that already runs as administrator (the
/// installer), without a UAC prompt.
pub fn allow_as_admin(discovery_port: u16, transfer_port: u16) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    run_here(&script(&exe, discovery_port, transfer_port))
}

/// Remove AntarShare's rules for this program and its ports (the uninstaller).
/// Needs administrator rights.
pub fn remove_as_admin() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let fw = "netsh advfirewall firewall";
    let script = [
        format!(
            "{fw} delete rule name=all program=\"{}\" >nul",
            exe.display()
        ),
        format!("{fw} delete rule name=\"{UDP_RULE}\" >nul"),
        format!("{fw} delete rule name=\"{TCP_RULE}\" >nul"),
        old_rules_deleted(fw),
        // Rules already gone are fine.
        "exit /b 0".to_string(),
    ]
    .join(" & ");
    run_here(&script)
}

fn old_rules_deleted(fw: &str) -> String {
    OLD_RULES
        .iter()
        .map(|name| format!("{fw} delete rule name=\"{name}\" >nul"))
        .collect::<Vec<_>>()
        .join(" & ")
}

/// Hidden, without elevating.
fn run_here(script: &str) -> Result<(), String> {
    let status = Command::new(cmd_exe())
        .raw_arg(format!("/c \"{script}\""))
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        code => Err(format!("netsh exited with code {code:?}")),
    }
}

/// The cmd.exe line that replaces the rules. Removing may fail harmlessly
/// (nothing to remove); the exit code is that of the last rule added.
fn script(exe: &Path, discovery_port: u16, transfer_port: u16) -> String {
    let exe = exe.display();
    let fw = "netsh advfirewall firewall";
    let scope = "dir=in action=allow enable=yes profile=any remoteip=localsubnet";
    [
        format!("{fw} delete rule name=all program=\"{exe}\" >nul"),
        format!("{fw} delete rule name=\"{UDP_RULE}\" >nul"),
        format!("{fw} delete rule name=\"{TCP_RULE}\" >nul"),
        old_rules_deleted(fw),
        format!(
            "{fw} add rule name=\"{APP_RULE}\" program=\"{exe}\" {scope} \
             && {fw} add rule name=\"{UDP_RULE}\" protocol=UDP localport={discovery_port} {scope} \
             && {fw} add rule name=\"{TCP_RULE}\" protocol=TCP localport={transfer_port} {scope}"
        ),
    ]
    .join(" & ")
}

fn cmd_exe() -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&root).join("System32").join("cmd.exe")
}

/// Run `show rule` for one rule name and test its (verbose) output.
fn rule_mentions(name: &str, test: impl Fn(&str) -> bool) -> bool {
    let output = Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule"])
        .raw_arg(format!("name=\"{name}\""))
        .args(["dir=in", "verbose"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        // netsh exits with 1 when no rule has that name.
        Ok(out) if out.status.success() => test(&String::from_utf8_lossy(&out.stdout)),
        _ => false,
    }
}

/// `n` appears in `text` as a whole number (labels are localized, numbers aren't).
fn has_number(text: &str, n: u16) -> bool {
    let n = n.to_string();
    text.split(|c: char| !c.is_ascii_digit())
        .any(|word| word == n)
}

/// What follows the label in a `Label:  value` line.
fn value(line: &str) -> &str {
    line.split_once(':').map_or("", |(_, v)| v.trim())
}

/// One rule of `show rule` output: its name, its action and all its lines.
struct Rule<'a> {
    name: &'a str,
    action: &'a str,
    text: &'a str,
}

/// Splits `show rule` output into rules. The name is the first line's value
/// and the action the last line's; labels and values are localized, the
/// order isn't.
fn rules(text: &str) -> Vec<Rule<'_>> {
    text.split("\r\n\r\n")
        .flat_map(|t| t.split("\n\n"))
        .filter_map(|block| {
            let block = block.trim();
            let mut lines = block.lines().map(str::trim).filter(|l| !l.is_empty());
            let name = value(lines.next()?);
            let action = value(lines.next_back()?);
            Some(Rule {
                name,
                action,
                text: block,
            })
        })
        .collect()
}

/// AntarShare's own rule allows `exe`, and no other rule for it does otherwise.
/// Rule names match regardless of case, so asking for "AntarShare" also lists
/// the rules Windows adds as "antarshare" when its own prompt is dismissed:
/// Block rules, which win over ours. Ours only ever allows, so any action
/// other than its action (in whatever language) is a Block.
fn program_allowed(text: &str, exe: &Path) -> bool {
    let for_exe: Vec<Rule> = rules(text)
        .into_iter()
        .filter(|r| mentions_path(r.text, exe))
        .collect();
    let Some(ours) = for_exe.iter().find(|r| r.name == APP_RULE) else {
        return false;
    };
    for_exe.iter().all(|r| r.action == ours.action)
}

fn mentions_path(text: &str, path: &Path) -> bool {
    let path = path.display().to_string().to_lowercase();
    text.to_lowercase().contains(&path)
}

/// ShellExecuteEx with the "runas" verb, hidden; returns the exit code.
fn run_elevated(file: &Path, params: &str) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    const ERROR_CANCELLED: u32 = 1223;
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide(&file.display().to_string());
    let params = wide(params);
    // SAFETY: an all-zero SHELLEXECUTEINFOW is valid (null pointers/handles);
    // the strings outlive the call and the process handle is closed below.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_HIDE;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(match GetLastError() {
                ERROR_CANCELLED => "cancelled".to_string(),
                code => format!("couldn't start netsh (error {code})"),
            });
        }
        if info.hProcess == 0 {
            return Err("couldn't start netsh".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_match_whole_words_only() {
        let text = "Rule Name: x\nLocalPort:                            41816\nRemotePort: Any";
        assert!(has_number(text, 41816));
        assert!(!has_number(text, 4181));
        assert!(!has_number(text, 41818));
        assert!(has_number("LocalPort: 41818,41819", 41819));
    }

    const SHOWN: &str = "\r\nRule Name:                            antarshare\r\n\
        ------------------------------------------\r\n\
        Enabled:                              Yes\r\n\
        Program:                              G:\\apps\\antarshare.exe\r\n\
        Action:                               Block\r\n\
        \r\n\
        Rule Name:                            AntarShare\r\n\
        ------------------------------------------\r\n\
        Enabled:                              Yes\r\n\
        Program:                              G:\\Apps\\AntarShare.exe\r\n\
        Action:                               Allow\r\n\
        \r\n\
        Rule Name:                            AntarShare\r\n\
        ------------------------------------------\r\n\
        Program:                              C:\\Program Files\\AntarShare\\antarshare.exe\r\n\
        Action:                               Allow\r\n\
        \r\nOk.\r\n\r\n";

    #[test]
    fn a_block_rule_for_the_program_wins_over_ours() {
        let apps = Path::new("G:\\Apps\\antarshare.exe");
        assert!(!program_allowed(SHOWN, apps));
        let without_block = SHOWN.replacen("Block", "Allow", 1);
        assert!(program_allowed(&without_block, apps));
        // Only Windows' rule, named in lower case: not ours.
        let only_windows = SHOWN.replace(
            "Rule Name:                            AntarShare",
            "Rule Name: other",
        );
        assert!(!program_allowed(
            &only_windows.replacen("Block", "Allow", 1),
            apps
        ));
        // Rules for other copies don't matter.
        let installed = Path::new("C:\\Program Files\\AntarShare\\antarshare.exe");
        assert!(program_allowed(SHOWN, installed));
        assert!(!program_allowed(SHOWN, Path::new("D:\\antarshare.exe")));
    }

    #[test]
    fn paths_match_case_insensitively() {
        let text = "Program:  e:\\rust\\myprojects\\lanshare\\target\\release\\antarshare.exe";
        assert!(mentions_path(
            text,
            Path::new("E:\\Rust\\MyProjects\\lanshare\\target\\release\\antarshare.exe")
        ));
        assert!(!mentions_path(text, Path::new("E:\\other\\antarshare.exe")));
    }

    #[test]
    fn script_removes_program_rules_before_adding() {
        let s = script(
            Path::new("C:\\Apps\\AntarShare\\antarshare.exe"),
            41816,
            41818,
        );
        let delete = s
            .find("delete rule name=all program=\"C:\\Apps\\AntarShare\\antarshare.exe\"")
            .unwrap();
        let add = s.find("add rule name=\"AntarShare\" program=").unwrap();
        assert!(delete < add);
        assert!(s.contains("protocol=UDP localport=41816"));
        assert!(s.contains("protocol=TCP localport=41818"));
        assert_eq!(s.matches("remoteip=localsubnet").count(), 3);
    }
}
