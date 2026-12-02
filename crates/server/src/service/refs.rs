use super::{Ctx, nodes};
use crate::error::ApiError;
use chrono::Utc;
use nomd_common::api::{Change, NewRef, Ref};
use nomd_entity::{node, reference};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, Set,
};

const MAX_REFS_PER_NODE: u64 = 50;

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

pub async fn create(ctx: &Ctx<'_>, node_id: i64, new: NewRef) -> Result<Ref, ApiError> {
    let n = nodes::owned(ctx, node_id).await?;
    let parsed = nomd_common::refs::parse(&new.url).map_err(ApiError::BadRequest)?;
    if parsed.url.len() > 2000 {
        return Err(ApiError::BadRequest("link too long".into()));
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
        created_at: Set(Utc::now()),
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
