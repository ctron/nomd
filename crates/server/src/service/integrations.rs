//! A user's connections to GitHub and JIRA; searching and importing issues
//! as cards.

use super::{Ctx, desks, nodes, ref_sync};
use crate::error::ApiError;
use crate::integrations::{self, FetchError, Integrations, Item};
use time::OffsetDateTime;
use nomd_common::api::{
    Change, DEFAULT_NODE_H, DEFAULT_NODE_W, DeskName, ImportItem, ImportRequest, Integration, IntegrationAuth,
    IntegrationKind, Imported, NewIntegration, NewNode, NodeStatus, RefKind, RefStatus, UpdateIntegration,
};
use nomd_entity::{desk, integration, node, reference};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set};
use std::collections::HashMap;

const MAX_INTEGRATIONS: usize = 20;
const MAX_IMPORT: usize = 50;

pub fn to_api(m: &integration::Model) -> Integration {
    let kind = m.kind.parse().unwrap_or_default();
    let auth: IntegrationAuth = m.auth.parse().unwrap_or_default();
    let anonymous = auth == IntegrationAuth::None || m.secret.is_none();
    Integration {
        id: m.id,
        kind,
        name: m.name.clone(),
        base_url: m.base_url.clone(),
        api_url: m.api_url.clone(),
        auth,
        username: m.username.clone(),
        has_secret: m.secret.is_some(),
        account: m.account.clone(),
        last_error: m.last_error.clone(),
        checked_at: m.checked_at,
        default_query: integrations::default_query(kind, anonymous).map(str::to_string),
    }
}

pub async fn list(ctx: &Ctx<'_>) -> Result<Vec<Integration>, ApiError> {
    Ok(models(ctx.db, ctx.user_id).await?.iter().map(to_api).collect())
}

pub async fn models(db: &impl sea_orm::ConnectionTrait, user_id: i64) -> Result<Vec<integration::Model>, ApiError> {
    Ok(integration::Entity::find()
        .filter(integration::Column::UserId.eq(user_id))
        .order_by_asc(integration::Column::Id)
        .all(db)
        .await?)
}

pub async fn owned(ctx: &Ctx<'_>, id: i64) -> Result<integration::Model, ApiError> {
    integration::Entity::find_by_id(id)
        .one(ctx.db)
        .await?
        .filter(|i| i.user_id == ctx.user_id)
        .ok_or(ApiError::NotFound)
}

/// `https://Host/path/` → (`https://host/path`, `host`)
fn normalize_url(url: &str) -> Result<(String, String), ApiError> {
    let bad = || ApiError::BadRequest(format!("{url:?} is not a http(s) address"));
    let url = url.trim().trim_end_matches('/');
    let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") || url.chars().any(char::is_whitespace) || url.len() > 500 {
        return Err(bad());
    }
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if host.is_empty() || host.contains('@') || path.contains(['?', '#']) {
        return Err(bad());
    }
    let host = host.to_ascii_lowercase();
    Ok((format!("{scheme}://{host}{path}"), host))
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn validate_auth(auth: IntegrationAuth, username: &Option<String>, has_secret: bool) -> Result<(), ApiError> {
    match auth {
        IntegrationAuth::Basic if username.is_none() => {
            Err(ApiError::BadRequest("give the user name (for JIRA Cloud: the account's email)".into()))
        }
        IntegrationAuth::Basic | IntegrationAuth::Token if !has_secret => Err(ApiError::BadRequest("give the token".into())),
        _ => Ok(()),
    }
}

/// Where the API is, going by the web address.
fn default_api_url(kind: IntegrationKind, base_url: &str, host: &str) -> String {
    match kind {
        IntegrationKind::Github if host == "github.com" => "https://api.github.com".into(),
        IntegrationKind::Github => format!("{base_url}/api/v3"),
        IntegrationKind::Jira => base_url.into(),
    }
}

