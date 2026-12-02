//! Personal API tokens (`nomd_<hex>`), stored as SHA-256 hashes.

use chrono::Utc;
use nomd_entity::api_token;
use rand::RngCore;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, Set};
use sha2::{Digest, Sha256};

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
        created_at: Set(Utc::now()),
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
    let now = Utc::now();
    if found.last_used_at.is_none_or(|t| now - t > chrono::Duration::minutes(5)) {
        let mut am: api_token::ActiveModel = found.clone().into();
        am.last_used_at = Set(Some(now));
        am.update(db).await?;
    }
    Ok(Some(found))
}
