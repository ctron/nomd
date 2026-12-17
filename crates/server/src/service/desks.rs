use super::Ctx;
use crate::error::ApiError;
use nomd_common::api::{Change, Desk, DeskSnapshot, NewDesk, UpdateDesk};
use nomd_entity::{desk, node};
use time::OffsetDateTime;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, Set,
    sea_query::{Expr, ExprTrait},
};
use std::collections::HashMap;

pub fn to_api(d: desk::Model) -> Desk {
    Desk {
        id: d.id,
        name: d.name,
        version: d.version,
        hide_done: d.hide_done,
        show_hidden: d.show_hidden,
        pinned: d.pinned,
        cards: None,
    }
}

fn valid_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(ApiError::BadRequest("name must have 1 to 200 characters".into()));
    }
    Ok(name.to_string())
}

/// Load a desk owned by the current user.
pub async fn owned(ctx: &Ctx<'_>, id: i64) -> Result<desk::Model, ApiError> {
    owned_on(ctx.db, ctx.user_id, id).await
}

pub(super) async fn owned_on(db: &impl ConnectionTrait, user_id: i64, id: i64) -> Result<desk::Model, ApiError> {
    desk::Entity::find_by_id(id)
        .filter(desk::Column::UserId.eq(user_id))
        .one(db)
        .await?
        .ok_or(ApiError::NotFound)
}

/// The user's desks with the number of cards on each, pinned ones first.
pub async fn list(ctx: &Ctx<'_>) -> Result<Vec<Desk>, ApiError> {
    let desks = desk::Entity::find()
        .filter(desk::Column::UserId.eq(ctx.user_id))
        .order_by_desc(desk::Column::Pinned)
        .order_by_asc(desk::Column::Name)
        .all(ctx.db)
        .await?;
    let ids: Vec<i64> = desks.iter().map(|d| d.id).collect();
    let counts: HashMap<i64, i64> = node::Entity::find()
        .select_only()
        .column(node::Column::DeskId)
        .column_as(node::Column::Id.count(), "cards")
        .filter(node::Column::DeskId.is_in(ids))
        .group_by(node::Column::DeskId)
        .into_tuple::<(i64, i64)>()
        .all(ctx.db)
        .await?
        .into_iter()
        .collect();
    Ok(desks
        .into_iter()
        .map(|d| {
            let cards = u64::try_from(counts.get(&d.id).copied().unwrap_or(0)).unwrap_or(0);
            Desk { cards: Some(cards), ..to_api(d) }
        })
        .collect())
}

pub async fn create(ctx: &Ctx<'_>, new: NewDesk) -> Result<Desk, ApiError> {
    let d = desk::ActiveModel {
        user_id: Set(ctx.user_id),
        name: Set(valid_name(&new.name)?),
        version: Set(1),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;
    let d = to_api(d);
    ctx.publish(Change::Desk(d.clone()));
    Ok(d)
}

pub async fn update(ctx: &Ctx<'_>, id: i64, upd: UpdateDesk) -> Result<Desk, ApiError> {
    owned(ctx, id).await?;
    if let Some(name) = upd.name {
        let name = valid_name(&name)?;
        let version = upd
            .version
            .ok_or_else(|| ApiError::BadRequest("renaming needs the desk's version".into()))?;
        let res = desk::Entity::update_many()
            .col_expr(desk::Column::Name, Expr::value(name))
            .col_expr(desk::Column::Version, Expr::col(desk::Column::Version).add(1))
            .filter(desk::Column::Id.eq(id))
            .filter(desk::Column::Version.eq(version))
            .exec(ctx.db)
            .await?;
        if res.rows_affected == 0 {
            return Err(ApiError::Conflict("desk was changed meanwhile".into()));
        }
    }
    // view settings: last write wins, no version check
    let views = [
        (desk::Column::HideDone, upd.hide_done),
        (desk::Column::ShowHidden, upd.show_hidden),
        (desk::Column::Pinned, upd.pinned),
    ];
    for (col, value) in views {
        let Some(value) = value else { continue };
        desk::Entity::update_many()
            .col_expr(col, Expr::value(value))
            .col_expr(desk::Column::Version, Expr::col(desk::Column::Version).add(1))
            .filter(desk::Column::Id.eq(id))
            .exec(ctx.db)
            .await?;
    }
    let d = to_api(owned(ctx, id).await?);
    ctx.publish(Change::Desk(d.clone()));
    Ok(d)
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    owned(ctx, id).await?;
    // portals on other desks leading here go with it (ON DELETE CASCADE)
    let portals = node::Entity::find()
        .filter(node::Column::TargetDeskId.eq(id))
        .all(ctx.db)
        .await?;
    desk::Entity::delete_by_id(id).exec(ctx.db).await?;
    for p in portals {
        ctx.publish(Change::NodeDeleted { id: p.id, desk_id: p.desk_id });
    }
    ctx.publish(Change::DeskDeleted { id });
    Ok(())
}

pub async fn snapshot(ctx: &Ctx<'_>, id: i64) -> Result<DeskSnapshot, ApiError> {
    let d = owned(ctx, id).await?;
    Ok(DeskSnapshot {
        desk: to_api(d),
        nodes: super::nodes::list(ctx.db, id).await?,
        edges: super::edges::list(ctx.db, id).await?,
        refs: super::refs::list(ctx.db, id).await?,
    })
}
