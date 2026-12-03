use super::{Ctx, desks};
use crate::error::ApiError;
use chrono::Utc;
use nomd_common::api::{
    Change, DEFAULT_NODE_H, DEFAULT_NODE_W, NewNode, Node, NodeKind, SESSION_NODE_H, UpdateNode,
};
use nomd_entity::{desk, node};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, EntityTrait, QueryFilter, QueryOrder, Set,
};

const MAX_COORD: f64 = 1_000_000.0;

pub fn to_api(n: node::Model) -> Result<Node, ApiError> {
    let bad = |e: String| ApiError::Internal(anyhow::anyhow!("node {}: {e}", n.id));
    Ok(Node {
        id: n.id,
        desk_id: n.desk_id,
        kind: n.kind.parse().map_err(bad)?,
        status: n.status.parse().map_err(bad)?,
        title: n.title,
        body: n.body,
        color: n.color,
        x: n.x,
        y: n.y,
        w: n.w,
        h: n.h,
        session_id: n.session_id,
        version: n.version,
    })
}

pub async fn list(db: &impl ConnectionTrait, desk_id: i64) -> Result<Vec<Node>, ApiError> {
    node::Entity::find()
        .filter(node::Column::DeskId.eq(desk_id))
        .order_by_asc(node::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .map(to_api)
        .collect()
}

/// Load a node on a desk owned by the current user.
pub async fn owned(ctx: &Ctx<'_>, id: i64) -> Result<node::Model, ApiError> {
    let (n, d) = node::Entity::find_by_id(id)
        .find_also_related(desk::Entity)
        .one(ctx.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    match d {
        Some(d) if d.user_id == ctx.user_id => Ok(n),
        _ => Err(ApiError::NotFound),
    }
}

fn valid_title(t: &str) -> Result<String, ApiError> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 500 {
        return Err(ApiError::BadRequest("title must have 1 to 500 characters".into()));
    }
    Ok(t.to_string())
}

fn valid_body(b: String) -> Result<String, ApiError> {
    if b.len() > 100_000 {
        return Err(ApiError::BadRequest("body too long".into()));
    }
    Ok(b)
}

fn valid_coord(v: f64) -> Result<f64, ApiError> {
    if !v.is_finite() || v.abs() > MAX_COORD {
        return Err(ApiError::BadRequest("invalid coordinate".into()));
    }
    Ok(v)
}

fn valid_size(v: f64) -> Result<f64, ApiError> {
    if !v.is_finite() || !(40.0..=4000.0).contains(&v) {
        return Err(ApiError::BadRequest("invalid size".into()));
    }
    Ok(v)
}

/// Only `#rgb` / `#rrggbb`: the value ends up in a style attribute.
fn valid_color(c: Option<String>) -> Result<Option<String>, ApiError> {
    match c {
        None => Ok(None),
        Some(c) if c.is_empty() => Ok(None),
        Some(c) => {
            let hex = c.strip_prefix('#').unwrap_or("");
            if matches!(hex.len(), 3 | 6) && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                Ok(Some(c.to_ascii_lowercase()))
            } else {
                Err(ApiError::BadRequest("color must be #rgb or #rrggbb".into()))
            }
        }
    }
}

pub async fn create(ctx: &Ctx<'_>, desk_id: i64, mut new: NewNode) -> Result<Node, ApiError> {
    desks::owned(ctx, desk_id).await?;
    let mut h = DEFAULT_NODE_H;
    match (new.kind, new.session_id) {
        (NodeKind::Session, Some(sid)) => {
            let s = super::sessions::get(ctx, sid).await?;
            let exists = node::Entity::find()
                .filter(node::Column::DeskId.eq(desk_id))
                .filter(node::Column::SessionId.eq(sid))
                .one(ctx.db)
                .await?
                .is_some();
            if exists {
                return Err(ApiError::Conflict("this session is already on the desk".into()));
            }
            if new.title.trim().is_empty() {
                new.title = s.display_title();
            }
            h = SESSION_NODE_H;
        }
        (NodeKind::Session, None) | (_, Some(_)) => {
            return Err(ApiError::BadRequest(
                "session nodes need a session_id, other nodes must not have one".into(),
            ));
        }
        _ => {}
    }
    let now = Utc::now();
    let n = node::ActiveModel {
        desk_id: Set(desk_id),
        kind: Set(new.kind.as_str().into()),
        title: Set(valid_title(&new.title)?),
        body: Set(valid_body(new.body)?),
        status: Set(new.status.as_str().into()),
        color: Set(valid_color(new.color)?),
        x: Set(valid_coord(new.x)?),
        y: Set(valid_coord(new.y)?),
        w: Set(DEFAULT_NODE_W),
        h: Set(h),
        session_id: Set(new.session_id),
        version: Set(1),
        created_at: Set(now),
        updated_at: Set(now),
        ..Default::default()
    }
    .insert(ctx.db)
    .await?;
    let n = to_api(n)?;
    ctx.publish(Change::Node(n.clone()));
    // placing a session on a desk takes it out of the session inbox
    if let Some(sid) = n.session_id {
        super::sessions::mark_seen(ctx, sid).await?;
    }
    Ok(n)
}

pub async fn get(ctx: &Ctx<'_>, id: i64) -> Result<Node, ApiError> {
    to_api(owned(ctx, id).await?)
}

pub async fn update(ctx: &Ctx<'_>, id: i64, upd: UpdateNode) -> Result<Node, ApiError> {
    let current = owned(ctx, id).await?;
    if upd.version.is_some_and(|v| v != current.version) {
        return Err(ApiError::Conflict("node was changed meanwhile".into()));
    }

    let mut am: node::ActiveModel = current.clone().into();
    if let Some(v) = upd.kind {
        // the kind follows the session link, it cannot be switched freely
        let is_session = current.session_id.is_some();
        if (v == NodeKind::Session) != is_session {
            return Err(ApiError::BadRequest("cannot change the kind of this node to/from session".into()));
        }
        am.kind = Set(v.as_str().into());
    }
    if let Some(v) = upd.title {
        am.title = Set(valid_title(&v)?);
    }
    if let Some(v) = upd.body {
        am.body = Set(valid_body(v)?);
    }
    if let Some(v) = upd.status {
        am.status = Set(v.as_str().into());
    }
    if let Some(v) = upd.color {
        am.color = Set(valid_color(v)?);
    }
    if let Some(v) = upd.x {
        am.x = Set(valid_coord(v)?);
    }
    if let Some(v) = upd.y {
        am.y = Set(valid_coord(v)?);
    }
    if let Some(v) = upd.w {
        am.w = Set(valid_size(v)?);
    }
    if let Some(v) = upd.h {
        am.h = Set(valid_size(v)?);
    }
    am.version = Set(current.version + 1);
    am.updated_at = Set(Utc::now());

    // compare-and-swap on the version we validated against
    let res = node::Entity::update_many()
        .set(am)
        .filter(node::Column::Id.eq(id))
        .filter(node::Column::Version.eq(current.version))
        .exec(ctx.db)
        .await?;
    if res.rows_affected == 0 {
        return Err(ApiError::Conflict("node was changed meanwhile".into()));
    }

    let n = get(ctx, id).await?;
    ctx.publish(Change::Node(n.clone()));
    Ok(n)
}

pub async fn delete(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let n = owned(ctx, id).await?;
    node::Entity::delete_by_id(id).exec(ctx.db).await?;
    ctx.publish(Change::NodeDeleted {
        id,
        desk_id: n.desk_id,
    });
    Ok(())
}
