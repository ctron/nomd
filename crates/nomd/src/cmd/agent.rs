//! `nomd agent init <agent>`: set up a coding agent to report to nomd.

use anyhow::{Context, bail};
use clap::{Subcommand, ValueEnum};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The hooks templates, with `nomd hook <agent>` as command.
const CLAUDE_HOOKS: &str = include_str!("../hooks/claude-code.json");
const CODEX_HOOKS: &str = include_str!("../hooks/codex.json");
/// opencode has no hook commands: a plugin follows its events and calls the
/// command(s) in the `nomd.json` next to it, which has the layout of the hooks.
const OPENCODE_HOOKS: &str = include_str!("../hooks/opencode.json");
const OPENCODE_PLUGIN: &str = include_str!("../hooks/opencode.js");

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Agent {
    /// Claude Code
    Claude,
    /// OpenAI Codex CLI (0.124 or later)
    Codex,
    /// opencode (v2)
    Opencode,
}

impl Agent {
    #[cfg(feature = "server")]
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Opencode];

    #[cfg(feature = "server")]
    pub fn title(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Opencode => "opencode",
        }
    }

    /// The name used in `nomd hook <name>` and as CLI command.
    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
        }
    }

    fn hooks_template(self) -> &'static str {
        match self {
            Self::Claude => CLAUDE_HOOKS,
            Self::Codex => CODEX_HOOKS,
            Self::Opencode => OPENCODE_HOOKS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Scope {
    /// For you, in all projects (~/.claude/settings.json, ~/.codex/hooks.json,
    /// ~/.config/opencode/plugins/nomd)
    User,
    /// Shared in this project (.claude/settings.json, .codex/hooks.json,
    /// .opencode/plugins/nomd)
    Project,
    /// Only for you in this project (.claude/settings.local.json; Claude only)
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
                agent,
                scope,
                no_mcp,
                nomd,
                dry_run,
            } => init(agent, config, scope, !no_mcp, nomd, dry_run),
        }
    }
}

/// The words calling nomd, including a non-default client config.
pub fn nomd_command(nomd: Option<String>, config: Option<&Path>) -> anyhow::Result<Vec<String>> {
    let mut words = vec![nomd.unwrap_or_else(|| "nomd".into())];
    if let Some(c) = config {
        words.push("--config".into());
        words.push(std::path::absolute(c)?.display().to_string());
    }
    Ok(words)
}

