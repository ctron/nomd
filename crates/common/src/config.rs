//! TOML configuration files. All nomd configuration lives here; there are no
//! environment-variable or flag based settings besides choosing the file.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid config {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
}

// ---------------------------------------------------------------- server

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    pub server: ServerSection,
    pub database: DatabaseSection,
    pub auth: AuthSection,
    pub events: EventsSection,
    pub integrations: IntegrationsSection,
    pub log: LogSection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerSection {
    pub bind: String,
    pub public_url: String,
    /// Directory for the database and generated state (keys). Default: the
    /// platform's data directory, see [`default_data_dir`].
    pub data_dir: PathBuf,
}

impl Default for ServerSection {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:8080".into(),
            public_url: "http://localhost:8080".into(),
            data_dir: default_data_dir(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DatabaseSection {
    /// Database URL. Default: `nomd.db` in the data directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AuthSection {
    /// Cookie lifetime for remembered browser logins.
    #[serde(with = "humantime_serde")]
    pub session_ttl: Duration,
    /// Set to true when served via HTTPS.
    pub cookie_secure: bool,
}

impl Default for AuthSection {
    fn default() -> Self {
        Self {
            session_ttl: Duration::from_secs(30 * 24 * 3600),
            cookie_secure: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventsSection {
    #[serde(with = "humantime_serde")]
    pub keepalive: Duration,
    pub channel_capacity: usize,
}

impl Default for EventsSection {
    fn default() -> Self {
        Self {
            keepalive: Duration::from_secs(15),
            channel_capacity: 1024,
        }
    }
}

/// Fetching the state of referenced GitHub issues/PRs and JIRA issues.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IntegrationsSection {
    /// How often references of open cards are refreshed (done cards: daily)
    #[serde(with = "humantime_serde")]
    pub refresh: Duration,
    /// Timeout of one request to GitHub or JIRA
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
}

impl Default for IntegrationsSection {
    fn default() -> Self {
        Self {
            refresh: Duration::from_secs(15 * 60),
            timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogSection {
    /// tracing filter directive, e.g. "info" or "nomd_server=debug,info"
    pub level: String,
}

impl ServerConfig {
    /// The database URL: the configured one, or `nomd.db` in the data directory.
    pub fn database_url(&self) -> String {
        match &self.database.url {
            Some(url) => url.clone(),
            None => sqlite_url(&self.server.data_dir.join("nomd.db")),
        }
    }

    /// Make relative paths (`data_dir`, the file of a `sqlite://` URL)
    /// relative to `base`, the directory of the config file, instead of the
    /// working directory.
    pub fn resolve_paths(&mut self, base: &Path) {
        if self.server.data_dir.is_relative() {
            self.server.data_dir = base.join(&self.server.data_dir);
        }
        if let Some(url) = &self.database.url
            && let Some(rest) = url.strip_prefix("sqlite://")
        {
            let (file, params) = rest.split_once('?').map_or((rest, None), |(f, p)| (f, Some(p)));
            if !file.is_empty() && file != ":memory:" && Path::new(file).is_relative() {
                let mut resolved = format!("sqlite://{}", url_path(&base.join(file)));
                if let Some(p) = params {
                    resolved.push('?');
                    resolved.push_str(p);
                }
                self.database.url = Some(resolved);
            }
        }
    }
}

/// A path as written in a database URL. On Windows with `/` as separator:
/// sea-orm checks the URL with `url::Url::parse`, which rejects
/// `sqlite://C:\dir\nomd.db` (and SQLite takes `C:/dir/nomd.db` just as well).
fn url_path(path: &Path) -> String {
    let s = path.display().to_string();
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

/// A `sqlite://` URL for a file, created if missing. The path is
/// percent-encoded where sqlx would misread it (`%`, `?`, `#`).
pub fn sqlite_url(path: &Path) -> String {
    let mut file = String::new();
    for c in url_path(path).chars() {
        match c {
            '%' => file.push_str("%25"),
            '?' => file.push_str("%3F"),
            '#' => file.push_str("%23"),
            c => file.push(c),
        }
    }
    format!("sqlite://{file}?mode=rwc")
}

/// The platform's data directory for nomd: `$XDG_DATA_HOME/nomd`
/// (`~/.local/share/nomd`) on Linux, `~/Library/Application Support/nomd` on
/// macOS; `./data` if there is no home directory.
pub fn default_data_dir() -> PathBuf {
    project_dirs()
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("./data"))
}

impl Default for LogSection {
    fn default() -> Self {
        Self {
            level: "info".into(),
        }
    }
}

pub const SERVER_TEMPLATE: &str = r#"# nomd server configuration

[server]
# Address to listen on
bind = "127.0.0.1:8080"
# URL under which the server is reachable (used in links and for agents)
public_url = "http://localhost:8080"
# Directory for the database and generated keys; relative paths are relative
# to this file. Default: ~/.local/share/nomd (Linux),
# ~/Library/Application Support/nomd (macOS)
# data_dir = "/path/to/data"

[database]
# Default: nomd.db in the data directory
# url = "sqlite:///path/to/nomd.db?mode=rwc"

[auth]
# Lifetime of a remembered browser login
session_ttl = "30days"
# Set to true when served via HTTPS
cookie_secure = false

[events]
# Keepalive interval of the live event stream
keepalive = "15s"
# Per-user buffer of change events
channel_capacity = 1024

[integrations]
# How often the state of referenced GitHub/JIRA issues is refreshed
# (references of done cards: daily). Credentials are set per user in the web UI.
refresh = "15m"
# Timeout of one request to GitHub or JIRA
timeout = "15s"

[log]
level = "info"
"#;

// ---------------------------------------------------------------- client

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClientConfig {
    pub server_url: String,
    pub token: Option<String>,
    /// Name of this machine as shown in nomd.
    pub machine: String,
    #[serde(with = "humantime_serde")]
    pub timeout: Duration,
    pub spool_dir: Option<PathBuf>,
    /// Send prompts (truncated) to name sessions and show where they are.
    pub send_prompts: bool,
    /// Send the agents' session recaps ("last known state").
    pub send_recaps: bool,
    /// Send the agent's last message when it stops (shown without a recap).
    pub send_messages: bool,
    pub agents: BTreeMap<String, AgentConfig>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// Template of the resume command; `{session_id}` is replaced.
    pub resume_cmd: String,
    /// Template to start a new session for a card (`nomd start`): `{prompt}`
    /// is replaced by the (quoted) first prompt, `{session_id}` by a new
    /// session id if the agent can be given one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_cmd: Option<String>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        let agents = [
            ("claude", "claude --resume {session_id}", Some("claude --session-id {session_id} {prompt}")),
            ("opencode", "opencode --session {session_id}", Some("opencode --session {session_id} --prompt {prompt}")),
            ("codex", "codex resume {session_id}", Some("codex {prompt}")),
            ("vibe", "vibe --resume {session_id}", None),
        ]
        .into_iter()
        .map(|(k, resume, start)| {
            (
                k.to_string(),
                AgentConfig {
                    resume_cmd: resume.to_string(),
                    start_cmd: start.map(str::to_string),
                },
            )
        })
        .collect();
        Self {
            server_url: "http://localhost:8080".into(),
            token: None,
            machine: String::new(),
            timeout: Duration::from_secs(2),
            spool_dir: None,
            send_prompts: true,
            send_recaps: true,
            send_messages: true,
            agents,
        }
    }
}

pub const CLIENT_TEMPLATE: &str = r#"# nomd client configuration (written by `nomd login`)

server_url = "http://localhost:8080"
# API token, create one in the web UI or via `nomd login`
# token = "nomd_..."
# Name of this machine as shown in nomd (defaults to the hostname)
machine = ""
# Timeout for reporting to the server; hooks never block the agent longer
timeout = "2s"
# Where reports are queued while the server is unreachable
# (default: ~/.cache/nomd/spool)
# spool_dir = "/path/to/spool"
# Send prompts (truncated) to name sessions and show where they are
send_prompts = true
# Send the agents' session recaps (shown as "last known state")
send_recaps = true
# Send the agent's last message when it stops (shown when there is no recap)
send_messages = true

# start_cmd: how `nomd start <card>` starts a session ({prompt}: the first
# prompt, {session_id}: a new session id, for agents that accept one)
[agents.claude]
resume_cmd = "claude --resume {session_id}"
start_cmd = "claude --session-id {session_id} {prompt}"

[agents.opencode]
resume_cmd = "opencode --session {session_id}"
start_cmd = "opencode --session {session_id} --prompt {prompt}"

[agents.codex]
resume_cmd = "codex resume {session_id}"
start_cmd = "codex {prompt}"

[agents.vibe]
resume_cmd = "vibe --resume {session_id}"
"#;

// ---------------------------------------------------------------- loading

fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "nomd")
}

/// Default location of the server config: `./nomd.toml` if present, else the
/// user config dir.
pub fn default_server_config_path() -> PathBuf {
    let local = PathBuf::from("nomd.toml");
    if local.exists() {
        return local;
    }
    project_dirs()
        .map(|d| d.config_dir().join("server.toml"))
        .unwrap_or(local)
}

/// The server config in the user's config directory (where `nomd setup`
/// writes it), regardless of a `./nomd.toml`.
pub fn user_server_config_path() -> PathBuf {
    project_dirs()
        .map(|d| d.config_dir().join("server.toml"))
        .unwrap_or_else(|| PathBuf::from("nomd.toml"))
}

pub fn default_client_config_path() -> PathBuf {
    project_dirs()
        .map(|d| d.config_dir().join("config.toml"))
        .unwrap_or_else(|| PathBuf::from("nomd-client.toml"))
}

pub fn parse<T: serde::de::DeserializeOwned>(path: &Path, text: &str) -> Result<T, ConfigError> {
    toml::from_str(text).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })
}

/// Load a config file. A missing file yields the defaults (`Ok(None)` for the
/// "found" flag), any other error is reported.
pub fn load<T>(path: &Path) -> Result<(T, bool), ConfigError>
where
    T: serde::de::DeserializeOwned + Default,
{
    match std::fs::read_to_string(path) {
        Ok(text) => Ok((parse(path, &text)?, true)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((T::default(), false)),
        Err(source) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Returns a warning if the file is readable by group or others (it may hold secrets).
pub fn permission_warning(path: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(path).ok()?.permissions().mode();
        if mode & 0o077 != 0 {
            return Some(format!(
                "{} is accessible by group/others (mode {:o}); consider `chmod 600`",
                path.display(),
                mode & 0o777
            ));
        }
    }
    let _ = path;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_template_matches_defaults() {
        let c: ServerConfig = parse(Path::new("t"), SERVER_TEMPLATE).unwrap();
        assert_eq!(c, ServerConfig::default());
    }

    #[test]
    fn client_template_matches_defaults() {
        let c: ClientConfig = parse(Path::new("t"), CLIENT_TEMPLATE).unwrap();
        assert_eq!(c, ClientConfig::default());
    }

    #[test]
    fn empty_is_default() {
        let c: ServerConfig = parse(Path::new("t"), "").unwrap();
        assert_eq!(c, ServerConfig::default());
    }

    #[test]
    fn unknown_keys_rejected() {
        let e = parse::<ServerConfig>(Path::new("t"), "[server]\nbnid = \"x\"\n").unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("bnid"), "{msg}");
        assert!(msg.contains("line 2"), "{msg}");
    }

    #[test]
    fn database_defaults_to_data_dir() {
        let c: ServerConfig = parse(Path::new("t"), "[server]\ndata_dir = \"/srv/my data\"\n").unwrap();
        assert_eq!(c.database_url(), "sqlite:///srv/my data/nomd.db?mode=rwc");
        assert_eq!(sqlite_url(Path::new("/a%b/c?#.db")), "sqlite:///a%25b/c%3F%23.db?mode=rwc");
        let c: ServerConfig = parse(Path::new("t"), "[database]\nurl = \"sqlite::memory:\"\n").unwrap();
        assert_eq!(c.database_url(), "sqlite::memory:");
    }

    #[test]
    fn relative_paths_follow_the_config_file() {
        let mut c: ServerConfig = parse(
            Path::new("t"),
            "[server]\ndata_dir = \"./data\"\n[database]\nurl = \"sqlite://./data/nomd.db?mode=rwc\"\n",
        )
        .unwrap();
        c.resolve_paths(Path::new("/etc/nomd"));
        assert_eq!(c.server.data_dir, Path::new("/etc/nomd/./data"));
        assert_eq!(c.database_url(), "sqlite:///etc/nomd/./data/nomd.db?mode=rwc");

        let mut c: ServerConfig = parse(
            Path::new("t"),
            "[server]\ndata_dir = \"/var/x\"\n[database]\nurl = \"sqlite:///var/x/n.db\"\n",
        )
        .unwrap();
        c.resolve_paths(Path::new("/etc/nomd"));
        assert_eq!(c.server.data_dir, Path::new("/var/x"));
        assert_eq!(c.database_url(), "sqlite:///var/x/n.db");

        let mut c: ServerConfig = parse(Path::new("t"), "[database]\nurl = \"sqlite::memory:\"\n").unwrap();
        c.resolve_paths(Path::new("/etc/nomd"));
        assert_eq!(c.database_url(), "sqlite::memory:");
    }

    #[test]
    fn partial_override() {
        let c: ServerConfig =
            parse(Path::new("t"), "[auth]\nsession_ttl = \"1h\"\n").unwrap();
        assert_eq!(c.auth.session_ttl, Duration::from_secs(3600));
        assert_eq!(c.server, ServerSection::default());
    }
}
