use super::Ctx;
use crate::error::ApiError;
use chrono::Utc;
use nomd_common::api::{Change, Desk, DeskSnapshot, NewDesk, UpdateDesk};
use nomd_entity::desk;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set,
    sea_query::{Expr, ExprTrait},
};

pub fn to_api(d: desk::Model) -> Desk {
    Desk {
        id: d.id,
        name: d.name,
        version: d.version,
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
    desk::Entity::find_by_id(id)
        .filter(desk::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn list(ctx: &Ctx<'_>) -> Result<Vec<Desk>, ApiError> {
    Ok(desk::Entity::find()
        .filter(desk::Column::UserId.eq(ctx.user_id))
        .order_by_asc(desk::Column::Name)
        .all(ctx.db)
        .await?
        .into_iter()
        .map(to_api)
        .collect())
}

pub async fn create(ctx: &Ctx<'_>, new: NewDesk) -> Result<Desk, ApiError> {
    let d = desk::ActiveModel {
        user_id: Set(ctx.user_id),
        name: Set(valid_name(&new.name)?),
        version: Set(1),
        created_at: Set(Utc::now()),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;
    let d = to_api(d);
    ctx.publish(Change::Desk(d.clone()));
    Ok(d)
}

pub async fn update(ctx: &Ctx<'_>, id: i64, upd: UpdateDesk) -> Result<Desk, ApiError> {
    let name = valid_name(&upd.name)?;
    owned(ctx, id).await?;
    let res = desk::Entity::update_many()
        .col_expr(desk::Column::Name, Expr::value(name))
        .col_expr(desk::Column::Version, Expr::col(desk::Column::Version).add(1))
        .filter(desk::Column::Id.eq(id))
        .filter(desk::Column::Version.eq(upd.version))
        .exec(ctx.db)
        .await?;
    if res.rows_affected == 0 {
        return Err(ApiError::Conflict("desk was changed meanwhile".into()));
    }
    let d = to_api(owned(ctx, id).await?);
    ctx.publish(Change::Desk(d.clone()));
    Ok(d)
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    owned(ctx, id).await?;
    desk::Entity::delete_by_id(id).exec(ctx.db).await?;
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
