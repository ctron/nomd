use super::{Ctx, nodes};
use crate::error::ApiError;
use nomd_common::api::{Change, NewRef, Ref, RefKind};
use nomd_entity::{node, reference};
use time::OffsetDateTime;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};

pub(crate) const MAX_REFS_PER_NODE: u64 = 50;

pub fn to_api(r: reference::Model, desk_id: i64) -> Result<Ref, ApiError> {
    Ok(Ref {
        id: r.id,
        node_id: r.node_id,
        desk_id,
        kind: r
            .kind
            .parse()
            .map_err(|e: String| ApiError::Internal(anyhow::anyhow!("ref {}: {e}", r.id)))?,
        key: r.key,
        url: r.url,
        title: r.title,
        state: r.state,
        status: r.status.and_then(|s| s.parse().ok()),
        assignee: r.assignee,
        ci: r.ci.and_then(|s| s.parse().ok()),
        fetch_error: r.fetch_error,
        fetched_at: r.fetched_at,
    })
}

pub async fn list(db: &impl ConnectionTrait, desk_id: i64) -> Result<Vec<Ref>, ApiError> {
    reference::Entity::find()
        .inner_join(node::Entity)
        .filter(node::Column::DeskId.eq(desk_id))
        .order_by_asc(reference::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(|r| to_api(r, desk_id))
        .collect()
}

/// The references of one node, as seen on `desk_id`.
pub async fn of_node(db: &impl ConnectionTrait, node_id: i64, desk_id: i64) -> Result<Vec<Ref>, ApiError> {
    reference::Entity::find()
        .filter(reference::Column::NodeId.eq(node_id))
        .order_by_asc(reference::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(|r| to_api(r, desk_id))
        .collect()
}

/// Link card `node_id` to card `target` (a card-link reference titled
/// `title`), unless that link exists or the card has too many references.
pub async fn insert_card_link(
    db: &impl ConnectionTrait,
    node_id: i64,
    target: i64,
    title: String,
) -> Result<Option<reference::Model>, ApiError> {
    let link = nomd_common::refs::card(target);
    let existing = reference::Entity::find().filter(reference::Column::NodeId.eq(node_id));
    if existing.clone().count(db).await? >= MAX_REFS_PER_NODE
        || existing.filter(reference::Column::Url.eq(&link.url)).one(db).await?.is_some()
    {
        return Ok(None);
    }
    let r = reference::ActiveModel {
        node_id: Set(node_id),
        kind: Set(link.kind.as_str().into()),
        key: Set(link.key),
        url: Set(link.url),
        title: Set(Some(title)),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok(Some(r))
}

pub async fn create(ctx: &Ctx<'_>, node_id: i64, new: NewRef) -> Result<Ref, ApiError> {
    let n = nodes::owned(ctx, node_id).await?;
    let integrations = super::integrations::models(ctx.db, ctx.user_id).await?;
    let parsed = super::ref_sync::parse_ref(&integrations, &new.url).map_err(ApiError::BadRequest)?;
    if parsed.url.len() > 2000 {
        return Err(ApiError::BadRequest("link too long".into()));
    }
    // a card link: to one of the user's cards, titled with its name and desk
    let mut title = None;
    if parsed.kind == RefKind::Card {
        let target = nomd_common::refs::card_id(&parsed.key).unwrap_or_default();
        if target == node_id {
            return Err(ApiError::BadRequest("a card cannot link to itself".into()));
        }
        let t = nodes::owned(ctx, target)
            .await
            .map_err(|_| ApiError::BadRequest(format!("there is no card {}", parsed.key)))?;
        let d = super::desks::owned(ctx, t.desk_id).await?;
        title = Some(format!("{} ({})", t.title, d.name));
    }

    let existing = reference::Entity::find()
        .filter(reference::Column::NodeId.eq(node_id));
    if existing.clone().count(ctx.db).await? >= MAX_REFS_PER_NODE {
        return Err(ApiError::BadRequest("too many references on this node".into()));
    }
    if existing
        .filter(reference::Column::Url.eq(&parsed.url))
        .one(ctx.db)
        .await?
        .is_some()
    {
        return Err(ApiError::Conflict("this reference already exists".into()));
    }

    let r = reference::ActiveModel {
        node_id: Set(node_id),
        kind: Set(parsed.kind.as_str().into()),
        key: Set(parsed.key),
        url: Set(parsed.url),
        title: Set(title),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;
    let r = to_api(r, n.desk_id)?;
    ctx.publish(Change::Ref(r.clone()));
    Ok(r)
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let r = reference::Entity::find_by_id(id)
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    // ownership via the node
    let n = nodes::owned(ctx, r.node_id).await?;
    reference::Entity::delete_by_id(id).exec(ctx.db).await?;
    ctx.publish(Change::RefDeleted {
        id,
        node_id: r.node_id,
        desk_id: n.desk_id,
    });
    Ok(())
}
