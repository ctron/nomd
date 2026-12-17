//! Fetching the state of referenced GitHub issues/PRs and JIRA issues: when a
//! reference is added, on request, and in the background.

use super::{Ctx, integrations as service_integrations, nodes, refs};
use crate::AppState;
use crate::error::ApiError;
use crate::integrations::{FetchError, Item, github};
use actix_web::web;
use nomd_common::api::{Change, CiStatus, IntegrationKind, NodeStatus, Ref, RefKind};
use nomd_common::refs::ParsedRef;
use nomd_entity::{desk, integration, node, reference};
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, QuerySelect, Set};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use time::OffsetDateTime;

/// References of done cards are refreshed this often.
const DONE_REFRESH: time::Duration = time::Duration::days(1);
/// Open PRs whose CI is still running are refreshed this often (or the
/// refresh interval, if shorter).
const CI_PENDING_REFRESH: time::Duration = time::Duration::minutes(1);
/// At most this many references per background round.
const BATCH: u64 = 200;

pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase()
}

fn integration_kind(kind: RefKind) -> Option<IntegrationKind> {
    match kind {
        RefKind::GithubIssue | RefKind::GithubPr => Some(IntegrationKind::Github),
        RefKind::Jira => Some(IntegrationKind::Jira),
        RefKind::Url | RefKind::Card => None,
    }
}

/// The user's connection for a reference: same kind, same host.
pub fn integration_for<'a>(all: &'a [integration::Model], kind: RefKind, host: &str) -> Option<&'a integration::Model> {
    let kind = integration_kind(kind)?;
    all.iter().find(|i| i.kind == kind.as_str() && i.host == host)
}

/// Parse a reference; a link to an issue/PR on a GitHub Enterprise host the
/// user has a connection for is a GitHub reference too.
pub fn parse_ref(all: &[integration::Model], input: &str) -> Result<ParsedRef, String> {
    let p = nomd_common::refs::parse(input)?;
    if p.kind != RefKind::Url {
        return Ok(p);
    }
    let host = host_of(&p.url);
    let ghe = all.iter().any(|i| i.kind == IntegrationKind::Github.as_str() && i.host == host);
    match github::parse_url(&p.url) {
        Some((owner, repo, n)) if ghe => {
            let pull = p.url.contains("/pull/");
            let scheme = p.url.split_once("://").map_or("https", |(s, _)| s);
            Ok(ParsedRef {
                kind: if pull { RefKind::GithubPr } else { RefKind::GithubIssue },
                key: format!("{owner}/{repo}#{n}"),
                url: format!("{scheme}://{host}/{owner}/{repo}/{}/{n}", if pull { "pull" } else { "issues" }),
            })
        }
        _ => Ok(p),
    }
}

/// Put a fetch result into a reference. On errors what was fetched before stays.
pub fn apply(mut am: reference::ActiveModel, result: Result<&Item, String>) -> reference::ActiveModel {
    match result {
        Ok(item) => {
            am.kind = Set(item.ref_kind.as_str().into());
            am.key = Set(item.key.clone());
            am.url = Set(item.url.clone());
            am.title = Set(Some(item.title.chars().take(300).collect()));
            am.state = Set(Some(item.state.chars().take(60).collect()));
            am.status = Set(Some(item.status.as_str().into()));
            am.assignee = Set(item.assignee.clone());
            am.ci = Set(item.ci.map(|c| c.as_str().into()));
            am.fetch_error = Set(None);
        }
        Err(e) => am.fetch_error = Set(Some(e.chars().take(300).collect())),
    }
    am.fetched_at = Set(Some(OffsetDateTime::now_utc()));
    am
}

