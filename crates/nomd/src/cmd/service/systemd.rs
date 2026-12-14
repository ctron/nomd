//! A systemd user unit (`~/.config/systemd/user/nomd.service`).

use super::{Spec, run_cmd, run_status};
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const UNIT: &str = "nomd.service";

pub fn file() -> anyhow::Result<PathBuf> {
    // systemd looks into $XDG_CONFIG_HOME/systemd/user
    let base = directories::BaseDirs::new().context("cannot determine the home directory")?;
    Ok(base.config_dir().join("systemd/user").join(UNIT))
}

pub fn render(spec: &Spec) -> String {
    format!(
        "# Written by `nomd service install`; `nomd doctor --repair` rewrites it.\n\
         [Unit]\n\
         Description=nomd work desk server\n\
         Documentation=https://github.com/ctron/nomd/blob/main/INSTALL.md\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={} serve --config {}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        quote(&spec.exe),
        quote(&spec.config),
    )
}

/// Quote a path for `ExecStart=`: double quotes, with `\` and `"` escaped,
/// and `%` (specifiers) and `$` (variables) doubled.
fn quote(path: &Path) -> String {
    let mut s = String::from("\"");
    for c in path.display().to_string().chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '%' => s.push_str("%%"),
            '$' => s.push_str("$$"),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

/// The binary and config of a unit written by [`render`].
pub fn parse(text: &str) -> Option<Spec> {
    let line = text.lines().find_map(|l| l.strip_prefix("ExecStart="))?;
    let words = split(line)?;
    match words.as_slice() {
        [exe, serve, flag, config] if serve == "serve" && flag == "--config" => Some(Spec {
            exe: exe.into(),
            config: config.into(),
        }),
        _ => None,
    }
}

fn split(line: &str) -> Option<Vec<String>> {
    let mut words = vec![];
    let mut chars = line.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else {
            return Some(words);
        };
        let mut word = String::new();
        let quoted = first == '"';
        if quoted {
            chars.next();
        }
        loop {
            match chars.next() {
                None if quoted => return None,
                None => break,
                Some('"') if quoted => break,
                Some(c) if c.is_whitespace() && !quoted => break,
                Some('\\') => word.push(chars.next()?),
                Some(c @ ('%' | '$')) => {
                    chars.next_if_eq(&c);
                    word.push(c);
                }
                Some(c) => word.push(c),
            }
        }
        words.push(word);
    }
}

fn systemctl() -> Command {
    let mut cmd = Command::new("systemctl");
    cmd.arg("--user");
    cmd
}

/// Is a systemd user instance there to talk to?
pub fn available() -> anyhow::Result<()> {
    match systemctl().arg("show-environment").output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(_) => anyhow::bail!(
            "the systemd user instance is not reachable (`systemctl --user` failed); \
             run `nomd serve` under a service manager of your own"
        ),
        Err(_) => anyhow::bail!(
            "systemd not found; run `nomd serve` under a service manager of your own"
        ),
    }
}

/// Load the (new) unit, enable it, and start it if asked to.
pub fn activate(start: bool) -> anyhow::Result<()> {
    run_cmd(systemctl().arg("daemon-reload"))?;
    let mut enable = systemctl();
    enable.arg("enable");
    if start {
        enable.arg("--now");
    }
    run_cmd(enable.arg(UNIT))
}

/// Stop and disable the unit (before its file is removed).
pub fn deactivate() -> anyhow::Result<()> {
    run_cmd(systemctl().args(["disable", "--now", UNIT]))
}

pub fn reload() -> anyhow::Result<()> {
    run_cmd(systemctl().arg("daemon-reload"))
}

pub fn start() -> anyhow::Result<()> {
    run_cmd(systemctl().args(["start", UNIT]))
}

pub fn stop() -> anyhow::Result<()> {
    run_cmd(systemctl().args(["stop", UNIT]))
}

pub fn restart() -> anyhow::Result<()> {
    run_cmd(systemctl().args(["restart", UNIT]))
}

pub fn enabled() -> bool {
    run_status(systemctl().args(["is-enabled", "--quiet", UNIT]))
}

pub fn running() -> bool {
    run_status(systemctl().args(["is-active", "--quiet", UNIT]))
}

pub fn status() -> anyhow::Result<()> {
    // non-zero when the unit is not running: that's the answer, not an error
    systemctl().args(["status", "--no-pager", UNIT]).status()?;
    Ok(())
}

pub fn logs(lines: usize, follow: bool) -> Command {
    let mut cmd = Command::new("journalctl");
    cmd.args(["--user", "-u", UNIT, "--no-pager", "-n", &lines.to_string()]);
    if follow {
        cmd.arg("-f");
    }
    cmd
}

pub fn linger_hint() -> Option<String> {
    let user = std::env::var("USER").ok()?;
    let lingering = Path::new("/var/lib/systemd/linger").join(&user).exists();
    (!lingering).then(|| {
        "The server runs while you are logged in. To keep it running without a login: \
         loginctl enable-linger \"$USER\""
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_parse() {
        let spec = Spec {
            exe: "/home/a b/.local/bin/nomd".into(),
            config: "/home/a b/.config/nomd/50%$\"x\\.toml".into(),
        };
        let unit = render(&spec);
        assert!(unit.contains(
            r#"ExecStart="/home/a b/.local/bin/nomd" serve --config "/home/a b/.config/nomd/50%%$$\"x\\.toml""#
        ));
        assert!(unit.contains("WantedBy=default.target"));
        assert_eq!(parse(&unit), Some(spec));
    }

    #[test]
    fn parse_foreign() {
        assert_eq!(parse("[Service]\nExecStart=/usr/bin/nomd serve\n"), None);
        assert_eq!(
            parse("ExecStart=/usr/bin/nomd serve --config /x.toml\n"),
            Some(Spec {
                exe: "/usr/bin/nomd".into(),
                config: "/x.toml".into()
            })
        );
    }
}
