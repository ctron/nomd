//! Talking to a nomd server as a machine (`nomd login`, reports, hooks).

pub mod git;
pub mod hooks;
pub mod mcp;
pub mod spool;

use anyhow::{Context, anyhow, bail};
use nomd_common::{
    api::{
        CreatedToken, Desk, DeskSnapshot, Edge, ErrorBody, MachineLogin, NewEdge, NewNode, NewRef,
        NewStart, Node, Ref, Session, SessionReport, StartTicket, UpdateNode,
    },
    config::{self as cfg, ClientConfig},
};
use std::path::{Path, PathBuf};

pub struct Client {
    pub config: ClientConfig,
    http: reqwest::Client,
    base: String,
}

/// Failure to deliver a report: worth retrying later or not.
#[derive(Debug)]
pub enum SendError {
    /// Server unreachable or failing: keep the report for later
    Retry(anyhow::Error),
    /// The server rejected it: retrying will not help
    Rejected(anyhow::Error),
}

impl std::fmt::Display for SendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Retry(e) => write!(f, "server not reachable: {e:#}"),
            Self::Rejected(e) => write!(f, "rejected: {e:#}"),
        }
    }
}

/// Quote for a POSIX shell.
pub fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@,".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

pub fn config_path(explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(cfg::default_client_config_path)
}

pub fn load_config(path: &Path) -> anyhow::Result<ClientConfig> {
    let (config, found) = cfg::load::<ClientConfig>(path)?;
    if !found {
        bail!("no client config at {}; run `nomd login --server <url>` first", path.display());
    }
    if let Some(w) = cfg::permission_warning(path) {
        eprintln!("warning: {w}");
    }
    Ok(config)
}

pub fn hostname() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

/// Machine name from the config, or the short host name.
pub fn machine_name(config: &ClientConfig) -> String {
    if !config.machine.is_empty() {
        return config.machine.clone();
    }
    hostname().split('.').next().unwrap_or("machine").to_string()
}

