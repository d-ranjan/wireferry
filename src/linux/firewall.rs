//! The firewall on Linux: firewalld (Fedora, RHEL and others) or ufw (Ubuntu,
//! Mint), when one of them is running. Most desktops run neither, or ufw
//! switched off, and nothing blocks AntarShare. Changing it asks for the
//! administrator password through polkit (`pkexec`), the way Windows shows
//! UAC, and only when the person presses Allow. See
//! `docs/linux.md#the-firewall`.

use std::process::{Command, Stdio};

enum Manager {
    None,
    Firewalld,
    Ufw,
}

/// Without asking for anything: `firewall-cmd` itself wants the
/// administrator password even to read (RHEL), so only systemd is asked
/// whether firewalld runs.
fn manager() -> Manager {
    let firewalld = Command::new("systemctl")
        .args(["is-active", "--quiet", "firewalld"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if firewalld {
        return Manager::Firewalld;
    }
    let ufw = std::fs::read_to_string("/etc/ufw/ufw.conf").is_ok_and(|conf| {
        conf.lines()
            .any(|l| l.trim().eq_ignore_ascii_case("ENABLED=yes"))
    });
    if ufw { Manager::Ufw } else { Manager::None }
}

/// Neither firewall's rules can be read without the administrator password,
/// so this is what the package's installer opened (`INSTALLED`, for the
/// default ports) or AntarShare remembers having opened (`firewall.txt` next
/// to the config). If the ports were opened some other way, the card offers
/// Allow anyway, which is harmless to repeat.
pub fn is_allowed(discovery_port: u16, transfer_port: u16) -> bool {
    match manager() {
        Manager::None => true,
        Manager::Firewalld | Manager::Ufw => {
            let ports = ports_line(discovery_port, transfer_port);
            let installed = std::fs::read_to_string(INSTALLED).ok();
            [installed, remembered()]
                .into_iter()
                .flatten()
                .any(|line| line.trim() == ports)
        }
    }
}

/// Written by the .deb's and .rpm's install script (`packaging/linux/debian/postinst`).
const INSTALLED: &str = "/var/lib/antarshare/firewall";

fn ports_line(discovery_port: u16, transfer_port: u16) -> String {
    format!("{discovery_port}/udp {transfer_port}/tcp")
}

fn remembered() -> Option<String> {
    let text = std::fs::read_to_string(crate::config::data_file("firewall", "txt")?).ok()?;
    Some(text.trim().to_string())
}

fn remember(discovery_port: u16, transfer_port: u16) {
    if let Some(path) = crate::config::data_file("firewall", "txt")
        && let Err(e) = std::fs::write(&path, ports_line(discovery_port, transfer_port))
    {
        log::warn!("firewall: couldn't remember the opened ports: {e}");
    }
}

/// Opens the ports, asking for the administrator password. Blocks until
/// done. `Err("cancelled")` when the person closed the password prompt.
pub fn allow(discovery_port: u16, transfer_port: u16) -> Result<(), String> {
    let script = match manager() {
        Manager::None => return Ok(()),
        Manager::Firewalld => format!(
            "firewall-cmd --add-port={discovery_port}/udp --add-port={transfer_port}/tcp && \
             firewall-cmd --permanent --add-port={discovery_port}/udp \
             --add-port={transfer_port}/tcp"
        ),
        Manager::Ufw => {
            format!("ufw allow {discovery_port}/udp && ufw allow {transfer_port}/tcp")
        }
    };
    let status = Command::new("pkexec")
        .args(["sh", "-c", &script])
        .stdout(Stdio::null())
        .status()
        .map_err(|e| {
            log::warn!("firewall: couldn't ask for the password: {e}");
            e.to_string()
        })?;
    match status.code() {
        Some(0) => {
            log::info!("firewall: opened ports {discovery_port}/UDP and {transfer_port}/TCP");
            remember(discovery_port, transfer_port);
            Ok(())
        }
        // The password prompt was closed, or the person may not do this.
        Some(126) | Some(127) => Err("cancelled".into()),
        code => {
            log::warn!("firewall: not changed ({code:?})");
            Err(format!("exited with {code:?}"))
        }
    }
}

/// Only the Windows installer opens the firewall itself.
pub fn allow_as_admin(_: u16, _: u16) -> Result<(), String> {
    Err("not used on Linux".into())
}

pub fn remove_as_admin() -> Result<(), String> {
    Err("not used on Linux".into())
}
