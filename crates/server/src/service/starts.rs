//! Starting an agent session for a card (`nomd start`): the session that
//! reports with the preset session id, the start token, or (from the same
//! machine, soon after) the start's first prompt takes the card.

use super::{Ctx, desks, nodes, sessions};
use crate::error::ApiError;
use time::{Duration, OffsetDateTime};
use nomd_common::{
    api::{Change, EdgeKind, NewStart, NodeStatus, StartTicket},
    start::{self, Dependency},
    text::{MAX_SUMMARY, clip},
};
use nomd_entity::{agent_session, card_start, edge, node};
use rand::RngCore;
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, EntityTrait, QueryFilter, Set, TransactionTrait};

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

/// A UUID, or an opencode session id (`ses_` and letters or digits).
fn valid_session_id(id: &str) -> bool {
    let uuid = id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    let opencode = id
        .strip_prefix("ses_")
        .is_some_and(|rest| (1..=60).contains(&rest.len()) && rest.chars().all(|c| c.is_ascii_alphanumeric()));
    uuid || opencode
}

pub async fn create(ctx: &Ctx<'_>, machine_id: i64, node_id: i64, new: NewStart) -> Result<StartTicket, ApiError> {
    let card = nodes::owned(ctx, node_id).await?;
    if card.target_desk_id.is_some() {
        return Err(ApiError::BadRequest("a desk link cannot be started".into()));
    }
    if new.session_id.as_deref().is_some_and(|s| !valid_session_id(s)) {
        return Err(ApiError::BadRequest("the session id must be a UUID or an opencode session id".into()));
    }
    let source = if let Some(sid) = new.from_session {
        if card.session_id != Some(sid) {
            return Err(ApiError::Conflict(format!("card #{node_id} no longer follows session {sid}")));
        }
        Some(sessions::get(ctx, sid).await?)
    } else {
        None
    };
    let now = OffsetDateTime::now_utc();
    if source.is_none() && !new.force
        && let Some(sid) = card.session_id
    {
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

    let mut prompt = prompt(ctx, &card).await?;
    if let Some(s) = &source
        && let Some(handoff) = s.summary.as_deref().or_else(|| s.last_state().map(|l| l.text))
    {
        prompt.push_str("\n\nHandoff from the previous session:\n\n");
        prompt.push_str(&clip(handoff, MAX_SUMMARY));
    }
    let txn = ctx.db.begin().await?;
    let discard = card_start::Entity::delete_many().filter(card_start::Column::NodeId.eq(node_id));
    if !new.force || source.is_some() {
        discard.filter(card_start::Column::CreatedAt.lte(now - Duration::seconds(PENDING))).exec(&txn).await?;
        let pending = card_start::Entity::find()
            .filter(card_start::Column::NodeId.eq(node_id))
            .one(&txn)
            .await?;
        if let Some(p) = pending {
            return Err(ApiError::Conflict(format!(
                "a session for card #{node_id} was started {} and has not reported yet; \
                 retry after two minutes if it did not come up.",
                ago((now - p.created_at).whole_seconds()),
            )));
        }
    } else {
        discard.exec(&txn).await?;
    }

    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    card_start::ActiveModel {
        node_id: Set(node_id),
        machine_id: Set(machine_id),
        agent: Set(new.agent.as_str().into()),
        external_id: Set(new.session_id),
        token: Set(token.clone()),
        prompt_hash: Set(Some(start::prompt_hash(&prompt))),
        force: Set(new.force),
        from_session: Set(new.from_session),
        created_at: Set(now),
        ..Default::default()
    }
    .insert(&txn)
    .await?;

    // work starts: todo/blocked -> doing
    let changed = if matches!(card.status.parse(), Ok(NodeStatus::Todo | NodeStatus::Blocked)) {
        let version = card.version;
        let mut am: node::ActiveModel = card.into();
        am.status = Set(NodeStatus::Doing.as_str().into());
        am.version = Set(version + 1);
        am.updated_at = Set(now);
        let updated = node::Entity::update_many()
            .set(am)
            .filter(node::Column::Id.eq(node_id))
            .filter(node::Column::Version.eq(version))
            .exec(&txn)
            .await?;
        updated.rows_affected != 0
    } else {
        false
    };
    txn.commit().await?;
    if changed {
        ctx.publish(Change::Node(nodes::get(ctx, node_id).await?));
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
    if card_start::Entity::delete_by_id(start.id).exec(ctx.db).await?.rows_affected == 0 {
        return Ok(());
    }
    let Ok(card) = nodes::owned(ctx, start.node_id).await else {
        return Ok(());
    };
    let can_attach = match start.from_session {
        Some(sid) => card.session_id == Some(sid) && s.id != sid,
        None => card.session_id.is_none() || start.force,
    };
    if !can_attach {
        return Ok(());
    }
    if let Err(e) = nodes::attach_session(ctx, card, s.id, true).await {
        tracing::info!("session {} could not take card {}: {e}", s.id, start.node_id);
    }
    Ok(())
}
