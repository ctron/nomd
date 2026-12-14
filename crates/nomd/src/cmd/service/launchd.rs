//! A launchd agent (`~/Library/LaunchAgents/io.github.ctron.nomd.plist`).

use super::{Spec, run_cmd, run_status};
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const LABEL: &str = "io.github.ctron.nomd";

fn home() -> anyhow::Result<PathBuf> {
    Ok(directories::BaseDirs::new()
        .context("cannot determine the home directory")?
        .home_dir()
        .to_path_buf())
}

pub fn file() -> anyhow::Result<PathBuf> {
    Ok(home()?.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

pub fn log_file() -> anyhow::Result<PathBuf> {
    Ok(home()?.join("Library/Logs/nomd/server.log"))
}

pub fn render(spec: &Spec, log: &Path) -> String {
    let arg = |p: &Path| format!("        <string>{}</string>\n", escape(&p.display().to_string()));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `nomd service install`; `nomd doctor --repair` rewrites it. -->
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
{}        <string>serve</string>
        <string>--config</string>
{}    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ThrottleInterval</key>
    <integer>5</integer>
    <key>StandardOutPath</key>
    <string>{log}</string>
    <key>StandardErrorPath</key>
    <string>{log}</string>
</dict>
</plist>
"#,
        arg(&spec.exe),
        arg(&spec.config),
        log = escape(&log.display().to_string()),
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The binary and config of a plist written by [`render`].
pub fn parse(text: &str) -> Option<Spec> {
    let (_, rest) = text.split_once("<key>ProgramArguments</key>")?;
    let (_, rest) = rest.split_once("<array>")?;
    let (array, _) = rest.split_once("</array>")?;
    let args: Vec<String> = array
        .split("<string>")
        .skip(1)
        .filter_map(|s| s.split_once("</string>").map(|(v, _)| unescape(v)))
        .collect();
    match args.as_slice() {
        [exe, serve, flag, config] if serve == "serve" && flag == "--config" => Some(Spec {
            exe: exe.into(),
            config: config.into(),
        }),
        _ => None,
    }
}

fn domain() -> anyhow::Result<String> {
    let out = Command::new("id").arg("-u").output().context("running `id -u`")?;
    Ok(format!("gui/{}", String::from_utf8_lossy(&out.stdout).trim()))
}

fn target() -> anyhow::Result<String> {
    Ok(format!("{}/{LABEL}", domain()?))
}

pub fn loaded() -> bool {
    target().is_ok_and(|t| run_status(Command::new("launchctl").args(["print", &t])))
}

/// Load the (new) plist; this starts it (`RunAtLoad`). Without `start`, it is
/// only loaded at the next login.
pub fn activate(start: bool) -> anyhow::Result<()> {
    if loaded() {
        deactivate()?;
    }
    if start {
        let log = log_file()?;
        if let Some(dir) = log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // right after a bootout, launchd may still be tearing the old one down
        let mut tries = 0;
        loop {
            match run_cmd(Command::new("launchctl").args(["bootstrap", &domain()?]).arg(file()?)) {
                Ok(()) => break,
                Err(_) if tries < 10 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

/// Unload the agent (stops it).
pub fn deactivate() -> anyhow::Result<()> {
    if loaded() {
        run_cmd(Command::new("launchctl").args(["bootout", &target()?]))?;
    }
    Ok(())
}

pub fn start() -> anyhow::Result<()> {
    if loaded() {
        run_cmd(Command::new("launchctl").args(["kickstart", &target()?]))
    } else {
        activate(true)
    }
}

/// Unload until `start` or the next login (a stopped agent would be started
/// again by `KeepAlive` otherwise).
pub fn stop() -> anyhow::Result<()> {
    deactivate()
}

pub fn restart() -> anyhow::Result<()> {
    if loaded() {
        run_cmd(Command::new("launchctl").args(["kickstart", "-k", &target()?]))
    } else {
        activate(true)
    }
}

pub fn running() -> bool {
    let Ok(t) = target() else { return false };
    Command::new("launchctl")
        .args(["print", &t])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("state = running"))
}

pub fn status() -> anyhow::Result<()> {
    let t = target()?;
    let out = Command::new("launchctl").args(["print", &t]).output()?;
    if !out.status.success() {
        println!("{LABEL}: not loaded (starts at the next login, or with `nomd service start`)");
        return Ok(());
    }
    // the interesting lines of a long listing
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let l = line.trim();
        if ["state =", "pid =", "last exit code =", "runs ="].iter().any(|k| l.starts_with(k)) {
            println!("{l}");
        }
    }
    Ok(())
}

pub fn logs(lines: usize, follow: bool) -> anyhow::Result<Command> {
    let mut cmd = Command::new("tail");
    cmd.args(["-n", &lines.to_string()]);
    if follow {
        cmd.arg("-F");
    }
    cmd.arg(log_file()?);
    Ok(cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_parse() {
        let spec = Spec {
            exe: "/Users/a b/.local/bin/nomd".into(),
            config: "/Users/a b/Library/Application Support/nomd/<&'\">.toml".into(),
        };
        let plist = render(&spec, Path::new("/Users/a b/Library/Logs/nomd/server.log"));
        assert!(plist.contains("<string>/Users/a b/Library/Application Support/nomd/&lt;&amp;&apos;&quot;&gt;.toml</string>"));
        assert!(plist.contains("<string>/Users/a b/Library/Logs/nomd/server.log</string>"));
        assert_eq!(parse(&plist), Some(spec));
        assert_eq!(parse("<plist/>"), None);
    }
}
