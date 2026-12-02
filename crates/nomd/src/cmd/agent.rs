//! `nomd agent init <agent>`: set up a coding agent to report to nomd.

use anyhow::{Context, bail};
use clap::{Subcommand, ValueEnum};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The Claude Code hooks, with `nomd hook claude` as command.
const CLAUDE_HOOKS: &str = include_str!("../../../../adapters/claude-code/hooks.json");
const CLAUDE_HOOK_COMMAND: &str = "nomd hook claude";

#[derive(Subcommand)]
pub enum AgentCmd {
    /// Set up an agent: hooks that report its sessions, and the nomd MCP server
    Init {
        agent: Agent,
        /// Where to install: for you in all projects, shared in this project,
        /// or only for you in this project
        #[arg(long, value_enum, default_value_t = Scope::User)]
        scope: Scope,
        /// Do not register the `nomd mcp` server
        #[arg(long)]
        no_mcp: bool,
        /// The nomd executable to call (default: `nomd` from the PATH)
        #[arg(long)]
        nomd: Option<String>,
        /// Only show what would change
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Agent {
    /// Claude Code
    Claude,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    /// ~/.claude/settings.json
    User,
    /// .claude/settings.json (checked in)
    Project,
    /// .claude/settings.local.json (not checked in)
    Local,
}

impl Scope {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Project => "project",
            Self::Local => "local",
        }
    }
}

impl AgentCmd {
    pub fn run(self, config: Option<PathBuf>) -> anyhow::Result<()> {
        match self {
            Self::Init {
                agent: Agent::Claude,
                scope,
                no_mcp,
                nomd,
                dry_run,
            } => init_claude(config, scope, !no_mcp, nomd, dry_run),
        }
    }
}

/// The words calling nomd, including a non-default client config.
fn nomd_command(nomd: Option<String>, config: Option<&Path>) -> anyhow::Result<Vec<String>> {
    let mut words = vec![nomd.unwrap_or_else(|| "nomd".into())];
    if let Some(c) = config {
        words.push("--config".into());
        words.push(std::path::absolute(c)?.display().to_string());
    }
    Ok(words)
}

fn shell_line(words: &[String]) -> String {
    words.iter().map(|w| shell_word(w)).collect::<Vec<_>>().join(" ")
}

fn shell_word(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

fn claude_settings_path(scope: Scope) -> anyhow::Result<PathBuf> {
    Ok(match scope {
        Scope::User => {
            let dir = match std::env::var_os("CLAUDE_CONFIG_DIR") {
                Some(d) => PathBuf::from(d),
                None => directories::BaseDirs::new()
                    .context("cannot determine the home directory")?
                    .home_dir()
                    .join(".claude"),
            };
            dir.join("settings.json")
        }
        Scope::Project => PathBuf::from(".claude/settings.json"),
        Scope::Local => PathBuf::from(".claude/settings.local.json"),
    })
}

/// Is this a nomd hook entry (whatever path or config it was installed with)?
fn is_nomd_hook(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("nomd") && c.contains("hook claude"))
}