/// Fetch the given references of a user (with the desk each is on) and
/// publish the changes.
pub async fn refresh(state: &AppState, user_id: i64, list: Vec<(reference::Model, i64)>) -> Result<Vec<Ref>, ApiError> {
    let ctx = Ctx { db: &state.db, bus: &state.bus, user_id, origin: None };
    let all = service_integrations::models(&state.db, user_id).await?;
    let mut refused: HashSet<i64> = all.iter().filter(|i| i.auth_failed).map(|i| i.id).collect();
    let mut out = vec![];
    for (r, desk_id) in list {
        let Ok(kind) = r.kind.parse::<RefKind>() else { continue };
        if !kind.is_remote() {
            continue;
        }
        let host = host_of(&r.url);
        let Some(i) = integration_for(&all, kind, &host) else {
            // no connection for that host: nothing to show, nothing to complain about
            // (adding one fetches all of the user's references)
            let mut am = r.into_active_model();
            am.fetch_error = Set(None);
            am.fetched_at = Set(Some(OffsetDateTime::now_utc()));
            out.push(refs::to_api(am.update(&state.db).await?, desk_id)?);
            continue;
        };
        let result = if refused.contains(&i.id) {
            Err(format!("connection “{}”: credentials refused, check it in Settings", i.name))
        } else {
            match state.integrations.connect(i) {
                Err(e) => Err(e.to_string()),
                Ok(conn) => match conn.fetch(kind, &r.url).await {
                    Ok(item) => Ok(item),
                    Err(e) => {
                        if let FetchError::Auth(_) = e {
                            refused.insert(i.id);
                            let mut am = i.clone().into_active_model();
                            am.auth_failed = Set(true);
                            am.last_error = Set(Some(e.to_string()));
                            am.update(&state.db).await?;
                        }
                        Err(e.to_string())
                    }
                },
            }
        };
        // the same URL twice on a card (e.g. an issue that turned out to be a PR) is not stored
        let duplicate = match &result {
            Ok(item) if item.url != r.url => reference::Entity::find()
                .filter(reference::Column::NodeId.eq(r.node_id))
                .filter(reference::Column::Url.eq(&item.url))
                .one(&state.db)
                .await?
                .is_some(),
            _ => false,
        };
        let before = r.clone();
        let am = apply(r.into_active_model(), if duplicate { Err("listed twice".into()) } else { result.as_ref().map_err(Clone::clone) });
        let updated = am.update(&state.db).await?;
        let changed = (updated.title.as_ref(), updated.state.as_ref(), updated.status.as_ref(), updated.assignee.as_ref(), updated.ci.as_ref(), updated.fetch_error.as_ref(), &updated.kind)
            != (before.title.as_ref(), before.state.as_ref(), before.status.as_ref(), before.assignee.as_ref(), before.ci.as_ref(), before.fetch_error.as_ref(), &before.kind);
        let api = refs::to_api(updated, desk_id)?;
        if changed {
            ctx.publish(Change::Ref(api.clone()));
        }
        out.push(api);
    }
    Ok(out)
}

/// The GitHub/JIRA references of a card, fetched now.
pub async fn refresh_node(state: &AppState, ctx: &Ctx<'_>, node_id: i64) -> Result<Vec<Ref>, ApiError> {
    let n = nodes::owned(ctx, node_id).await?;
    let list = reference::Entity::find()
        .filter(reference::Column::NodeId.eq(node_id))
        .order_by_asc(reference::Column::Id)
        .all(&state.db)
        .await?
        .into_iter()
        .map(|r| (r, n.desk_id))
        .collect();
    refresh(state, ctx.user_id, list).await
}

/// All GitHub/JIRA references on the user's cards (e.g. after a connection changed).
async fn user_refs(state: &AppState, user_id: i64) -> Result<Vec<(reference::Model, i64)>, ApiError> {
    let desks: Vec<i64> = desk::Entity::find()
        .filter(desk::Column::UserId.eq(user_id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|d| d.id)
        .collect();
    Ok(reference::Entity::find()
        .filter(reference::Column::Kind.is_in(remote_kinds()))
        .find_also_related(node::Entity)
        .filter(node::Column::DeskId.is_in(desks))
        .all(&state.db)
        .await?
        .into_iter()
        .filter_map(|(r, n)| Some((r, n?.desk_id)))
        .collect())
}

fn remote_kinds() -> Vec<&'static str> {
    RefKind::ALL.iter().filter(|k| k.is_remote()).map(|k| k.as_str()).collect()
}

/// Fetch in the background: the given references, or (`None`) all of the user's.
pub fn spawn(state: web::Data<AppState>, user_id: i64, ids: Option<Vec<i64>>) {
    tokio::spawn(async move {
        let list = match ids {
            Some(ids) => reference::Entity::find()
                .filter(reference::Column::Id.is_in(ids))
                .find_also_related(node::Entity)
                .all(&state.db)
                .await
                .map(|l| l.into_iter().filter_map(|(r, n)| Some((r, n?.desk_id))).collect())
                .map_err(ApiError::from),
            None => user_refs(&state, user_id).await,
        };
        if let Err(e) = async { refresh(&state, user_id, list?).await }.await {
            tracing::warn!("refreshing references: {e:#}");
        }
    });
}

