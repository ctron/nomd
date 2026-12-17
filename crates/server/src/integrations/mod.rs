//! Talking to GitHub and JIRA: fetching referenced issues/PRs, searching for
//! import, checking a connection. Credentials are per user (`integrations`
//! table); without a secret only what is public works.

pub mod github;
pub mod jira;
pub mod secrets;

use nomd_common::api::{CiStatus, IntegrationAuth, IntegrationKind, NodeKind, RefKind, RefStatus};
use nomd_common::config::IntegrationsSection;
use nomd_entity::integration;
use reqwest::{RequestBuilder, Response, StatusCode};
use secrets::Secrets;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::format_description;

/// Most results of one search.
pub const SEARCH_LIMIT: usize = 50;

pub struct Integrations {
    http: reqwest::Client,
    pub secrets: Secrets,
    /// How often references of open cards are refreshed
    pub refresh: Duration,
    /// Rate limited until (per connection; anonymous ones share the limit of
    /// the server's address)
    limits: Mutex<HashMap<String, OffsetDateTime>>,
}

impl Integrations {
    pub fn new(config: &IntegrationsSection, secrets: Secrets) -> Self {
        let http = reqwest::Client::builder()
            .timeout(config.timeout)
            .user_agent(concat!("nomd/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("HTTP client");
        Self { http, secrets, refresh: config.refresh, limits: Mutex::default() }
    }

    /// A connection ready to make requests.
    pub fn connect<'a>(&'a self, model: &'a integration::Model) -> Result<Conn<'a>, FetchError> {
        let secret = match &model.secret {
            Some(s) => Some(self.secrets.decrypt(s).map_err(|e| FetchError::Other(e.to_string()))?),
            None => None,
        };
        Ok(Conn {
            model,
            kind: model.kind.parse().unwrap_or_default(),
            auth: model.auth.parse().unwrap_or_default(),
            secret,
            owner: self,
        })
    }
}

/// What was fetched about an issue or PR.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub ref_kind: RefKind,
    /// `owner/repo#12`, `PROJ-123`
    pub key: String,
    /// Its web page
    pub url: String,
    pub title: String,
    /// As the system names it: `open`, `merged`, `draft`, `In Review`, ...
    pub state: String,
    pub status: RefStatus,
    pub assignee: Option<String>,
    /// CI of an open PR (only fetched for a single PR, not in searches)
    pub ci: Option<CiStatus>,
    /// The kind a card made from it gets
    pub node_kind: NodeKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    /// The credentials were refused
    Auth(String),
    /// Anonymous, and not public (or not there)
    NotVisible,
    NotFound,
    RateLimited(OffsetDateTime),
    /// The API was removed (410 Gone)
    Gone(String),
    /// Network, unexpected answers, ...
    Other(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auth(m) => write!(f, "credentials refused: {m}"),
            Self::NotVisible => f.write_str("not found or not visible without a token"),
            Self::NotFound => f.write_str("not found (or no access)"),
            Self::RateLimited(until) => write!(f, "rate limited until {}", until.format(format_description!("[hour]:[minute] UTC")).map_err(|_| std::fmt::Error)?),
            Self::Gone(m) => write!(f, "410 Gone{}", if m.is_empty() { String::new() } else { format!(": {m}") }),
            Self::Other(m) => f.write_str(m),
        }
    }
}

pub struct Conn<'a> {
    pub model: &'a integration::Model,
    pub kind: IntegrationKind,
    pub auth: IntegrationAuth,
    secret: Option<String>,
    owner: &'a Integrations,
}