fn http(timeout: std::time::Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(concat!("nomd/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

async fn error_message(resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status();
    match resp.json::<ErrorBody>().await {
        Ok(b) => anyhow!("{} ({status})", b.error),
        Err(_) => anyhow!("HTTP {status}"),
    }
}

/// Exchange credentials for a machine token.
pub async fn machine_login(server: &str, login: &MachineLogin) -> anyhow::Result<CreatedToken> {
    let resp = http(std::time::Duration::from_secs(30))?
        .post(format!("{}/api/auth/machine-login", server.trim_end_matches('/')))
        .json(login)
        .send()
        .await
        .with_context(|| format!("connecting to {server}"))?;
    if !resp.status().is_success() {
        return Err(error_message(resp).await);
    }
    Ok(resp.json().await?)
}

#[cfg(feature = "server")]
/// Whether a client config's token works.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenState {
    Valid { username: String },
    /// The server rejects it (removed machine, other server, ...)
    Rejected,
    /// No answer from the server
    Unreachable(String),
}

impl Client {
    #[cfg(feature = "server")]
    /// Check the token against the server.
    pub async fn check_token(&self) -> TokenState {
        let resp = self
            .http
            .get(format!("{}/api/me", self.base))
            .bearer_auth(self.token())
            .send()
            .await;
        match resp {
            Err(e) => TokenState::Unreachable(format!("{e}")),
            Ok(r) if r.status() == reqwest::StatusCode::UNAUTHORIZED || r.status() == reqwest::StatusCode::FORBIDDEN => {
                TokenState::Rejected
            }
            Ok(r) if r.status().is_success() => match r.json::<nomd_common::api::Me>().await {
                Ok(me) => TokenState::Valid { username: me.username },
                Err(e) => TokenState::Unreachable(format!("unexpected answer: {e}")),
            },
            Ok(r) => TokenState::Unreachable(format!("HTTP {}", r.status())),
        }
    }

    pub fn new(config: ClientConfig) -> anyhow::Result<Self> {
        if config.token.as_deref().unwrap_or("").is_empty() {
            bail!("no token configured; run `nomd login --server <url>`");
        }
        let base = config.server_url.trim_end_matches('/').to_string();
        Ok(Self {
            http: http(config.timeout)?,
            base,
            config,
        })
    }

    fn token(&self) -> &str {
        self.config.token.as_deref().unwrap_or_default()
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> anyhow::Result<T> {
        let resp = self
            .http
            .get(format!("{}{path}", self.base))
            .bearer_auth(self.token())
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        if !resp.status().is_success() {
            return Err(error_message(resp).await);
        }
        Ok(resp.json().await?)
    }

    async fn send<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &B,
    ) -> anyhow::Result<T> {
        let resp = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(self.token())
            .header(nomd_common::api::ORIGIN_HEADER, "nomd-cli")
            .json(body)
            .send()
            .await
            .with_context(|| format!("connecting to {}", self.base))?;
        if !resp.status().is_success() {
            return Err(error_message(resp).await);
        }
        Ok(resp.json().await?)
    }

    pub async fn desks(&self) -> anyhow::Result<Vec<Desk>> {
        self.get("/api/desks").await
    }

    pub async fn snapshot(&self, desk: i64) -> anyhow::Result<DeskSnapshot> {
        self.get(&format!("/api/desks/{desk}/snapshot")).await
    }

    pub async fn node(&self, id: i64) -> anyhow::Result<Node> {
        self.get(&format!("/api/nodes/{id}")).await
    }

    pub async fn create_node(&self, desk: i64, new: &NewNode) -> anyhow::Result<Node> {
        self.send(reqwest::Method::POST, &format!("/api/desks/{desk}/nodes"), new).await
    }

    pub async fn update_node(&self, id: i64, upd: &UpdateNode) -> anyhow::Result<Node> {
        self.send(reqwest::Method::PATCH, &format!("/api/nodes/{id}"), upd).await
    }

    /// Announce a session about to be started for a card (`nomd start`).
    pub async fn start(&self, card: i64, new: &NewStart) -> anyhow::Result<StartTicket> {
        self.send(reqwest::Method::POST, &format!("/api/nodes/{card}/start"), new).await
    }

    pub async fn create_edge(&self, desk: i64, new: &NewEdge) -> anyhow::Result<Edge> {
        self.send(reqwest::Method::POST, &format!("/api/desks/{desk}/edges"), new).await
    }

    pub async fn add_ref(&self, node: i64, url: &str) -> anyhow::Result<Ref> {
        let body = NewRef { url: url.to_string() };
        self.send(reqwest::Method::POST, &format!("/api/nodes/{node}/refs"), &body).await
    }

    pub async fn sessions(&self) -> anyhow::Result<Vec<Session>> {
        self.get("/api/sessions").await
    }

    pub async fn session(&self, id: i64) -> anyhow::Result<Session> {
        self.get(&format!("/api/sessions/{id}")).await
    }

    pub async fn report(&self, report: &SessionReport) -> Result<Session, SendError> {
        let resp = self
            .http
            .post(format!("{}/api/sessions/report", self.base))
            .bearer_auth(self.token())
            .json(report)
            .send()
            .await
            .map_err(|e| SendError::Retry(e.into()))?;
        let status = resp.status();
        if status.is_success() {
            return resp.json().await.map_err(|e| SendError::Retry(e.into()));
        }
        let err = error_message(resp).await;
        // auth problems are fixable by the user (re-login); keep those reports
        if status.is_server_error() || status.as_u16() == 401 || status.as_u16() == 429 {
            Err(SendError::Retry(err))
        } else {
            Err(SendError::Rejected(err))
        }
    }

    /// Resume command for an agent from the configured templates.
    pub fn resume_cmd(&self, agent: &str, session_id: &str) -> Option<String> {
        self.config
            .agents
            .get(agent)
            .map(|a| a.resume_cmd.replace("{session_id}", session_id))
    }
}

#[cfg(test)]
mod tests {
    use super::sh_quote;

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("/src/nomd"), "/src/nomd");
        assert_eq!(sh_quote("a b"), "'a b'");
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(sh_quote(""), "''");
    }
}