/// References not fetched for a while: of open cards after the refresh
/// interval (PRs with CI running or in the merge queue after a minute), of done cards after a day.
/// Returns how many were fetched.
pub async fn refresh_stale(state: &AppState, now: OffsetDateTime) -> Result<usize, ApiError> {
    let interval = time::Duration::try_from(state.integrations.refresh).unwrap_or(time::Duration::minutes(15));
    let open_before = now - interval;
    let pending_before = now - interval.min(CI_PENDING_REFRESH);
    let stale = reference::Entity::find()
        .filter(reference::Column::Kind.is_in(remote_kinds()))
        .filter(
            Condition::any()
                .add(reference::Column::FetchedAt.is_null())
                .add(reference::Column::FetchedAt.lt(open_before))
                .add(
                    Condition::all()
                        .add(reference::Column::Ci.is_in([CiStatus::Pending.as_str(), CiStatus::MergeQueued.as_str()]))
                        .add(reference::Column::FetchedAt.lt(pending_before)),
                ),
        )
        .find_also_related(node::Entity)
        .limit(BATCH)
        .all(&state.db)
        .await?;
    let done = NodeStatus::Done.as_str();
    let stale: Vec<(reference::Model, node::Model)> = stale
        .into_iter()
        .filter_map(|(r, n)| Some((r, n?)))
        .filter(|(r, n)| n.status != done || r.fetched_at.is_none_or(|t| t < now - DONE_REFRESH))
        .collect();
    if stale.is_empty() {
        return Ok(0);
    }
    let desk_ids: HashSet<i64> = stale.iter().map(|(_, n)| n.desk_id).collect();
    let owners: HashMap<i64, i64> = desk::Entity::find()
        .filter(desk::Column::Id.is_in(desk_ids))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|d| (d.id, d.user_id))
        .collect();
    let mut by_user: HashMap<i64, Vec<(reference::Model, i64)>> = HashMap::new();
    for (r, n) in stale {
        if let Some(user) = owners.get(&n.desk_id) {
            by_user.entry(*user).or_default().push((r, n.desk_id));
        }
    }
    let mut count = 0;
    for (user, list) in by_user {
        count += refresh(state, user, list).await?.len();
    }
    Ok(count)
}

/// Refresh stale references every minute (or the refresh interval, if shorter).
pub fn start_loop(state: web::Data<AppState>) {
    let every = state.integrations.refresh.min(Duration::from_secs(60)).max(Duration::from_secs(1));
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            match refresh_stale(&state, OffsetDateTime::now_utc()).await {
                Ok(0) => {}
                Ok(n) => tracing::debug!(n, "refreshed references"),
                Err(e) => tracing::warn!("refreshing references: {e:#}"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn integration(kind: &str, host: &str) -> integration::Model {
        integration::Model {
            id: 1,
            user_id: 1,
            kind: kind.into(),
            name: host.into(),
            base_url: format!("https://{host}"),
            host: host.into(),
            api_url: format!("https://{host}/api/v3"),
            auth: "none".into(),
            username: None,
            secret: None,
            account: None,
            last_error: None,
            auth_failed: false,
            checked_at: None,
            created_at: OffsetDateTime::now_utc(),
        }
    }

    #[test]
    fn enterprise_links() {
        let all = [integration("github", "ghe.example.com")];
        let p = parse_ref(&all, "https://GHE.example.com/o/r/pull/4/files").unwrap();
        assert_eq!((p.kind, p.key.as_str(), p.url.as_str()), (RefKind::GithubPr, "o/r#4", "https://ghe.example.com/o/r/pull/4"));
        // without a connection for that host: a plain link
        assert_eq!(parse_ref(&[], "https://ghe.example.com/o/r/pull/4").unwrap().kind, RefKind::Url);
        assert_eq!(parse_ref(&all, "https://ghe.example.com/o").unwrap().kind, RefKind::Url);
        assert_eq!(host_of("https://Acme.atlassian.net/browse/A-1"), "acme.atlassian.net");
        assert!(integration_for(&all, RefKind::GithubIssue, "ghe.example.com").is_some());
        assert!(integration_for(&all, RefKind::Jira, "ghe.example.com").is_none());
    }
}
