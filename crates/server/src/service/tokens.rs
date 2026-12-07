//! Personal API tokens (`nomd_<hex>`), stored as SHA-256 hashes.

use nomd_entity::api_token;
use rand::RngCore;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;

pub const PREFIX: &str = "nomd_";

pub fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

fn generate() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    format!("{PREFIX}{}", hex::encode(bytes))
}

/// Create a token; the plain token is returned only here.
pub async fn create(
    db: &impl ConnectionTrait,
    user_id: i64,
    machine_id: Option<i64>,
    name: &str,
) -> anyhow::Result<(api_token::Model, String)> {
    let token = generate();
    let model = api_token::ActiveModel {
        user_id: Set(user_id),
        machine_id: Set(machine_id),
        name: Set(name.to_string()),
        token_hash: Set(hash(&token)),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    Ok((model, token))
}

/// Resolve a presented token to its record and mark it as used.
pub async fn lookup(db: &impl ConnectionTrait, token: &str) -> anyhow::Result<Option<api_token::Model>> {
    if !token.starts_with(PREFIX) {
        return Ok(None);
    }
    let Some(found) = api_token::Entity::find()
        .filter(api_token::Column::TokenHash.eq(hash(token)))
        .one(db)
        .await?
    else {
        return Ok(None);
    };

    // only write when stale, to keep hook traffic from writing on every call
    let now = OffsetDateTime::now_utc();
    if found.last_used_at.is_none_or(|t| now - t > time::Duration::minutes(5)) {
        let mut am: api_token::ActiveModel = found.clone().into();
        am.last_used_at = Set(Some(now));
        am.update(db).await?;
    }
    Ok(Some(found))
}

pub fn to_api(t: api_token::Model) -> nomd_common::api::ApiToken {
    nomd_common::api::ApiToken {
        id: t.id,
        name: t.name,
        machine_id: t.machine_id,
        created_at: t.created_at,
        last_used_at: t.last_used_at,
    }
}

pub async fn list(db: &impl ConnectionTrait, user_id: i64) -> anyhow::Result<Vec<nomd_common::api::ApiToken>> {
    Ok(api_token::Entity::find()
        .filter(api_token::Column::UserId.eq(user_id))
        .all(db)
        .await?
        .into_iter()
        .map(to_api)
        .collect())
}

/// Create a token for a machine (created if needed).
pub async fn create_for_machine(
    db: &impl ConnectionTrait,
    user_id: i64,
    name: &str,
    machine: &str,
    hostname: Option<String>,
) -> Result<nomd_common::api::CreatedToken, crate::error::ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(crate::error::ApiError::BadRequest("token names have 1 to 100 characters".into()));
    }
    let m = super::machines::get_or_create(db, user_id, machine, hostname).await?;
    let (t, secret) = create(db, user_id, Some(m.id), name).await?;
    Ok(nomd_common::api::CreatedToken {
        token: to_api(t),
        machine: super::machines::to_api(m),
        secret,
    })
}

pub async fn delete(db: &impl ConnectionTrait, user_id: i64, id: i64) -> anyhow::Result<bool> {
    let res = api_token::Entity::delete_many()
        .filter(api_token::Column::Id.eq(id))
        .filter(api_token::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(res.rows_affected > 0)
}