/// Merge the nomd hooks into Claude Code settings. Other settings and hooks
/// are kept; events that already call nomd are left alone. Returns the
/// events that were added.
pub fn merge_claude_hooks(settings: &mut Value, command: &str) -> anyhow::Result<Vec<String>> {
    let template: Value = serde_json::from_str(&CLAUDE_HOOKS.replace(CLAUDE_HOOK_COMMAND, command))?;
    let Some(root) = settings.as_object_mut() else {
        bail!("the settings file does not contain a JSON object");
    };
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .context("\"hooks\" in the settings is not an object")?;

    let mut added = vec![];
    for (event, groups) in template["hooks"].as_object().expect("valid template") {
        let existing = hooks
            .entry(event.clone())
            .or_insert_with(|| Value::Array(vec![]))
            .as_array_mut()
            .with_context(|| format!("hooks.{event} in the settings is not a list"))?;
        let present = existing.iter().any(|g| {
            g.get("hooks")
                .and_then(Value::as_array)
                .is_some_and(|hs| hs.iter().any(is_nomd_hook))
        });
        if !present {
            existing.extend(groups.as_array().expect("valid template").iter().cloned());
            added.push(event.clone());
        }
    }
    Ok(added)
}

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    let tmp = path.with_extension("json.nomd-tmp");
    std::fs::write(&tmp, text)?;
    if let Ok(meta) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, meta.permissions())?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn init_claude(
    config: Option<PathBuf>,
    scope: Scope,
    mcp: bool,
    nomd: Option<String>,
    dry_run: bool,
) -> anyhow::Result<()> {
    let client_config = crate::client::config_path(config.clone());
    if !client_config.exists() {
        eprintln!(
            "note: this machine is not logged in yet ({} missing); run `nomd login --server <url>`",
            client_config.display()
        );
    }
    let nomd_words = nomd_command(nomd, config.as_deref())?;
    let nomd = shell_line(&nomd_words);

    // hooks
    let path = claude_settings_path(scope)?;
    let mut settings = match std::fs::read_to_string(&path) {
        Ok(text) if text.trim().is_empty() => Value::Object(Map::new()),
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON; not changing it", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let added = merge_claude_hooks(&mut settings, &format!("{nomd} hook claude"))?;
    if added.is_empty() {
        println!("Hooks: already set up in {}", path.display());
    } else if dry_run {
        println!("Hooks: would add {} to {}", added.join(", "), path.display());
    } else {
        write_json(&path, &settings)?;
        println!("Hooks: added {} to {}", added.join(", "), path.display());
    }

    // MCP server
    if mcp {
        let args = ["mcp", "add", "--scope", scope.as_str(), "nomd", "--"];
        let manual = format!("claude {} {nomd} mcp", args.join(" "));
        let registered = Command::new("claude")
            .args(["mcp", "get", "nomd"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match registered {
            Err(_) => println!("MCP: `claude` not found on the PATH; register the server with:\n  {manual}"),
            Ok(s) if s.success() => println!("MCP: server \"nomd\" is already registered"),
            Ok(_) if dry_run => println!("MCP: would run `{manual}`"),
            Ok(_) => {
                let mut cmd = Command::new("claude");
                cmd.args(args);
                cmd.args(&nomd_words).arg("mcp");
                let status = cmd.stdin(Stdio::null()).status()?;
                if status.success() {
                    println!("MCP: registered server \"nomd\" ({} scope)", scope.as_str());
                } else {
                    println!("MCP: registering failed; try:\n  {manual}");
                }
            }
        }
    }

    if !dry_run && !added.is_empty() {
        println!("Restart running Claude Code sessions to pick up the hooks.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merge_into_empty() {
        let mut s = json!({});
        let added = merge_claude_hooks(&mut s, "nomd hook claude").unwrap();
        assert_eq!(added.len(), 6);
        assert_eq!(
            s["hooks"]["PostToolUse"][0]["matcher"],
            json!("TodoWrite")
        );
        assert_eq!(
            s["hooks"]["Stop"][0]["hooks"][0]["command"],
            json!("nomd hook claude")
        );
    }

    #[test]
    fn keeps_other_settings_and_is_idempotent() {
        let mut s = json!({
            "model": "opus",
            "hooks": {
                "Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}]
            }
        });
        let added = merge_claude_hooks(&mut s, "/opt/nomd --config /x.toml hook claude").unwrap();
        assert_eq!(added.len(), 6);
        assert_eq!(s["model"], json!("opus"));
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], json!("notify-send done"));

        let before = s.clone();
        // a second run, even with another nomd path, changes nothing
        assert!(merge_claude_hooks(&mut s, "nomd hook claude").unwrap().is_empty());
        assert_eq!(s, before);
        // key order is preserved
        let keys: Vec<&String> = s.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "hooks"]);
    }

    #[test]
    fn rejects_unexpected_shapes() {
        assert!(merge_claude_hooks(&mut json!([]), "nomd hook claude").is_err());
        assert!(merge_claude_hooks(&mut json!({"hooks": []}), "nomd hook claude").is_err());
    }

    #[test]
    fn command_with_config() {
        assert_eq!(shell_line(&nomd_command(None, None).unwrap()), "nomd");
        let words =
            nomd_command(Some("/usr/bin/nomd".into()), Some(Path::new("/etc/nomd client.toml"))).unwrap();
        assert_eq!(words, ["/usr/bin/nomd", "--config", "/etc/nomd client.toml"]);
        assert_eq!(shell_line(&words), "/usr/bin/nomd --config '/etc/nomd client.toml'");
    }
}