impl Conn<'_> {
    fn anonymous(&self) -> bool {
        self.auth == IntegrationAuth::None || self.secret.is_none()
    }

    fn limit_key(&self) -> String {
        if self.anonymous() { format!("anonymous {}", self.model.api_url) } else { self.model.id.to_string() }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.model.api_url.trim_end_matches('/'))
    }

    fn authorize(&self, req: RequestBuilder) -> RequestBuilder {
        let req = match self.kind {
            IntegrationKind::Github => req
                .header("accept", "application/vnd.github+json")
                .header("x-github-api-version", "2022-11-28"),
            IntegrationKind::Jira => req.header("accept", "application/json"),
        };
        match (&self.secret, self.auth) {
            (Some(s), IntegrationAuth::Token) => req.bearer_auth(s),
            (Some(s), IntegrationAuth::Basic) => req.basic_auth(self.model.username.clone().unwrap_or_default(), Some(s)),
            _ => req,
        }
    }

    pub async fn get(&self, path: &str, query: &[(&str, &str)]) -> Result<Value, FetchError> {
        let req = self.owner.http.get(self.url(path)).query(query);
        self.send(req).await
    }

    pub async fn post(&self, path: &str, body: &Value) -> Result<Value, FetchError> {
        let req = self.owner.http.post(self.url(path)).json(body);
        self.send(req).await
    }

    async fn github_graphql(&self, body: &Value) -> Result<Value, FetchError> {
        let base = self.model.api_url.trim_end_matches('/');
        let (base, path) = match base.strip_suffix("/api/v3") {
            Some(host) => (host, "/api/graphql"),
            None => (base, "/graphql"),
        };
        self.send(self.owner.http.post(format!("{base}{path}")).json(body)).await
    }

    async fn send(&self, req: RequestBuilder) -> Result<Value, FetchError> {
        let key = self.limit_key();
        if let Some(until) = self.owner.limits.lock().unwrap().get(&key).copied()
            && until > OffsetDateTime::now_utc()
        {
            return Err(FetchError::RateLimited(until));
        }
        let resp = self.authorize(req).send().await.map_err(|e| FetchError::Other(error_chain(&e)))?;
        if let Some(until) = rate_limited(&resp) {
            self.owner.limits.lock().unwrap().insert(key, until);
            return Err(FetchError::RateLimited(until));
        }
        let status = resp.status();
        if status.is_success() {
            return resp.json().await.map_err(|e| FetchError::Other(format!("unexpected answer: {e}")));
        }
        let message = resp.json::<Value>().await.ok().and_then(|v| error_message(&v)).unwrap_or_default();
        let anonymous = self.anonymous();
        Err(match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND if anonymous => {
                FetchError::NotVisible
            }
            StatusCode::UNAUTHORIZED => FetchError::Auth(or(message, "401 Unauthorized")),
            // GitHub answers 404 for private repositories it doesn't let you see
            StatusCode::NOT_FOUND => FetchError::NotFound,
            StatusCode::FORBIDDEN => FetchError::Auth(or(message, "403 Forbidden")),
            StatusCode::GONE => FetchError::Gone(message),
            s => FetchError::Other(format!("{s}{}", if message.is_empty() { String::new() } else { format!(": {message}") })),
        })
    }

    /// Fetch the issue/PR a reference points to.
    pub async fn fetch(&self, kind: RefKind, url: &str) -> Result<Item, FetchError> {
        match (self.kind, kind) {
            (IntegrationKind::Github, RefKind::GithubIssue | RefKind::GithubPr) => {
                let (owner, repo, number) =
                    github::parse_url(url).ok_or_else(|| FetchError::Other("not an issue or PR link".into()))?;
                github::fetch(self, &owner, &repo, number).await
            }
            (IntegrationKind::Jira, RefKind::Jira) => {
                let key = url.rsplit('/').next().unwrap_or_default();
                jira::fetch(self, key).await
            }
            _ => Err(FetchError::Other("not a reference of this connection".into())),
        }
    }

    /// A search, or the one issue/PR a query that is just its key or link names.
    pub async fn search(&self, query: &str) -> Result<Vec<Item>, FetchError> {
        if let Some(item) = self.single(query).await {
            return item.map(|i| vec![i]);
        }
        match self.kind {
            IntegrationKind::Github => github::search(self, query).await,
            IntegrationKind::Jira => jira::search(self, query).await,
        }
    }

    /// `PROJ-123`, `owner/repo#12` or an issue/PR link: that one item.
    async fn single(&self, query: &str) -> Option<Result<Item, FetchError>> {
        let q = query.trim();
        if q.contains(char::is_whitespace) {
            return None;
        }
        match self.kind {
            IntegrationKind::Jira => {
                let upper = q.to_ascii_uppercase();
                let key = if nomd_common::refs::is_jira_key(&upper) {
                    upper
                } else {
                    nomd_common::refs::parse(q).ok().filter(|r| r.kind == RefKind::Jira)?.key
                };
                Some(jira::fetch(self, &key).await)
            }
            IntegrationKind::Github => {
                let url = match nomd_common::refs::parse(q) {
                    Ok(r) if matches!(r.kind, RefKind::GithubIssue | RefKind::GithubPr) => r.url,
                    _ => q.to_string(),
                };
                let (owner, repo, number) = github::parse_url(&url)?;
                Some(github::fetch(self, &owner, &repo, number).await)
            }
        }
    }

    /// Who the connection acts as ("anonymous ..." without credentials).
    pub async fn check(&self) -> Result<String, FetchError> {
        match self.kind {
            IntegrationKind::Github => github::check(self).await,
            IntegrationKind::Jira => jira::check(self).await,
        }
    }

    pub fn base_url(&self) -> &str {
        self.model.base_url.trim_end_matches('/')
    }

    pub fn is_anonymous(&self) -> bool {
        self.anonymous()
    }
}

