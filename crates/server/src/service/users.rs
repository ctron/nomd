use anyhow::{Context, anyhow};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use nomd_entity::user;
use sea_orm::{ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use time::OffsetDateTime;

/// Minimum length of a password.
pub const MIN_PASSWORD_LEN: usize = 8;

pub async fn count(db: &impl ConnectionTrait) -> anyhow::Result<u64> {
    Ok(user::Entity::find().count(db).await?)
}

pub async fn create(db: &impl ConnectionTrait, username: &str, password: &str) -> anyhow::Result<user::Model> {
    let username = username.trim();
    if username.is_empty() {
        anyhow::bail!("username must not be empty");
    }
    if password.len() < MIN_PASSWORD_LEN {
        anyhow::bail!("password must have at least {MIN_PASSWORD_LEN} characters");
    }
    let hash = hash_password(password)?;
    let model = user::ActiveModel {
        username: Set(username.to_string()),
        password_hash: Set(hash),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(db)
    .await
    .context("creating user")?;
    Ok(model)
}

pub async fn set_password(db: &impl ConnectionTrait, username: &str, password: &str) -> anyhow::Result<()> {
    let u = user::Entity::find()
        .filter(user::Column::Username.eq(username))
        .one(db)
        .await?
        .ok_or_else(|| anyhow!("no such user: {username}"))?;
    let mut am: user::ActiveModel = u.into();
    am.password_hash = Set(hash_password(password)?);
    am.update(db).await?;
    Ok(())
}

/// Verify credentials. Returns the user on success.
pub async fn authenticate(
    db: &impl ConnectionTrait,
    username: &str,
    password: &str,
) -> anyhow::Result<Option<user::Model>> {
    let found = user::Entity::find()
        .filter(user::Column::Username.eq(username.trim()))
        .one(db)
        .await?;
    let Some(u) = found else {
        // spend comparable time to not reveal whether the user exists
        let _ = hash_password(password);
        return Ok(None);
    };
    let ok = verify_password(password, &u.password_hash)?;
    Ok(ok.then_some(u))
}

pub async fn get(db: &impl ConnectionTrait, id: i64) -> anyhow::Result<Option<user::Model>> {
    Ok(user::Entity::find_by_id(id).one(db).await?)
}

/// What happens to the connections of a card that moves to another desk.
pub async fn move_links(db: &impl ConnectionTrait, id: i64) -> anyhow::Result<nomd_common::api::MoveLinks> {
    Ok(get(db, id)
        .await?
        .and_then(|u| u.move_links.parse().ok())
        .unwrap_or_default())
}

pub async fn set_move_links(
    db: &impl ConnectionTrait,
    id: i64,
    v: nomd_common::api::MoveLinks,
) -> anyhow::Result<()> {
    let u = get(db, id).await?.ok_or_else(|| anyhow!("no such user"))?;
    let mut am: user::ActiveModel = u.into();
    am.move_links = Set(v.as_str().into());
    am.update(db).await?;
    Ok(())
}

fn hash_password(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow!("hashing password: {e}"))
}

fn verify_password(password: &str, hash: &str) -> anyhow::Result<bool> {
    let parsed = PasswordHash::new(hash).map_err(|e| anyhow!("invalid stored hash: {e}"))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}
