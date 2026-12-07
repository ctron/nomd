//! Coding-assistant sessions, as reported by hooks, the CLI and MCP.

use super::{Ctx, machines};
use crate::error::ApiError;
use time::{OffsetDateTime, UtcOffset};
use nomd_common::api::{
    APPROVAL_NEEDED, Change, NodeKind, Session, SessionReport, SessionState, Todo, UpdateSession,
};
use nomd_entity::{agent_session, machine, node, session_event, session_todo};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, TransactionTrait,
    sea_query::{Expr, ExprTrait},
};
use nomd_common::text::{MAX_ACTIVITY, MAX_MESSAGE, MAX_PROMPT, MAX_RECAP, MAX_SUMMARY, clip};
use std::{cmp::min, collections::HashMap};

const MAX_TODOS: usize = 200;
const MAX_EVENTS: u64 = 200;

fn clip_opt(s: Option<String>, max: usize) -> Option<String> {
    s.map(|s| clip(&s, max)).filter(|s| !s.is_empty())
}

/// A title derived from the first line of a prompt.
fn title_from_prompt(prompt: &str) -> Option<String> {
    let line = prompt.lines().find(|l| !l.trim().is_empty())?;
    Some(clip(line, 80))
}

fn valid_agent(agent: &str) -> Result<String, ApiError> {
    let a = agent.trim().to_ascii_lowercase();
    if a.is_empty()
        || a.len() > 32
        || !a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(ApiError::BadRequest("invalid agent name".into()));
    }
    Ok(a)
}

async fn todos_of(db: &impl ConnectionTrait, ids: &[i64]) -> Result<HashMap<i64, Vec<Todo>>, ApiError> {
    let rows = session_todo::Entity::find()
        .filter(session_todo::Column::SessionId.is_in(ids.iter().copied()))
        .order_by_asc(session_todo::Column::SessionId)
        .order_by_asc(session_todo::Column::Ord)
        .all(db)
        .await?;
    let mut map: HashMap<i64, Vec<Todo>> = HashMap::new();
    for t in rows {
        map.entry(t.session_id).or_default().push(Todo {
            content: t.content,
            status: t.status.parse().unwrap_or_default(),
        });
    }
    Ok(map)
}

fn to_api(s: agent_session::Model, machine: String, todos: Vec<Todo>) -> Session {
    Session {
        id: s.id,
        machine_id: s.machine_id,
        machine,
        agent: s.agent,
        external_id: s.external_id,
        cwd: s.cwd,
        git_repo: s.git_repo,
        git_branch: s.git_branch,
        title: s.title,
        summary: s.summary,
        summary_at: s.summary_at,
        last_prompt: s.last_prompt,
        activity: s.activity,
        state: s.state.parse().unwrap_or_default(),
        resume_cmd: s.resume_cmd,
        started_at: s.started_at,
        last_activity_at: s.last_activity_at,
        todos,
        recap: s.recap,
        recap_at: s.recap_at,
        last_message: s.last_message,
        last_message_at: s.last_message_at,
        seen_at: s.seen_at,
        version: s.version,
    }
}

async fn load(db: &impl ConnectionTrait, rows: Vec<(agent_session::Model, Option<machine::Model>)>) -> Result<Vec<Session>, ApiError> {
    let ids: Vec<i64> = rows.iter().map(|(s, _)| s.id).collect();
    let mut todos = todos_of(db, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|(s, m)| {
            let t = todos.remove(&s.id).unwrap_or_default();
            to_api(s, m.map(|m| m.name).unwrap_or_default(), t)
        })
        .collect())
}

pub async fn list(ctx: &Ctx<'_>) -> Result<Vec<Session>, ApiError> {
    let rows = agent_session::Entity::find()
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .find_also_related(machine::Entity)
        .order_by_desc(agent_session::Column::LastActivityAt)
        .all(ctx.db)
        .await?;
    load(ctx.db, rows).await
}

pub async fn get(ctx: &Ctx<'_>, id: i64) -> Result<Session, ApiError> {
    let row = agent_session::Entity::find_by_id(id)
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .find_also_related(machine::Entity)
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(load(ctx.db, vec![row]).await?.remove(0))
}

