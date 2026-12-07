use super::{Ctx, desks, nodes};
use crate::error::ApiError;
use time::OffsetDateTime;
use nomd_common::{
    api::{Change, Edge, EdgeKind, NewEdge},
    desk::creates_cycle,
};
use nomd_entity::{desk, edge};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set,
    TransactionTrait,
};

pub fn to_api(e: edge::Model) -> Result<Edge, ApiError> {
    Ok(Edge {
        id: e.id,
        desk_id: e.desk_id,
        from: e.from_node,
        to: e.to_node,
        kind: e
            .kind
            .parse()
            .map_err(|err: String| ApiError::Internal(anyhow::anyhow!("edge {}: {err}", e.id)))?,
    })
}

pub async fn list(db: &impl ConnectionTrait, desk_id: i64) -> Result<Vec<Edge>, ApiError> {
    edge::Entity::find()
        .filter(edge::Column::DeskId.eq(desk_id))
        .order_by_asc(edge::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(to_api)
        .collect()
}

pub async fn create(ctx: &Ctx<'_>, desk_id: i64, new: NewEdge) -> Result<Edge, ApiError> {
    desks::owned(ctx, desk_id).await?;
    if new.from == new.to {
        return Err(ApiError::BadRequest("a node cannot be connected to itself".into()));
    }
    for id in [new.from, new.to] {
        if nodes::owned(ctx, id).await?.desk_id != desk_id {
            return Err(ApiError::BadRequest("nodes must be on the same desk".into()));
        }
    }

    let txn = ctx.db.begin().await?;
    let existing = list(&txn, desk_id).await?;
    if existing
        .iter()
        .any(|e| e.kind == new.kind && e.from == new.from && e.to == new.to)
    {
        return Err(ApiError::Conflict("these nodes are already connected".into()));
    }
    if new.kind == EdgeKind::DependsOn && creates_cycle(&existing, new.from, new.to) {
        return Err(ApiError::BadRequest("this dependency would create a cycle".into()));
    }
    let e = edge::ActiveModel {
        desk_id: Set(desk_id),
        from_node: Set(new.from),
        to_node: Set(new.to),
        kind: Set(new.kind.as_str().into()),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(&txn)
    .await?;
    txn.commit().await?;

    let e = to_api(e)?;
    ctx.publish(Change::Edge(e.clone()));
    Ok(e)
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let (e, d) = edge::Entity::find_by_id(id)
        .find_also_related(desk::Entity)
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    if d.is_none_or(|d| d.user_id != ctx.user_id) {
        return Err(ApiError::NotFound);
    }
    edge::Entity::delete_by_id(id).exec(ctx.db).await?;
    ctx.publish(Change::EdgeDeleted {
        id,
        desk_id: e.desk_id,
    });
    Ok(())
}
