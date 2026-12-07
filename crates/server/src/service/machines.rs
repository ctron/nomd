use super::Ctx;
use crate::error::ApiError;
use nomd_common::api::Machine;
use nomd_entity::{agent_session, machine};
use time::OffsetDateTime;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set,
};

pub fn to_api(m: machine::Model) -> Machine {
    Machine {
        id: m.id,
        name: m.name,
        hostname: m.hostname,
        last_seen_at: m.last_seen_at,
    }
}

pub fn valid_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 64
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(ApiError::BadRequest(
            "machine names have 1 to 64 characters: letters, digits, '-', '_', '.'".into(),
        ));
    }
    Ok(name.to_string())
}

pub async fn list(db: &impl ConnectionTrait, user_id: i64) -> Result<Vec<Machine>, ApiError> {
    Ok(machine::Entity::find()
        .filter(machine::Column::UserId.eq(user_id))
        .order_by_asc(machine::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(to_api)
        .collect())
}

pub async fn get_or_create(
    db: &impl ConnectionTrait,
    user_id: i64,
    name: &str,
    hostname: Option<String>,
) -> Result<machine::Model, ApiError> {
    let name = valid_name(name)?;
    if let Some(m) = machine::Entity::find()
        .filter(machine::Column::UserId.eq(user_id))
        .filter(machine::Column::Name.eq(&name))
        .one(db)
        .await?
    {
        return Ok(m);
    }
    Ok(machine::ActiveModel {
        user_id: Set(user_id),
        name: Set(name),
        hostname: Set(hostname.map(|h| h.chars().take(255).collect())),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(db)
    .await?)
}

/// Mark the machine as seen (written at most once a minute).
pub async fn touch(db: &impl ConnectionTrait, id: i64) -> Result<(), ApiError> {
    let Some(m) = machine::Entity::find_by_id(id).one(db).await? else {
        return Ok(());
    };
    let now = OffsetDateTime::now_utc();
    if m.last_seen_at.is_none_or(|t| now - t > time::Duration::minutes(1)) {
        let mut am: machine::ActiveModel = m.into();
        am.last_seen_at = Set(Some(now));
        am.update(db).await?;
    }
    Ok(())
}

/// Delete a machine with its tokens and sessions.
pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    machine::Entity::find_by_id(id)
        .filter(machine::Column::UserId.eq(ctx.user_id))
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let sessions = agent_session::Entity::find()
        .filter(agent_session::Column::MachineId.eq(id))
        .all(ctx.db)
        .await?;
    for s in sessions {
        super::sessions::delete(ctx, s.id).await?;
    }
    machine::Entity::delete_by_id(id).exec(ctx.db).await?;
    Ok(())
}