/// Apply a report from an agent running on `machine_id`.
pub async fn report(ctx: &Ctx<'_>, machine_id: i64, mut r: SessionReport) -> Result<Session, ApiError> {
    let agent = valid_agent(&r.agent)?;
    let external_id = r.external_id.trim();
    if external_id.is_empty() || external_id.len() > 200 {
        return Err(ApiError::BadRequest("invalid session id".into()));
    }
    if r.todos.as_ref().is_some_and(|t| t.len() > MAX_TODOS) {
        return Err(ApiError::BadRequest("too many todos".into()));
    }

    let start_token = r.start_token.take();
    let prompt_hash = r.prompt_hash.take();
    let now = OffsetDateTime::now_utc();
    let at = min(r.at.unwrap_or(now), now).to_offset(UtcOffset::UTC);
    let prompt = clip_opt(r.prompt, MAX_PROMPT);
    let txn = ctx.db.begin().await?;

    let existing = agent_session::Entity::find()
        .filter(agent_session::Column::MachineId.eq(machine_id))
        .filter(agent_session::Column::Agent.eq(&agent))
        .filter(agent_session::Column::ExternalId.eq(external_id))
        .one(&txn)
        .await?;

    // a report delivered late (from the offline queue) must not override newer state
    let newer = existing.as_ref().is_none_or(|s| at >= s.last_activity_at);

    if r.event.as_deref() == Some("tool_finished") && let Some(s) = &existing {
        if s.user_id != ctx.user_id {
            return Err(ApiError::NotFound);
        }
        // shortcut: the hooks lack a shared approval ID, correlate completions when one is available
        if newer && s.state == SessionState::Waiting.as_str() && s.activity.as_deref() == Some(APPROVAL_NEEDED) {
            r.state = Some(SessionState::Active);
        } else {
            let id = s.id;
            txn.rollback().await?;
            return get(ctx, id).await;
        }
    }

    let mut am = match &existing {
        Some(s) => {
            if s.user_id != ctx.user_id {
                return Err(ApiError::NotFound);
            }
            let mut am: agent_session::ActiveModel = s.clone().into();
            am.version = Set(s.version + 1);
            am
        }
        None => agent_session::ActiveModel {
            user_id: Set(ctx.user_id),
            machine_id: Set(machine_id),
            agent: Set(agent),
            external_id: Set(external_id.to_string()),
            state: Set(SessionState::Active.as_str().into()),
            started_at: Set(at),
            last_activity_at: Set(at),
            version: Set(1),
            ..Default::default()
        },
    };

    let current_title = existing.as_ref().and_then(|s| s.title.clone());
    // recaps carry their own time: keep the newest, whatever order they arrive in
    if let Some(recap) = clip_opt(r.recap, MAX_RECAP) {
        let recap_at = min(r.recap_at.unwrap_or(at), now).to_offset(UtcOffset::UTC);
        let current = existing.as_ref().and_then(|s| s.recap_at);
        if current.is_none_or(|c| recap_at > c) {
            am.recap = Set(Some(recap));
            am.recap_at = Set(Some(recap_at));
        }
    }
    if let Some(summary) = clip_opt(r.summary, MAX_SUMMARY)
        && existing.as_ref().and_then(|s| s.summary_at).is_none_or(|t| at >= t)
    {
        am.summary = Set(Some(summary));
        am.summary_at = Set(Some(at));
    }
    if let Some(v) = clip_opt(r.cwd, 1000) {
        am.cwd = Set(Some(v));
    }
    if let Some(v) = clip_opt(r.git_repo, 500) {
        am.git_repo = Set(Some(v));
    }
    if let Some(v) = clip_opt(r.git_branch, 200) {
        am.git_branch = Set(Some(v));
    }
    if let Some(v) = clip_opt(r.resume_cmd, 1000) {
        am.resume_cmd = Set(Some(v));
    }
    if let Some(v) = clip_opt(r.title, 200) {
        am.title = Set(Some(v));
    } else if current_title.is_none()
        && let Some(t) = prompt.as_deref().and_then(title_from_prompt)
    {
        am.title = Set(Some(t));
    }
    if newer {
        let activity = clip_opt(r.activity, MAX_ACTIVITY).or_else(|| {
            if matches!(r.state, Some(SessionState::Waiting | SessionState::FollowUp)) {
                clip_opt(r.last_message.clone(), MAX_ACTIVITY)
            } else {
                None
            }
        });
        if let Some(state) = r.state {
            am.state = Set(state.as_str().into());
        }
        if activity.is_some() || r.state.is_some() {
            am.activity = Set(activity);
        }
        if prompt.is_some() {
            am.last_prompt = Set(prompt.clone());
        }
        let message_at = min(r.last_message_at.unwrap_or(at), at).to_offset(UtcOffset::UTC);
        if let Some(m) = clip_opt(r.last_message, MAX_MESSAGE)
            && existing.as_ref().and_then(|s| s.last_message_at).is_none_or(|t| message_at >= t)
        {
            am.last_message = Set(Some(m));
            am.last_message_at = Set(Some(message_at));
        }
        am.last_activity_at = Set(at);
    }

    let s = match existing {
        Some(_) => am.update(&txn).await?,
        None => am.insert(&txn).await?,
    };

    if newer && let Some(todos) = r.todos {
        session_todo::Entity::delete_many()
            .filter(session_todo::Column::SessionId.eq(s.id))
            .exec(&txn)
            .await?;
        if !todos.is_empty() {
            session_todo::Entity::insert_many(todos.into_iter().enumerate().map(|(i, t)| {
                session_todo::ActiveModel {
                    session_id: Set(s.id),
                    ord: Set(i as i32),
                    content: Set(clip(&t.content, 1000)),
                    status: Set(t.status.as_str().into()),
                    ..Default::default()
                }
            }))
            .exec(&txn)
            .await?;
        }
    }

    if let Some(kind) = r.event.filter(|kind| kind != "tool_finished") {
        session_event::ActiveModel {
            session_id: Set(s.id),
            ts: Set(at),
            kind: Set(clip(&kind, 64)),
            detail: Set(prompt),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        prune_events(&txn, s.id).await?;
    }
    txn.commit().await?;
    machines::touch(ctx.db, machine_id).await?;

    // a session started for a card (`nomd start`) takes the card
    super::starts::claim(ctx, machine_id, &s, start_token.as_deref(), prompt_hash.as_deref()).await?;

    let session = get(ctx, s.id).await?;
    ctx.publish(Change::Session(Box::new(session.clone())));
    Ok(session)
}

async fn prune_events(db: &impl ConnectionTrait, session_id: i64) -> Result<(), ApiError> {
    let keep_from: Option<i64> = session_event::Entity::find()
        .filter(session_event::Column::SessionId.eq(session_id))
        .order_by_desc(session_event::Column::Id)
        .offset(MAX_EVENTS)
        .limit(1)
        .select_only()
        .column(session_event::Column::Id)
        .into_tuple()
        .one(db)
        .await?;
    if let Some(id) = keep_from {
        session_event::Entity::delete_many()
            .filter(session_event::Column::SessionId.eq(session_id))
            .filter(session_event::Column::Id.lte(id))
            .exec(db)
            .await?;
    }
    Ok(())
}

pub async fn update(ctx: &Ctx<'_>, id: i64, upd: UpdateSession) -> Result<Session, ApiError> {
    let s = agent_session::Entity::find_by_id(id)
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let version = s.version;
    let mut am: agent_session::ActiveModel = s.into();
    if let Some(t) = upd.title {
        am.title = Set(clip_opt(Some(t), 200));
    }
    if let Some(state) = upd.state {
        am.state = Set(state.as_str().into());
        am.activity = Set(None);
    }
    if let Some(summary) = upd.summary {
        am.summary = Set(clip_opt(Some(summary), MAX_SUMMARY));
        am.summary_at = Set(Some(OffsetDateTime::now_utc()));
    }
    if let Some(seen) = upd.seen {
        am.seen_at = Set(seen.then(OffsetDateTime::now_utc));
    }
    am.version = Set(version + 1);
    am.update(ctx.db).await?;
    let session = get(ctx, id).await?;
    ctx.publish(Change::Session(Box::new(session.clone())));
    Ok(session)
}

/// Mark a session as seen (it was placed on a desk), unless it already is.
pub async fn mark_seen(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let Some(s) = agent_session::Entity::find_by_id(id)
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
    else {
        return Ok(());
    };
    if s.seen_at.is_some() {
        return Ok(());
    }
    let version = s.version;
    let mut am: agent_session::ActiveModel = s.into();
    am.seen_at = Set(Some(OffsetDateTime::now_utc()));
    am.version = Set(version + 1);
    am.update(ctx.db).await?;
    ctx.publish(Change::Session(Box::new(get(ctx, id).await?)));
    Ok(())
}

/// Back into the session inbox, if no card shows the session anymore.
pub async fn unsee_if_unplaced(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let placed = node::Entity::find().filter(node::Column::SessionId.eq(id)).one(ctx.db).await?.is_some();
    let Some(s) = agent_session::Entity::find_by_id(id)
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
    else {
        return Ok(());
    };
    if placed || s.seen_at.is_none() {
        return Ok(());
    }
    let version = s.version;
    let mut am: agent_session::ActiveModel = s.into();
    am.seen_at = Set(None);
    am.version = Set(version + 1);
    am.update(ctx.db).await?;
    ctx.publish(Change::Session(Box::new(get(ctx, id).await?)));
    Ok(())
}

/// Delete a session; cards made from it become plain tasks, other cards
/// showing it keep their kind.
pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    agent_session::Entity::find_by_id(id)
        .filter(agent_session::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let linked: Vec<i64> = node::Entity::find()
        .filter(node::Column::SessionId.eq(id))
        .select_only()
        .column(node::Column::Id)
        .into_tuple()
        .all(ctx.db)
        .await?;
    // cards made from the session become tasks, the others keep their kind
    node::Entity::update_many()
        .col_expr(node::Column::Kind, Expr::value(NodeKind::Task.as_str()))
        .filter(node::Column::SessionId.eq(id))
        .filter(node::Column::Kind.eq(NodeKind::Session.as_str()))
        .exec(ctx.db)
        .await?;
    node::Entity::update_many()
        .col_expr(node::Column::SessionId, Expr::value(None::<i64>))
        .col_expr(node::Column::Version, Expr::col(node::Column::Version).add(1))
        .filter(node::Column::SessionId.eq(id))
        .exec(ctx.db)
        .await?;
    agent_session::Entity::delete_by_id(id).exec(ctx.db).await?;
    for node_id in linked {
        let n = super::nodes::get(ctx, node_id).await?;
        ctx.publish(Change::Node(n));
    }
    ctx.publish(Change::SessionDeleted { id });
    Ok(())
}