/// The search an import starts with.
pub fn default_query(kind: IntegrationKind, anonymous: bool) -> Option<&'static str> {
    match (kind, anonymous) {
        (IntegrationKind::Github, false) => Some("is:open assignee:@me"),
        // nobody to ask for: the user names a repository
        (IntegrationKind::Github, true) => None,
        (IntegrationKind::Jira, false) => Some("assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC"),
        // JIRA Cloud refuses unbounded queries; the time limit bounds it
        (IntegrationKind::Jira, true) => Some("statusCategory != Done AND updated >= -30d ORDER BY updated DESC"),
    }
}

fn or(message: String, default: &str) -> String {
    if message.is_empty() { default.into() } else { message }
}

fn error_chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(e) = src {
        s.push_str(": ");
        s.push_str(&e.to_string());
        src = e.source();
    }
    s
}

/// GitHub `{"message": ..}`, JIRA `{"errorMessages": [..]}`
fn error_message(v: &Value) -> Option<String> {
    if let Some(m) = v.get("message").and_then(Value::as_str) {
        return Some(m.into());
    }
    let msgs: Vec<&str> =
        v.get("errorMessages")?.as_array()?.iter().filter_map(Value::as_str).collect();
    (!msgs.is_empty()).then(|| msgs.join("; "))
}

/// GitHub: 403/429 with no requests left (until `x-ratelimit-reset`); both:
/// 429 with `retry-after` seconds.
fn rate_limited(resp: &Response) -> Option<OffsetDateTime> {
    let status = resp.status();
    if status != StatusCode::FORBIDDEN && status != StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok());
    if let Some(secs) = header("retry-after").and_then(|v| v.parse::<i64>().ok()) {
        return Some(OffsetDateTime::now_utc() + time::Duration::seconds(secs.clamp(1, 3600)));
    }
    if header("x-ratelimit-remaining") == Some("0") {
        let reset = header("x-ratelimit-reset").and_then(|v| v.parse::<i64>().ok());
        return Some(
            reset
                .and_then(|r| OffsetDateTime::from_unix_timestamp(r).ok())
                .unwrap_or_else(|| OffsetDateTime::now_utc() + time::Duration::minutes(1)),
        );
    }
    (status == StatusCode::TOO_MANY_REQUESTS).then(|| OffsetDateTime::now_utc() + time::Duration::minutes(1))
}

/// The JSON string at a path, e.g. `str_at(v, &["fields", "status", "name"])`.
pub(crate) fn str_at<'v>(v: &'v Value, path: &[&str]) -> Option<&'v str> {
    path.iter().try_fold(v, |v, k| v.get(k))?.as_str()
}
