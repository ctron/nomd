//! What to run to open the server's port in the firewall. nomd only prints
//! it: changing the firewall needs administrator rights.

use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firewall {
    Firewalld,
    Ufw,
    /// Linux without a known front end
    OtherLinux,
    MacOs,
    Unknown,
}

impl Firewall {
    pub fn detect() -> Self {
        match std::env::consts::OS {
            "macos" => Self::MacOs,
            "linux" => {
                let firewalld = Command::new("firewall-cmd")
                    .arg("--state")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if firewalld {
                    Self::Firewalld
                } else if ["/usr/sbin/ufw", "/sbin/ufw", "/usr/bin/ufw"].iter().any(|p| Path::new(p).exists()) {
                    Self::Ufw
                } else {
                    Self::OtherLinux
                }
            }
            _ => Self::Unknown,
        }
    }
}

/// The instructions to allow connections to `port` (served by `exe`).
pub fn instructions(firewall: Firewall, port: u16, exe: &Path) -> String {
    match firewall {
        Firewall::Firewalld => format!(
            "To open port {port} in the firewall (firewalld), run:\n\n  \
             sudo firewall-cmd --permanent --add-port={port}/tcp && sudo firewall-cmd --reload\n"
        ),
        Firewall::Ufw => format!(
            "To open port {port} in the firewall (ufw), run:\n\n  sudo ufw allow {port}/tcp\n"
        ),
        Firewall::OtherLinux => format!(
            "If a firewall is active, allow incoming TCP connections to port {port}.\n"
        ),
        Firewall::MacOs => {
            let exe = crate::client::sh_quote(&exe.display().to_string());
            format!(
                "If the macOS firewall is on, it asks whether to accept incoming connections the first \
                 time a device connects. To allow nomd up front, run:\n\n  \
                 sudo /usr/libexec/ApplicationFirewall/socketfilterfw --add {exe}\n  \
                 sudo /usr/libexec/ApplicationFirewall/socketfilterfw --unblockapp {exe}\n"
            )
        }
        Firewall::Unknown => format!("Allow incoming TCP connections to port {port} in your firewall.\n"),
    }
}

pub const PLAIN_HTTP_WARNING: &str = "Note: nomd speaks plain HTTP. On the network, passwords and tokens travel \
unencrypted: fine on a network you trust, otherwise put a TLS reverse proxy in front \
(see INSTALL.md, \"Exposing nomd on the network\").";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets() {
        let exe = Path::new("/Users/a b/.local/bin/nomd");
        assert!(instructions(Firewall::Firewalld, 9000, exe).contains("--add-port=9000/tcp"));
        assert!(instructions(Firewall::Ufw, 9000, exe).contains("sudo ufw allow 9000/tcp"));
        assert!(instructions(Firewall::MacOs, 9000, exe).contains("--unblockapp '/Users/a b/.local/bin/nomd'"));
        assert!(instructions(Firewall::OtherLinux, 9000, exe).contains("9000"));
    }
}
