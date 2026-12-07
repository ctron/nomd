//! Starting an agent session for a card (`nomd start`): the session that
//! reports with the preset session id, the start token, or (from the same
//! machine, soon after) the start's first prompt takes the card.

use super::{Ctx, desks, nodes, sessions};
use crate::error::ApiError;
use time::{Duration, OffsetDateTime};
use nomd_common::{
    api::{Change, EdgeKind, NewStart, NodeStatus, StartTicket},
    start::{self, Dependency},
};
use nomd_entity::{agent_session, card_start, edge, node};
use rand::RngCore;
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, EntityTrait, QueryFilter, Set};

/// How long a start waits for its session before another one is allowed.
const PENDING: i64 = 120;
/// How long a start can be recognized by its first prompt (the agent submits
/// it right away, but may ask to log in or trust a folder first).
const BY_PROMPT: i64 = 600;

fn ago(secs: i64) -> String {
    if secs < 60 {
        "just now".into()
    } else if secs < 3600 {
        format!("{} min ago", secs / 60)
    } else if secs < 86_400 {
        format!("{} h ago", secs / 3600)
    } else {
        format!("{} days ago", secs / 86_400)
    }
}

fn valid_session_id(id: &str) -> bool {
    id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

pub async fn create(ctx: &Ctx<'_>, machine_id: i64, node_id: i64, new: NewStart) -> Result<StartTicket, ApiError> {
    let card = nodes::owned(ctx, node_id).await?;
    if card.target_desk_id.is_some() {
        return Err(ApiError::BadRequest("a desk link cannot be started".into()));
    }
    if new.session_id.as_deref().is_some_and(|s| !valid_session_id(s)) {
        return Err(ApiError::BadRequest("the session id must be a UUID".into()));
    }
    let now = OffsetDateTime::now_utc();
    if !new.force {
        if let Some(sid) = card.session_id {
            let s = sessions::get(ctx, sid).await?;
            return Err(ApiError::Conflict(format!(
                "card #{node_id} already has a session: {} on {}, {}, last active {}. \
                 Resume it with `nomd resume {sid}`, or start a new one with --force.",
                s.agent,
                s.machine,
                s.state,
                ago((now - s.last_activity_at).whole_seconds()),
            )));
        }
        let pending = card_start::Entity::find()
            .filter(card_start::Column::NodeId.eq(node_id))
            .filter(card_start::Column::CreatedAt.gt(now - Duration::seconds(PENDING)))
            .one(ctx.db)
            .await?;
        if let Some(p) = pending {
            return Err(ApiError::Conflict(format!(
                "a session for card #{node_id} was started {} and has not reported yet; \
                 if it did not come up, start again with --force.",
                ago((now - p.created_at).whole_seconds()),
            )));
        }
    }

    let prompt = prompt(ctx, &card).await?;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    card_start::Entity::delete_many()
        .filter(card_start::Column::NodeId.eq(node_id))
        .exec(ctx.db)
        .await?;
    card_start::ActiveModel {
        node_id: Set(node_id),
        machine_id: Set(machine_id),
        agent: Set(new.agent.as_str().into()),
        external_id: Set(new.session_id),
        token: Set(token.clone()),
        prompt_hash: Set(Some(start::prompt_hash(&prompt))),
        force: Set(new.force),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;

    // work starts: todo/blocked -> doing
    let mut card = card;
    if matches!(card.status.parse(), Ok(NodeStatus::Todo | NodeStatus::Blocked)) {
        let version = card.version;
        let mut am: node::ActiveModel = card.into();
        am.status = Set(NodeStatus::Doing.as_str().into());
        am.version = Set(version + 1);
        am.updated_at = Set(now);
        card = am.update(ctx.db).await?;
        ctx.publish(Change::Node(nodes::to_api(card.clone())?));
    }

    Ok(StartTicket { token, prompt })
}

/// The first prompt: the card, its references, and what it depends on.
async fn prompt(ctx: &Ctx<'_>, card: &node::Model) -> Result<String, ApiError> {
    let desk = desks::owned(ctx, card.desk_id).await?;
    let refs = super::refs::of_node(ctx.db, card.id, card.desk_id).await?;
    let deps: Vec<i64> = edge::Entity::find()
        .filter(edge::Column::FromNode.eq(card.id))
        .filter(edge::Column::Kind.eq(EdgeKind::DependsOn.as_str()))
        .all(ctx.db)
        .await?
        .into_iter()
        .map(|e| e.to_node)
        .collect();
    let mut nodes = Vec::new();
    for m in node::Entity::find().filter(node::Column::Id.is_in(deps)).all(ctx.db).await? {
        let handoff = match m.session_id {
            Some(sid) => sessions::get(ctx, sid).await.ok().and_then(|s| {
                s.summary.clone().or_else(|| s.last_state().map(|l| l.text.to_string()))
            }),
            None => None,
        };
        nodes.push((nodes::to_api(m)?, handoff));
    }
    let deps: Vec<Dependency<'_>> =
        nodes.iter().map(|(n, h)| Dependency { node: n, handoff: h.as_deref() }).collect();
    Ok(start::prompt(&nodes::to_api(card.clone())?, &desk.name, &refs, &deps))
}

/// After a report: if the session was started for a card (by the preset id
/// from this machine, or by the token), the card becomes its card. Never
/// fails the report.
pub async fn claim(
    ctx: &Ctx<'_>,
    machine_id: i64,
    s: &agent_session::Model,
    token: Option<&str>,
    prompt_hash: Option<&str>,
) -> Result<(), ApiError> {
    let same_agent = || {
        Condition::all()
            .add(card_start::Column::MachineId.eq(machine_id))
            .add(card_start::Column::Agent.eq(&s.agent))
    };
    let mut by = Condition::any().add(same_agent().add(card_start::Column::ExternalId.eq(&s.external_id)));
    if let Some(t) = token {
        by = by.add(card_start::Column::Token.eq(t));
    }
    if let Some(h) = prompt_hash {
        by = by.add(
            same_agent()
                .add(card_start::Column::PromptHash.eq(h))
                .add(card_start::Column::CreatedAt.gt(OffsetDateTime::now_utc() - Duration::seconds(BY_PROMPT))),
        );
    }
    let Some(start) = card_start::Entity::find().filter(by).one(ctx.db).await? else {
        return Ok(());
    };
    // the start is used up, whatever happens next
    card_start::Entity::delete_by_id(start.id).exec(ctx.db).await?;
    let Ok(card) = nodes::owned(ctx, start.node_id).await else {
        return Ok(());
    };
    // a second session racing the first one stays in the inbox
    if card.session_id.is_some() && !start.force {
        return Ok(());
    }
    if let Err(e) = nodes::attach_session(ctx, card, s.id, true).await {
        tracing::info!("session {} could not take card {}: {e}", s.id, start.node_id);
    }
    Ok(())
}