pub fn shell_line(words: &[String]) -> String {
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

fn codex_hooks_path(scope: Scope) -> anyhow::Result<PathBuf> {
    Ok(match scope {
        Scope::User => {
            let dir = match std::env::var_os("CODEX_HOME") {
                Some(d) => PathBuf::from(d),
                None => directories::BaseDirs::new()
                    .context("cannot determine the home directory")?
                    .home_dir()
                    .join(".codex"),
            };
            dir.join("hooks.json")
        }
        Scope::Project => PathBuf::from(".codex/hooks.json"),
        Scope::Local => bail!("Codex has no local scope; use --scope user or --scope project"),
    })
}

/// opencode's config directory: `OPENCODE_CONFIG_DIR`, else `opencode` in
/// the XDG config directory (also on macOS and Windows).
fn opencode_config_dir() -> anyhow::Result<PathBuf> {
    if let Some(d) = std::env::var_os("OPENCODE_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    let config = match std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => directories::BaseDirs::new()
            .context("cannot determine the home directory")?
            .home_dir()
            .join(".config"),
    };
    Ok(config.join("opencode"))
}

/// The directory of nomd's opencode plugin.
fn opencode_plugin_dir(scope: Scope) -> anyhow::Result<PathBuf> {
    Ok(match scope {
        Scope::User => opencode_config_dir()?,
        Scope::Project => PathBuf::from(".opencode"),
        Scope::Local => bail!("opencode has no local scope; use --scope user or --scope project"),
    }
    .join("plugins")
    .join("nomd"))
}

/// The command of the `nomd` MCP server in opencode's config files of the
/// scope (`opencode.json`, `opencode.jsonc`, `config.json`; JSON with comments).
fn opencode_mcp_command(scope: Scope) -> Option<Vec<String>> {
    let dirs = match scope {
        Scope::User => vec![opencode_config_dir().ok()?],
        Scope::Project => vec![PathBuf::from("."), PathBuf::from(".opencode")],
        Scope::Local => return None,
    };
    dirs.iter()
        .flat_map(|d| ["opencode.json", "opencode.jsonc", "config.json"].map(|f| d.join(f)))
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|text| serde_json::from_str::<Value>(&strip_jsonc(&text)).ok())
        .find_map(|config| {
            // v2: mcp.servers.<name>; v1: mcp.<name>
            let server = config.pointer("/mcp/servers/nomd").or_else(|| config.pointer("/mcp/nomd"))?;
            server
                .get("command")?
                .as_array()?
                .iter()
                .map(|w| w.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
        })
}

/// JSON with comments and trailing commas as plain JSON.
fn strip_jsonc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(c) = chars.next() {
                    out.push(c);
                    match c {
                        '\\' => out.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push(c);
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
                out.push(' ');
            }
            ',' => {
                // drop a trailing comma
                let rest: String = chars.clone().collect();
                let next = strip_jsonc_lookahead(&rest);
                if !matches!(next, Some('}' | ']')) {
                    out.push(c);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// The next significant character, skipping whitespace and comments.
fn strip_jsonc_lookahead(rest: &str) -> Option<char> {
    let mut rest = rest.trim_start();
    loop {
        if let Some(r) = rest.strip_prefix("//") {
            rest = r.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else if let Some(r) = rest.strip_prefix("/*") {
            rest = r.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else {
            return rest.chars().next();
        }
    }
}

/// Is this a nomd hook entry for the agent (whatever path or config it was
/// installed with)?
fn is_nomd_hook(hook: &Value, agent: Agent) -> bool {
    let marker = format!("hook {}", agent.name());
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("nomd") && c.contains(&marker))
}

/// Merge the nomd hooks into an agent's hook settings (Claude Code and Codex
/// share the layout). Other settings and hooks are kept; an event + matcher
/// that already calls nomd is left alone unless superseded by a broader hook.
/// Returns what changed (`Event` or `Event(matcher)`).
pub fn merge_hooks(settings: &mut Value, agent: Agent, command: &str) -> anyhow::Result<Vec<String>> {
    let default = format!("nomd hook {}", agent.name());
    let template: Value = serde_json::from_str(&agent.hooks_template().replace(&default, command))?;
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
        for group in groups.as_array().expect("valid template") {
            let matcher = group.get("matcher");
            if matches!(event.as_str(), "PreToolUse" | "PostToolUse") && matcher.is_none() {
                let (question, plan) = match agent {
                    Agent::Claude => ("AskUserQuestion", "TodoWrite"),
                    Agent::Codex => ("request_user_input", "update_plan"),
                    Agent::Opencode => ("question", "todowrite"),
                };
                existing.retain_mut(|g| {
                    if let Some(old_matcher) = g.get("matcher").and_then(Value::as_str)
                        && (old_matcher == question || event == "PostToolUse" && old_matcher == plan)
                    {
                        let replaced = format!("{event}({old_matcher})");
                        if let Some(hs) = g.get_mut("hooks").and_then(Value::as_array_mut) {
                            let before = hs.len();
                            hs.retain(|h| !is_nomd_hook(h, agent));
                            if hs.len() != before {
                                added.push(replaced);
                                return !hs.is_empty();
                            }
                        }
                    }
                    true
                });
            }
            let present = existing.iter().any(|g| {
                g.get("matcher") == matcher
                    && g.get("hooks")
                        .and_then(Value::as_array)
                        .is_some_and(|hs| hs.iter().any(|h| is_nomd_hook(h, agent)))
            });
            if !present {
                existing.push(group.clone());
                added.push(match matcher.and_then(Value::as_str) {
                    Some(m) => format!("{event}({m})"),
                    None => event.clone(),
                });
            }
        }
    }
    Ok(added)
}

/// Do these hook settings call nomd, but not for every tool? Installations
/// of older versions only hooked the question and todo tools, so the desk
/// never sees the agent's other tool use (its progress).
fn misses_tool_hooks(settings: &Value, agent: Agent) -> bool {
    let Some(hooks) = settings.get("hooks").and_then(Value::as_object) else {
        return false;
    };
    let calls_nomd = |g: &Value| {
        g.get("hooks")
            .and_then(Value::as_array)
            .is_some_and(|hs| hs.iter().any(|h| is_nomd_hook(h, agent)))
    };
    let groups = |event: &str| hooks.get(event).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let installed = hooks.values().filter_map(Value::as_array).flatten().any(calls_nomd);
    installed
        && ["PreToolUse", "PostToolUse"].iter().any(|event| {
            !groups(event)
                .iter()
                .any(|g| calls_nomd(g) && g.get("matcher").and_then(Value::as_str).is_none_or(|m| m.is_empty() || m == "*"))
        })
}

/// The Claude Code settings files (of all scopes, as seen from `cwd`) whose
/// nomd hooks are outdated and need `nomd agent init claude` again.
pub fn outdated_claude_hooks(cwd: &Path) -> Vec<PathBuf> {
    [Scope::User, Scope::Project, Scope::Local]
        .into_iter()
        .filter_map(|scope| claude_settings_path(scope).ok())
        .map(|p| if p.is_relative() { cwd.join(p) } else { p })
        .filter(|p| {
            std::fs::read_to_string(p)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                .is_some_and(|s| misses_tool_hooks(&s, Agent::Claude))
        })
        .collect()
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

pub fn init(
    agent: Agent,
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
    let path = hooks_path(agent, scope)?;
    if agent == Agent::Opencode {
        let plugin = path.with_file_name("index.js");
        let current = std::fs::read_to_string(&plugin).ok();
        if current.as_deref() == Some(OPENCODE_PLUGIN) {
            println!("Plugin: already set up in {}", plugin.display());
        } else if dry_run {
            println!("Plugin: would write {}", plugin.display());
        } else {
            std::fs::create_dir_all(path.parent().expect("in the plugin directory"))?;
            std::fs::write(&plugin, OPENCODE_PLUGIN)?;
            println!("Plugin: wrote {}", plugin.display());
        }
    }
    let mut settings = match std::fs::read_to_string(&path) {
        Ok(text) if text.trim().is_empty() => Value::Object(Map::new()),
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("{} is not valid JSON; not changing it", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Value::Object(Map::new()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let added = merge_hooks(&mut settings, agent, &format!("{nomd} hook {}", agent.name()))?;
    if added.is_empty() {
        println!("Hooks: already set up in {}", path.display());
    } else if dry_run {
        println!("Hooks: would update {} in {}", added.join(", "), path.display());
    } else {
        write_json(&path, &settings)?;
        println!("Hooks: updated {} in {}", added.join(", "), path.display());
    }

    // MCP server
    if mcp {
        let cli = agent.name();
        let args: Vec<&str> = match agent {
            Agent::Claude => vec!["mcp", "add", "--scope", scope.as_str(), "nomd", "--"],
            // Codex keeps MCP servers in its user config only
            Agent::Codex => vec!["mcp", "add", "nomd", "--"],
            Agent::Opencode if scope == Scope::User => vec!["mcp", "add", "--global", "nomd", "--"],
            Agent::Opencode => vec!["mcp", "add", "nomd", "--"],
        };
        let manual = format!("{cli} {} {nomd} mcp", args.join(" "));
        let registered = match agent {
            // `opencode mcp list` connects to the servers: read its config
            Agent::Opencode => Command::new(cli)
                .arg("--version")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| (opencode_mcp_command(scope).is_some() && s.success(), s)),
            _ => Command::new(cli)
                .args(["mcp", "get", "nomd"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| (s.success(), s)),
        };
        match registered {
            Err(_) => println!("MCP: `{cli}` not found on the PATH; register the server with:\n  {manual}"),
            Ok((true, _)) => println!("MCP: server \"nomd\" is already registered"),
            Ok(_) if dry_run => println!("MCP: would run `{manual}`"),
            Ok(_) => {
                let mut cmd = Command::new(cli);
                cmd.args(&args);
                cmd.args(&nomd_words).arg("mcp");
                let status = cmd.stdin(Stdio::null()).status()?;
                if status.success() {
                    let scope = match agent {
                        Agent::Claude | Agent::Opencode => scope.as_str(),
                        Agent::Codex => "user",
                    };
                    println!("MCP: registered server \"nomd\" ({scope} scope)");
                } else {
                    println!("MCP: registering failed; try:\n  {manual}");
                }
            }
        }
    }

    if !dry_run && !added.is_empty() {
        match agent {
            Agent::Claude => println!("Restart running Claude Code sessions to pick up the hooks."),
            Agent::Codex => println!(
                "Codex runs new hooks only once you trust them: start codex and review them with /hooks."
            ),
            Agent::Opencode => {
                println!("Restart the opencode service to load the plugin: opencode service restart")
            }
        }
    }
    Ok(())
}

/// The settings file of an agent's hooks (for opencode: of its nomd plugin).
pub fn hooks_path(agent: Agent, scope: Scope) -> anyhow::Result<PathBuf> {
    match agent {
        Agent::Claude => claude_settings_path(scope),
        Agent::Codex => codex_hooks_path(scope),
        Agent::Opencode => Ok(opencode_plugin_dir(scope)?.join("nomd.json")),
    }
}

#[cfg(any(feature = "server", test))]
fn read_settings(path: &Path) -> anyhow::Result<Option<Value>> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(None),
        Ok(text) => Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("{} is not valid JSON", path.display()))?,
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

#[cfg(any(feature = "server", test))]
/// All nomd hook entries of the agent in the settings.
fn nomd_hooks_mut(settings: &mut Value, agent: Agent) -> Vec<&mut Value> {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return vec![];
    };
    hooks
        .values_mut()
        .filter_map(Value::as_array_mut)
        .flatten()
        .filter_map(|g| g.get_mut("hooks").and_then(Value::as_array_mut))
        .flatten()
        .filter(|h| is_nomd_hook(h, agent))
        .collect()
}

#[cfg(any(feature = "server", test))]
/// The programs (first word of the command) the agent's nomd hooks call in
/// the settings at `path`; empty if nomd is not set up there.
pub fn hook_programs(agent: Agent, path: &Path) -> anyhow::Result<Vec<String>> {
    let Some(mut settings) = read_settings(path)? else {
        return Ok(vec![]);
    };
    let mut programs: Vec<String> = nomd_hooks_mut(&mut settings, agent)
        .into_iter()
        .filter_map(|h| h.get("command").and_then(Value::as_str).map(|c| first_word(c).0))
        .collect();
    programs.sort();
    programs.dedup();
    Ok(programs)
}

#[cfg(any(feature = "server", test))]
/// Make the agent's nomd hooks in the settings at `path` call `program`,
/// keeping their arguments. Returns whether something changed.
pub fn repoint_hooks(agent: Agent, path: &Path, program: &str) -> anyhow::Result<bool> {
    let Some(mut settings) = read_settings(path)? else {
        return Ok(false);
    };
    let mut changed = false;
    for hook in nomd_hooks_mut(&mut settings, agent) {
        let Some(command) = hook.get("command").and_then(Value::as_str) else {
            continue;
        };
        let (old, rest) = first_word(command);
        if old != program {
            hook["command"] = Value::String(format!("{}{rest}", shell_word(program)));
            changed = true;
        }
    }
    if changed {
        write_json(path, &settings)?;
    }
    Ok(changed)
}

#[cfg(any(feature = "server", test))]
/// Split the first word (unquoted) off a shell line written by [`shell_line`].
fn first_word(line: &str) -> (String, &str) {
    let line = line.trim_start();
    let mut word = String::new();
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => {
                for (_, c) in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '\\' => {
                if let Some((_, c)) = chars.next() {
                    word.push(c);
                }
            }
            c if c.is_whitespace() => return (word, &line[i..]),
            c => word.push(c),
        }
    }
    (word, "")
}

#[cfg(feature = "server")]
/// The program of the user-scope `nomd` MCP server registered with the agent.
pub fn mcp_program(agent: Agent) -> Option<String> {
    let home = directories::BaseDirs::new()?.home_dir().to_path_buf();
    match agent {
        Agent::Claude => {
            let path = match std::env::var_os("CLAUDE_CONFIG_DIR") {
                Some(d) => PathBuf::from(d).join(".claude.json"),
                None => home.join(".claude.json"),
            };
            let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
            v.pointer("/mcpServers/nomd/command")?.as_str().map(str::to_string)
        }
        Agent::Codex => {
            let dir = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
            let t: toml::Table = toml::from_str(&std::fs::read_to_string(dir.join("config.toml")).ok()?).ok()?;
            t.get("mcp_servers")?.get("nomd")?.get("command")?.as_str().map(str::to_string)
        }
        Agent::Opencode => opencode_mcp_command(Scope::User)?.into_iter().next(),
    }
}

#[cfg(feature = "server")]
/// Register the user-scope `nomd` MCP server again, with `nomd_words`.
pub fn reregister_mcp(agent: Agent, nomd_words: &[String]) -> anyhow::Result<()> {
    let cli = agent.name();
    let scope: &[&str] = match agent {
        Agent::Claude => &["--scope", "user"],
        Agent::Codex => &[],
        Agent::Opencode => &["--global"],
    };
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    // opencode has no `mcp remove`; its `mcp add` replaces the server
    if agent != Agent::Opencode {
        quiet(Command::new(cli).args(["mcp", "remove"]).args(scope).arg("nomd"))
            .with_context(|| format!("running {cli}"))?;
    }
    let status = quiet(Command::new(cli).args(["mcp", "add"]).args(scope).args(["nomd", "--"]).args(nomd_words).arg("mcp"))?;
    if !status.success() {
        bail!("`{cli} mcp add` failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_first_word() {
        assert_eq!(first_word("nomd hook claude"), ("nomd".to_string(), " hook claude"));
        assert_eq!(
            first_word("'/a b/it'\\''s/nomd' --config /x hook codex"),
            ("/a b/it's/nomd".to_string(), " --config /x hook codex")
        );
        assert_eq!(first_word("nomd"), ("nomd".to_string(), ""));
    }

    #[test]
    fn repoint() {
        let dir = std::env::temp_dir().join(format!("nomd-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let mut s = json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "notify-send done"}]}]}});
        merge_hooks(&mut s, Agent::Claude, "/old/nomd --config /c.toml hook claude").unwrap();
        write_json(&path, &s).unwrap();
        assert_eq!(hook_programs(Agent::Claude, &path).unwrap(), ["/old/nomd"]);
        assert!(repoint_hooks(Agent::Claude, &path, "/new dir/nomd").unwrap());
        assert_eq!(hook_programs(Agent::Claude, &path).unwrap(), ["/new dir/nomd"]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("'/new dir/nomd' --config /c.toml hook claude"));
        assert!(text.contains("notify-send done"));
        assert!(!repoint_hooks(Agent::Claude, &path, "/new dir/nomd").unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merge_into_empty() {
        let mut s = json!({});
        let added = merge_hooks(&mut s, Agent::Claude, "nomd hook claude").unwrap();
        assert_eq!(added.len(), 7);
        assert!(s["hooks"]["PostToolUse"][0].get("matcher").is_none());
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
        let added = merge_hooks(&mut s, Agent::Claude, "/opt/nomd --config /x.toml hook claude").unwrap();
        assert_eq!(added.len(), 7);
        assert_eq!(s["model"], json!("opus"));
        let stop = s["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], json!("notify-send done"));

        let before = s.clone();
        // a second run, even with another nomd path, changes nothing
        assert!(merge_hooks(&mut s, Agent::Claude, "nomd hook claude").unwrap().is_empty());
        assert_eq!(s, before);
        // key order is preserved
        let keys: Vec<&String> = s.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["model", "hooks"]);

        // hooks installed by an older version get the newer ones added
        let mut old = json!({"hooks": {"PostToolUse": [
            {"matcher": "TodoWrite", "hooks": [{"type": "command", "command": "nomd hook claude"}]}
        ]}});
        let added = merge_hooks(&mut old, Agent::Claude, "nomd hook claude").unwrap();
        assert!(added.contains(&"PostToolUse".to_string()));
        let post = old["hooks"]["PostToolUse"].as_array().unwrap();
        assert_eq!(post.len(), 1);
        assert!(post[0].get("matcher").is_none());
    }

    #[test]
    fn rejects_unexpected_shapes() {
        assert!(merge_hooks(&mut json!([]), Agent::Claude, "nomd hook claude").is_err());
        assert!(merge_hooks(&mut json!({"hooks": []}), Agent::Claude, "nomd hook claude").is_err());
    }

    #[test]
    fn codex_keeps_other_hooks() {
        // e.g. an existing PreToolUse hook of another tool
        let mut s = json!({"hooks": {"PreToolUse": [
            {"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook codex"}]}
        ]}});
        let added = merge_hooks(&mut s, Agent::Codex, "nomd hook codex").unwrap();
        assert_eq!(added.len(), 8);
        assert_eq!(s["hooks"]["PreToolUse"][0]["hooks"][0]["command"], json!("rtk hook codex"));
        assert!(s["hooks"]["PostToolUse"][0].get("matcher").is_none());
        assert_eq!(s["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"], json!(3));
        assert!(merge_hooks(&mut s, Agent::Codex, "nomd hook codex").unwrap().is_empty());
        // Claude hooks are a separate set
        assert!(!is_nomd_hook(&json!({"command": "nomd hook codex"}), Agent::Claude));
    }

    #[test]
    fn upgrades_legacy_question_hook_without_duplicating_it() {
        let mut s = json!({"hooks": {"PreToolUse": [{"matcher": "AskUserQuestion", "hooks": [
            {"type": "command", "command": "nomd hook claude"},
            {"type": "command", "command": "notify-send question"}
        ]}]}});
        merge_hooks(&mut s, Agent::Claude, "nomd hook claude").unwrap();
        let groups = s["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0]["hooks"].as_array().unwrap().len(), 1);
        assert_eq!(groups[0]["hooks"][0]["command"], "notify-send question");
        assert_eq!(groups[1]["hooks"][0]["command"], "nomd hook claude");
        assert!(groups[1].get("matcher").is_none());
        assert!(merge_hooks(&mut s, Agent::Claude, "nomd hook claude").unwrap().is_empty());
    }

    #[test]
    fn detects_hooks_missing_tool_use() {
        let old = json!({"hooks": {
            "Stop": [{"hooks": [{"type": "command", "command": "nomd hook claude"}]}],
            "PreToolUse": [{"matcher": "AskUserQuestion", "hooks": [{"type": "command", "command": "nomd hook claude"}]}],
            "PostToolUse": [{"matcher": "TodoWrite", "hooks": [{"type": "command", "command": "nomd hook claude"}]}]
        }});
        assert!(misses_tool_hooks(&old, Agent::Claude));
        let mut upgraded = old.clone();
        merge_hooks(&mut upgraded, Agent::Claude, "nomd hook claude").unwrap();
        assert!(!misses_tool_hooks(&upgraded, Agent::Claude));
        // nomd not installed here (maybe in another scope): nothing to say
        let other = json!({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "rtk hook claude"}]}]}});
        assert!(!misses_tool_hooks(&other, Agent::Claude));
        assert!(!misses_tool_hooks(&json!({}), Agent::Claude));
    }

    #[test]
    fn opencode_hooks_file() {
        let mut s = json!({});
        let added = merge_hooks(&mut s, Agent::Opencode, "/opt/nomd --config /c.toml hook opencode").unwrap();
        assert_eq!(added, ["event"]);
        assert_eq!(s["hooks"]["event"][0]["hooks"][0]["command"], json!("/opt/nomd --config /c.toml hook opencode"));
        assert!(merge_hooks(&mut s, Agent::Opencode, "nomd hook opencode").unwrap().is_empty());
        assert!(!is_nomd_hook(&json!({"command": "nomd hook opencode"}), Agent::Codex));
        // the plugin reads the commands from there
        assert!(OPENCODE_PLUGIN.contains("nomd.json") && OPENCODE_PLUGIN.contains(".hooks?.event"));
        assert!(opencode_plugin_dir(Scope::Local).is_err());
        assert_eq!(opencode_plugin_dir(Scope::Project).unwrap(), Path::new(".opencode/plugins/nomd"));
    }

    #[test]
    fn jsonc() {
        let text = r#"{
          // a comment, with "quotes"
          "url": "http://x//y", /* block, */
          "mcp": {"servers": {"nomd": {"type": "local", "command": ["nomd", "mcp",],},},},
        }"#;
        let v: Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(v["url"], json!("http://x//y"));
        assert_eq!(v.pointer("/mcp/servers/nomd/command/1"), Some(&json!("mcp")));
        assert_eq!(strip_jsonc(r#"["a\"", "b"]"#), r#"["a\"", "b"]"#);
        assert_eq!(strip_jsonc("[1, // x\n]"), "[1 \n]");
    }

    #[test]
    fn command_with_config() {
        assert_eq!(shell_line(&nomd_command(None, None).unwrap()), "nomd");
        let config = Path::new("/etc/nomd client.toml");
        let words = nomd_command(Some("/usr/bin/nomd".into()), Some(config)).unwrap();
        // the config path is made absolute: on Windows that adds the drive
        let absolute = std::path::absolute(config).unwrap().display().to_string();
        assert_eq!(words, ["/usr/bin/nomd", "--config", absolute.as_str()]);
        #[cfg(unix)]
        assert_eq!(shell_line(&words), "/usr/bin/nomd --config '/etc/nomd client.toml'");
    }
}