pub async fn create(ctx: &Ctx<'_>, ints: &Integrations, new: NewIntegration) -> Result<Integration, ApiError> {
    let (base_url, host) = match (&new.base_url, new.kind) {
        (Some(u), _) => normalize_url(u)?,
        (None, IntegrationKind::Github) => ("https://github.com".to_string(), "github.com".to_string()),
        (None, IntegrationKind::Jira) => return Err(ApiError::BadRequest("give the JIRA address".into())),
    };
    let api_url = match clean(new.api_url) {
        Some(u) => normalize_url(&u)?.0,
        None => default_api_url(new.kind, &base_url, &host),
    };
    let username = clean(new.username);
    let secret = clean(new.secret).filter(|_| new.auth != IntegrationAuth::None);
    validate_auth(new.auth, &username, secret.is_some())?;
    let existing = models(ctx.db, ctx.user_id).await?;
    if existing.len() >= MAX_INTEGRATIONS {
        return Err(ApiError::BadRequest("too many connections".into()));
    }
    if existing.iter().any(|i| i.kind == new.kind.as_str() && i.host == host) {
        return Err(ApiError::Conflict(format!("there is a connection for {host} already")));
    }
    let name = clean(new.name).unwrap_or_else(|| match new.kind {
        IntegrationKind::Github if host == "github.com" => "GitHub".into(),
        _ => host.clone(),
    });
    let m = integration::ActiveModel {
        user_id: Set(ctx.user_id),
        kind: Set(new.kind.as_str().into()),
        name: Set(name.chars().take(100).collect()),
        base_url: Set(base_url),
        host: Set(host),
        api_url: Set(api_url),
        auth: Set(new.auth.as_str().into()),
        username: Set(username),
        secret: Set(secret.map(|s| ints.secrets.encrypt(&s))),
        auth_failed: Set(false),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;
    Ok(to_api(&run_check(ctx, ints, m).await?))
}

pub async fn update(ctx: &Ctx<'_>, ints: &Integrations, id: i64, upd: UpdateIntegration) -> Result<Integration, ApiError> {
    let m = owned(ctx, id).await?;
    let auth = upd.auth.unwrap_or_else(|| m.auth.parse().unwrap_or_default());
    let username = match upd.username {
        Some(u) => clean(Some(u)),
        None => m.username.clone(),
    };
    let secret = match (auth, clean(upd.secret)) {
        (IntegrationAuth::None, _) => None,
        (_, Some(s)) => Some(ints.secrets.encrypt(&s)),
        (_, None) => m.secret.clone(),
    };
    validate_auth(auth, &username, secret.is_some())?;
    let api_url = match upd.api_url.map(|u| u.trim().to_string()) {
        Some(u) if u.is_empty() => Some(default_api_url(m.kind.parse().unwrap_or_default(), &m.base_url, &m.host)),
        Some(u) => Some(normalize_url(&u)?.0),
        None => None,
    };
    let mut am = m.into_active_model();
    if let Some(u) = api_url {
        am.api_url = Set(u);
    }
    if let Some(name) = clean(upd.name) {
        am.name = Set(name.chars().take(100).collect());
    }
    am.auth = Set(auth.as_str().into());
    am.username = Set(username);
    am.secret = Set(secret);
    am.auth_failed = Set(false);
    let m = am.update(ctx.db).await?;
    Ok(to_api(&run_check(ctx, ints, m).await?))
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    owned(ctx, id).await?;
    integration::Entity::delete_by_id(id).exec(ctx.db).await?;
    Ok(())
}

pub async fn check(ctx: &Ctx<'_>, ints: &Integrations, id: i64) -> Result<Integration, ApiError> {
    let m = owned(ctx, id).await?;
    Ok(to_api(&run_check(ctx, ints, m).await?))
}

/// Ask the system who the connection is; remember the answer or the error.
async fn run_check(ctx: &Ctx<'_>, ints: &Integrations, m: integration::Model) -> Result<integration::Model, ApiError> {
    let result = match ints.connect(&m) {
        Ok(c) => c.check().await,
        Err(e) => Err(e),
    };
    let mut am = m.into_active_model();
    am.checked_at = Set(Some(OffsetDateTime::now_utc()));
    match result {
        Ok(account) => {
            am.account = Set(Some(account));
            am.last_error = Set(None);
            am.auth_failed = Set(false);
        }
        Err(e) => {
            am.last_error = Set(Some(e.to_string()));
            am.auth_failed = Set(matches!(e, FetchError::Auth(_)));
        }
    }
    Ok(am.update(ctx.db).await?)
}

/// The URLs the user's cards reference, with the desk of (one of) the cards.
async fn referenced(ctx: &Ctx<'_>, urls: &[String]) -> Result<HashMap<String, DeskName>, ApiError> {
    let desks: HashMap<i64, String> = desk::Entity::find()
        .filter(desk::Column::UserId.eq(ctx.user_id))
        .all(ctx.db)
        .await?
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();
    let found = reference::Entity::find()
        .filter(reference::Column::Url.is_in(urls.iter().cloned()))
        .find_also_related(node::Entity)
        .all(ctx.db)
        .await?;
    Ok(found
        .into_iter()
        .filter_map(|(r, n)| {
            let n = n?;
            let name = desks.get(&n.desk_id)?;
            Some((r.url, DeskName { id: n.desk_id, name: name.clone() }))
        })
        .collect())
}

fn import_item(item: Item, on_desk: Option<DeskName>) -> ImportItem {
    ImportItem {
        url: item.url,
        key: item.key,
        title: item.title,
        state: item.state,
        status: item.status,
        kind: item.node_kind,
        assignee: item.assignee,
        on_desk,
    }
}

pub async fn search(ctx: &Ctx<'_>, ints: &Integrations, id: i64, query: &str) -> Result<Vec<ImportItem>, ApiError> {
    let m = owned(ctx, id).await?;
    let query = query.trim();
    if query.is_empty() || query.len() > 1000 {
        return Err(ApiError::BadRequest("give a search query".into()));
    }
    let conn = ints.connect(&m).map_err(|e| ApiError::BadRequest(e.to_string()))?;
    let items = conn.search(query).await.map_err(|e| ApiError::BadRequest(format!("{}: {e}", m.name)))?;
    let urls: Vec<String> = items.iter().map(|i| i.url.clone()).collect();
    let mut on = referenced(ctx, &urls).await?;
    Ok(items
        .into_iter()
        .map(|i| {
            let d = on.remove(&i.url);
            import_item(i, d)
        })
        .collect())
}

/// One card per link, each with its reference; links that a card of the user
/// references already are skipped.
pub async fn import(ctx: &Ctx<'_>, ints: &Integrations, desk_id: i64, req: ImportRequest) -> Result<Imported, ApiError> {
    desks::owned(ctx, desk_id).await?;
    if req.urls.len() > MAX_IMPORT {
        return Err(ApiError::BadRequest(format!("at most {MAX_IMPORT} at a time")));
    }
    let integrations = models(ctx.db, ctx.user_id).await?;
    let mut parsed = vec![];
    for url in &req.urls {
        let p = ref_sync::parse_ref(&integrations, url).map_err(ApiError::BadRequest)?;
        if !p.kind.is_remote() {
            return Err(ApiError::BadRequest(format!("{url} is not a GitHub or JIRA issue")));
        }
        parsed.push(p);
    }
    let urls: Vec<String> = parsed.iter().map(|p| p.url.clone()).collect();
    let existing = referenced(ctx, &urls).await?;

    let mut created: Vec<String> = vec![];
    let mut out = Imported::default();
    for p in parsed.into_iter().filter(|p| !existing.contains_key(&p.url)) {
        let host = ref_sync::host_of(&p.url);
        let m = ref_sync::integration_for(&integrations, p.kind, &host)
            .ok_or_else(|| ApiError::BadRequest(format!("no connection for {host}")))?;
        let conn = ints.connect(m).map_err(|e| ApiError::BadRequest(e.to_string()))?;
        let item = conn.fetch(p.kind, &p.url).await.map_err(|e| ApiError::BadRequest(format!("{}: {e}", p.key)))?;
        if existing.contains_key(&item.url) || created.contains(&item.url) {
            continue;
        }
        let i = created.len();
        let (col, row) = ((i % 4) as f64, (i / 4) as f64);
        let title = match item.ref_kind {
            RefKind::Jira => format!("{}: {}", item.key, item.title),
            _ => format!("#{} {}", item.key.rsplit('#').next().unwrap_or_default(), item.title),
        };
        let n = nodes::create(
            ctx,
            desk_id,
            NewNode {
                kind: item.node_kind,
                title: title.chars().take(200).collect(),
                status: match item.status {
                    RefStatus::Open => NodeStatus::Todo,
                    RefStatus::Active => NodeStatus::Doing,
                    RefStatus::Closed => NodeStatus::Done,
                },
                x: req.x + col * (DEFAULT_NODE_W + 40.0),
                y: req.y + row * (DEFAULT_NODE_H + 40.0),
                ..Default::default()
            },
        )
        .await?;
        let r = reference::ActiveModel {
            node_id: Set(n.id),
            kind: Set(item.ref_kind.as_str().into()),
            key: Set(item.key.clone()),
            url: Set(item.url.clone()),
            created_at: Set(OffsetDateTime::now_utc()),
            ..Default::default()
        };
        let r = super::refs::to_api(ref_sync::apply(r, Ok(&item)).insert(ctx.db).await?, desk_id)?;
        ctx.publish(Change::Ref(r.clone()));
        created.push(item.url);
        out.nodes.push(n);
        out.refs.push(r);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(
            normalize_url(" HTTPS://Issues.Example.com/jira/ ").unwrap(),
            ("https://issues.example.com/jira".into(), "issues.example.com".into())
        );
        assert!(normalize_url("ftp://x").is_err());
        assert!(normalize_url("https://u@x").is_err());
        assert!(normalize_url("https://x/?a").is_err());
    }
}
