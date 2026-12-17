use super::{Ctx, desks};
use crate::error::ApiError;
use time::OffsetDateTime;
use nomd_common::{
    api::{
        Change, DEFAULT_NODE_H, DEFAULT_NODE_W, Edge, EdgeKind, MoveLinks, MoveNode, NewNode, Node, NodeKind, RemoteLink,
        PORTAL_NODE_H, PORTAL_NODE_W, SESSION_NODE_H, UpdateNode,
    },
    desk::creates_cycle,
};
use nomd_entity::{desk, edge, moved_link, node, reference};
use std::collections::{HashMap, HashSet};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, Condition, EntityTrait, QueryFilter, QueryOrder,
    Set, TransactionTrait,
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
        target_desk_id: n.target_desk_id,
        hidden: n.hidden,
        updated_at: Some(n.updated_at),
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
    owned_on(ctx.db, ctx.user_id, id).await
}

async fn owned_on(db: &impl ConnectionTrait, user_id: i64, id: i64) -> Result<node::Model, ApiError> {
    let (n, d) = node::Entity::find_by_id(id)
        .find_also_related(desk::Entity)
        .one(db)
        .await?
        .ok_or(ApiError::NotFound)?;
    match d {
        Some(d) if d.user_id == user_id => Ok(n),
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
    let (mut w, mut h) = (DEFAULT_NODE_W, DEFAULT_NODE_H);
    match (new.kind, new.target_desk_id) {
        (NodeKind::Portal, Some(target)) => {
            let t = desks::owned(ctx, target).await?;
            if target == desk_id {
                return Err(ApiError::BadRequest("a portal must lead to another desk".into()));
            }
            let exists = node::Entity::find()
                .filter(node::Column::DeskId.eq(desk_id))
                .filter(node::Column::TargetDeskId.eq(target))
                .one(ctx.db)
                .await?
                .is_some();
            if exists {
                return Err(ApiError::Conflict("this desk already has a link to that desk".into()));
            }
            if new.title.trim().is_empty() {
                new.title = t.name;
            }
            (w, h) = (PORTAL_NODE_W, PORTAL_NODE_H);
        }
        (NodeKind::Portal, None) | (_, Some(_)) => {
            return Err(ApiError::BadRequest(
                "portals need a target_desk_id, other nodes must not have one".into(),
            ));
        }
        _ => {}
    }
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
    let now = OffsetDateTime::now_utc();
    let n = node::ActiveModel {
        desk_id: Set(desk_id),
        kind: Set(new.kind.as_str().into()),
        title: Set(valid_title(&new.title)?),
        body: Set(valid_body(new.body)?),
        status: Set(new.status.as_str().into()),
        color: Set(valid_color(new.color)?),
        x: Set(valid_coord(new.x)?),
        y: Set(valid_coord(new.y)?),
        w: Set(w),
        h: Set(h),
        session_id: Set(new.session_id),
        target_desk_id: Set(new.target_desk_id),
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

    // a session dropped on a card: the card becomes the session's card
    if let Some(sid) = upd.session {
        return attach_session(ctx, current, sid, false).await;
    }

    let mut am: node::ActiveModel = current.clone().into();
    if let Some(v) = upd.kind {
        // cards made from a session and portals keep their kind; the others
        // (task, bug, feature, note) switch freely, with or without a session
        let fixed = |k: &str| k == NodeKind::Session.as_str() || k == NodeKind::Portal.as_str();
        if v.as_str() != current.kind && (fixed(&current.kind) || fixed(v.as_str())) {
            return Err(ApiError::BadRequest("cannot change the kind of this node to/from session or portal".into()));
        }
        am.kind = Set(v.as_str().into());
    }
    if let Some(v) = upd.title {
        am.title = Set(valid_title(&v)?);
    }
    if let Some(v) = upd.body {
        am.body = Set(valid_body(v)?);
    }
    if let Some(v) = upd.hidden {
        am.hidden = Set(v);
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
    am.updated_at = Set(OffsetDateTime::now_utc());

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

/// Make a card the card of a session (started for it, or dropped on it): it
/// keeps its kind, title, notes and connections. With `replace`, a card that
/// has a session already follows the new one; the old one goes back to the
/// session inbox unless it is on a desk elsewhere. When the session is on the
/// desk as a card of its own (placed from the inbox), that card is merged
/// into this one.
pub async fn attach_session(ctx: &Ctx<'_>, card: node::Model, session_id: i64, replace: bool) -> Result<Node, ApiError> {
    if card.target_desk_id.is_some() {
        return Err(ApiError::BadRequest("desk links cannot have a session".into()));
    }
    if card.session_id == Some(session_id) {
        return to_api(card);
    }
    if card.session_id.is_some() && !replace {
        return Err(ApiError::Conflict("this card has a session already".into()));
    }
    super::sessions::get(ctx, session_id).await?;
    let elsewhere = node::Entity::find()
        .filter(node::Column::DeskId.eq(card.desk_id))
        .filter(node::Column::SessionId.eq(session_id))
        .one(ctx.db)
        .await?;
    let txn = ctx.db.begin().await?;
    let changes = match elsewhere {
        Some(from) if from.kind == NodeKind::Session.as_str() => merge_into(&txn, &from, &card).await?,
        Some(_) => return Err(ApiError::Conflict("this session is already on the desk".into())),
        None => Vec::new(),
    };
    let old = card.session_id;
    let id = card.id;
    let version = card.version;
    // room for the session's state, todos and machine
    let h = card.h.max(SESSION_NODE_H);
    let mut am: node::ActiveModel = card.into();
    am.session_id = Set(Some(session_id));
    am.h = Set(h);
    am.version = Set(version + 1);
    am.updated_at = Set(OffsetDateTime::now_utc());
    let updated = node::Entity::update_many()
        .set(am)
        .filter(node::Column::Id.eq(id))
        .filter(node::Column::Version.eq(version))
        .exec(&txn)
        .await?;
    if updated.rows_affected == 0 {
        return Err(ApiError::Conflict("node was changed meanwhile".into()));
    }
    let n = to_api(node::Entity::find_by_id(id).one(&txn).await?.ok_or(ApiError::NotFound)?)?;
    txn.commit().await?;
    changes.into_iter().for_each(|c| ctx.publish(c));
    ctx.publish(Change::Node(n.clone()));
    super::sessions::mark_seen(ctx, session_id).await?;
    if let Some(old) = old {
        super::sessions::unsee_if_unplaced(ctx, old).await?;
    }
    Ok(n)
}

/// A session card dropped on another card of its desk: its connections,
/// references and remembered links go to `into` (duplicates and links between
/// the two dropped), card links to it point to `into`, and it is deleted.
/// Returns the changes to publish.
async fn merge_into(db: &impl ConnectionTrait, from: &node::Model, into: &node::Model) -> Result<Vec<Change>, ApiError> {
    let desk_id = into.desk_id;
    let mut changes = Vec::new();
    let end = |n: i64| if n == from.id { into.id } else { n };

    // connections: re-added at the other card (no loops, no duplicates, no cycles)
    let (theirs, others): (Vec<edge::Model>, Vec<edge::Model>) = edge::Entity::find()
        .filter(edge::Column::DeskId.eq(desk_id))
        .order_by_asc(edge::Column::Id)
        .all(db)
        .await?
        .into_iter()
        .partition(|e| e.from_node == from.id || e.to_node == from.id);
    let mut existing = others.into_iter().map(super::edges::to_api).collect::<Result<Vec<_>, _>>()?;
    edge::Entity::delete_many()
        .filter(edge::Column::Id.is_in(theirs.iter().map(|e| e.id)))
        .exec(db)
        .await?;
    for e in theirs {
        changes.push(Change::EdgeDeleted { id: e.id, desk_id });
        let kind = e.kind.parse().map_err(|err: String| ApiError::Internal(anyhow::anyhow!("edge {}: {err}", e.id)))?;
        if let Some(e) = add_edge(db, desk_id, (end(e.from_node), end(e.to_node), kind), &mut existing, e.via_move).await? {
            changes.push(Change::Edge(e));
        }
    }

    // references: those the card doesn't have yet (the rest go with the old card)
    let mut urls: HashSet<String> = reference::Entity::find()
        .filter(reference::Column::NodeId.eq(into.id))
        .all(db)
        .await?
        .into_iter()
        .map(|r| r.url)
        .collect();
    let self_link = nomd_common::refs::card(into.id).url;
    for r in reference::Entity::find().filter(reference::Column::NodeId.eq(from.id)).order_by_asc(reference::Column::Id).all(db).await? {
        if urls.len() as u64 >= super::refs::MAX_REFS_PER_NODE || r.url == self_link || !urls.insert(r.url.clone()) {
            continue;
        }
        let mut am: reference::ActiveModel = r.into();
        am.node_id = Set(into.id);
        changes.push(Change::Ref(super::refs::to_api(am.update(db).await?, desk_id)?));
    }

    // card links to the old card (on any desk) now lead to this one
    let link = nomd_common::refs::card(from.id);
    let to = nomd_common::refs::card(into.id);
    for r in reference::Entity::find().filter(reference::Column::Url.eq(&link.url)).all(db).await? {
        if r.node_id == from.id {
            continue;
        }
        let Some(holder) = node::Entity::find_by_id(r.node_id).one(db).await? else { continue };
        let has_it = reference::Entity::find()
            .filter(reference::Column::NodeId.eq(r.node_id))
            .filter(reference::Column::Url.eq(&to.url))
            .one(db)
            .await?
            .is_some();
        if r.node_id == into.id || has_it {
            reference::Entity::delete_by_id(r.id).exec(db).await?;
            changes.push(Change::RefDeleted { id: r.id, node_id: r.node_id, desk_id: holder.desk_id });
        } else {
            let mut am: reference::ActiveModel = r.into();
            am.key = Set(to.key.clone());
            am.url = Set(to.url.clone());
            am.title = Set(Some(into.title.clone()));
            changes.push(Change::Ref(super::refs::to_api(am.update(db).await?, holder.desk_id)?));
        }
    }

    // connections to other desks, remembered for when the cards meet again
    for col in [moved_link::Column::FromNode, moved_link::Column::ToNode] {
        moved_link::Entity::update_many()
            .col_expr(col, sea_orm::sea_query::Expr::value(into.id))
            .filter(col.eq(from.id))
            .exec(db)
            .await?;
    }

    node::Entity::delete_by_id(from.id).exec(db).await?;
    changes.push(Change::NodeDeleted { id: from.id, desk_id });
    Ok(changes)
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

/// Add an edge while moving a card: skipped when it would connect a node to
/// itself or already exists; a dependency that would close a cycle is kept
/// as a plain relation. `via_move` marks stand-ins towards portals.
async fn add_edge(
    db: &impl ConnectionTrait,
    desk_id: i64,
    (from, to, kind): (i64, i64, EdgeKind),
    existing: &mut Vec<Edge>,
    via_move: bool,
) -> Result<Option<Edge>, ApiError> {
    if from == to {
        return Ok(None);
    }
    let kind = if kind == EdgeKind::DependsOn && creates_cycle(existing, from, to) {
        EdgeKind::RelatesTo
    } else {
        kind
    };
    if existing.iter().any(|e| e.from == from && e.to == to && e.kind == kind) {
        return Ok(None);
    }
    let e = edge::ActiveModel {
        desk_id: Set(desk_id),
        from_node: Set(from),
        to_node: Set(to),
        kind: Set(kind.as_str().into()),
        via_move: Set(via_move),
        created_at: Set(OffsetDateTime::now_utc()),
        ..Default::default()
    }
    .insert(db)
    .await?;
    let e = super::edges::to_api(e)?;
    existing.push(e.clone());
    Ok(Some(e))
}

/// Move a card to another desk: through a portal (dropped on it), or to a
/// desk picked from a list, through a portal to it if this desk has one.
/// Through a portal, its connections to cards that stay behind attach to the
/// portal and/or become card links, as the user chose (`MoveLinks`); without
/// one they are only remembered. Either way they come back when the cards
/// are on one desk again.
pub async fn move_to(ctx: &Ctx<'_>, id: i64, to: MoveNode) -> Result<Node, ApiError> {
    let mut moved = move_many(ctx, &[id], to).await?;
    Ok(moved.remove(0))
}

pub async fn move_many(ctx: &Ctx<'_>, ids: &[i64], to: MoveNode) -> Result<Vec<Node>, ApiError> {
    let moving: HashSet<_> = ids.iter().copied().collect();
    if ids.is_empty() || moving.len() != ids.len() {
        return Err(ApiError::BadRequest("give a nonempty list of distinct cards".into()));
    }

    let txn = ctx.db.begin().await?;
    let mut cards = HashMap::new();
    for &id in ids {
        let n = owned_on(&txn, ctx.user_id, id).await?;
        if n.target_desk_id.is_some() {
            return Err(ApiError::BadRequest("portals cannot be moved to another desk".into()));
        }
        cards.insert(id, n);
    }
    let source = cards[&ids[0]].desk_id;
    if cards.values().any(|n| n.desk_id != source) {
        return Err(ApiError::BadRequest("all cards must be on the same desk".into()));
    }
    let (target, portal_id) = match (to.portal, to.desk) {
        (Some(portal_id), None) => {
            let portal = owned_on(&txn, ctx.user_id, portal_id).await?;
            let target = portal
                .target_desk_id
                .ok_or_else(|| ApiError::BadRequest("cards can only be dropped on portals".into()))?;
            if portal.desk_id != source {
                return Err(ApiError::BadRequest("the portal is on another desk".into()));
            }
            (target, Some(portal_id))
        }
        (None, Some(desk)) => {
            let portal = node::Entity::find()
                .filter(node::Column::DeskId.eq(source))
                .filter(node::Column::TargetDeskId.eq(desk))
                .order_by_asc(node::Column::Id)
                .one(&txn)
                .await?;
            (desk, portal.map(|p| p.id))
        }
        _ => return Err(ApiError::BadRequest("give either a portal or a desk".into())),
    };
    if source == target {
        return Err(ApiError::BadRequest("the cards are on this desk already".into()));
    }
    let source_desk = desks::owned_on(&txn, ctx.user_id, source).await?;
    let target_desk = desks::owned_on(&txn, ctx.user_id, target).await?;
    let sessions: Vec<_> = cards.values().filter_map(|n| n.session_id).collect();
    if !sessions.is_empty()
        && node::Entity::find()
            .filter(node::Column::DeskId.eq(target))
            .filter(node::Column::SessionId.is_in(sessions))
            .one(&txn)
            .await?
            .is_some()
    {
        return Err(ApiError::Conflict(format!("this session is already on {}", target_desk.name)));
    }
    let mode = super::users::move_links(&txn, ctx.user_id).await?;
    let (to_portal, to_refs) = match (portal_id, mode) {
        // no portal: only remembered
        (None, _) => (false, false),
        (Some(_), MoveLinks::Portal) => (true, false),
        (Some(_), MoveLinks::Reference) => (false, true),
        (Some(_), MoveLinks::Both) => (true, true),
    };

    let mine = edge::Entity::find()
        .filter(edge::Column::DeskId.eq(source))
        .filter(Condition::any()
            .add(edge::Column::FromNode.is_in(ids.iter().copied()))
            .add(edge::Column::ToNode.is_in(ids.iter().copied())))
        .all(&txn)
        .await?;
    // what stays on each desk, for duplicate and cycle checks
    let mut source_edges: Vec<Edge> = super::edges::list(&txn, source)
        .await?
        .into_iter()
        .filter(|e| !moving.contains(&e.from) && !moving.contains(&e.to))
        .collect();
    let mut target_edges = super::edges::list(&txn, target).await?;
    // portals: those on the source desk (id -> where to), and the first one on
    // the target desk leading to each desk (where to -> id)
    let portals = |desk: i64| {
        node::Entity::find()
            .filter(node::Column::DeskId.eq(desk))
            .filter(node::Column::TargetDeskId.is_not_null())
            .order_by_asc(node::Column::Id)
            .all(&txn)
    };
    let source_portals: HashMap<i64, i64> =
        portals(source).await?.into_iter().filter_map(|p| Some((p.id, p.target_desk_id?))).collect();
    let mut target_portals: HashMap<i64, i64> = HashMap::new();
    for p in portals(target).await? {
        if let Some(to) = p.target_desk_id {
            target_portals.entry(to).or_insert(p.id);
        }
    }
    let back = target_portals.get(&source).copied();

    let mut new_edges = Vec::new();
    let mut gone_edges: Vec<(i64, i64)> = mine.iter().map(|e| (e.id, source)).collect();
    let mut new_refs: Vec<reference::Model> = Vec::new();
    let mut gone_refs: Vec<reference::Model> = Vec::new();

    // Edges inside the selection keep their identity and kind.
    for e in mine.iter().filter(|e| moving.contains(&e.from_node) && moving.contains(&e.to_node)) {
        let mut active: edge::ActiveModel = e.clone().into();
        active.desk_id = Set(target);
        let edge = super::edges::to_api(active.update(&txn).await?)?;
        target_edges.push(edge.clone());
        new_edges.push(edge);
    }

    // Restore remembered connections whose endpoints will share the target desk.
    let mut reunited = HashSet::new();
    for &id in ids {
        for l in links_of(&txn, id).await? {
            let other = partner(&l, id);
            if !moving.contains(&other)
                && !node::Entity::find_by_id(other).one(&txn).await?.is_some_and(|n| n.desk_id == target)
            {
                continue;
            }
            let kind: EdgeKind = l.kind.parse().unwrap_or_default();
            new_edges.extend(add_edge(&txn, target, (l.from_node, l.to_node, kind), &mut target_edges, false).await?);
            let refs = [l.from_ref, l.to_ref].into_iter().flatten();
            gone_refs.extend(reference::Entity::find().filter(reference::Column::Id.is_in(refs)).all(&txn).await?);
            moved_link::Entity::delete_by_id(l.id).exec(&txn).await?;
            reunited.insert(other);
        }
    }
    reference::Entity::delete_many()
        .filter(reference::Column::Id.is_in(gone_refs.iter().map(|r| r.id)))
        .exec(&txn)
        .await?;

    // 2. the card's connections on the source desk
    for e in &mine {
        let outgoing = moving.contains(&e.from_node);
        let (id, other) = if outgoing { (e.from_node, e.to_node) } else { (e.to_node, e.from_node) };
        if moving.contains(&other) {
            continue;
        }
        let kind: EdgeKind = e.kind.parse().unwrap_or_default();
        let ends = |a: i64, b: i64| if outgoing { (a, b, kind) } else { (b, a, kind) };
        if Some(other) == portal_id {
            // stood for cards on the target desk: reunited above
            continue;
        }
        if let Some(to) = source_portals.get(&other) {
            // stood for cards on a third desk: use the target's portal there
            if *to != target
                && let Some(p) = target_portals.get(to)
            {
                new_edges.extend(add_edge(&txn, target, ends(id, *p), &mut target_edges, true).await?);
            }
            continue;
        }
        if to_portal && let Some(portal_id) = portal_id {
            new_edges.extend(add_edge(&txn, source, ends(portal_id, other), &mut source_edges, true).await?);
            if let Some(back) = back {
                new_edges.extend(add_edge(&txn, target, ends(id, back), &mut target_edges, true).await?);
            }
        }
        let (mut here, mut there) = (None, None);
        if to_refs && let Some(o) = node::Entity::find_by_id(other).one(&txn).await? {
            let title_here = format!("{} ({})", o.title, source_desk.name);
            let title_there = format!("{} ({})", cards[&id].title, target_desk.name);
            here = super::refs::insert_card_link(&txn, id, other, title_here).await?;
            there = super::refs::insert_card_link(&txn, other, id, title_there).await?;
        }
        // remembered, so the connection comes back when the cards meet again
        let ref_of = |node: i64| [&here, &there].into_iter().flatten().find(|r| r.node_id == node).map(|r| r.id);
        let (from, to, _) = ends(id, other);
        let known = moved_link::Entity::find()
            .filter(moved_link::Column::FromNode.eq(from))
            .filter(moved_link::Column::ToNode.eq(to))
            .one(&txn)
            .await?;
        if known.is_none() {
            moved_link::ActiveModel {
                from_node: Set(from),
                to_node: Set(to),
                kind: Set(e.kind.clone()),
                from_ref: Set(ref_of(from)),
                to_ref: Set(ref_of(to)),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
        }
        new_refs.extend(here.into_iter().chain(there));
    }

    // 3. stand-ins on the target desk for connections that came back: from
    // the reunited cards to portals leading to the source desk, unless they
    // still stand for another card there
    let to_source: Vec<i64> = target_portals_to(&txn, target, source).await?;
    for other in reunited {
        let still = links_of(&txn, other).await?;
        let mut on_source = false;
        for l in &still {
            if node::Entity::find_by_id(partner(l, other)).one(&txn).await?.is_some_and(|p| p.desk_id == source && !moving.contains(&p.id)) {
                on_source = true;
                break;
            }
        }
        if on_source {
            continue;
        }
        let stale = edge::Entity::find()
            .filter(edge::Column::DeskId.eq(target))
            .filter(edge::Column::ViaMove.eq(true))
            .filter(
                Condition::any()
                    .add(Condition::all().add(edge::Column::FromNode.eq(other)).add(edge::Column::ToNode.is_in(to_source.clone())))
                    .add(Condition::all().add(edge::Column::ToNode.eq(other)).add(edge::Column::FromNode.is_in(to_source.clone()))),
            )
            .all(&txn)
            .await?;
        edge::Entity::delete_many()
            .filter(edge::Column::Id.is_in(stale.iter().map(|e| e.id)))
            .exec(&txn)
            .await?;
        gone_edges.extend(stale.iter().map(|e| (e.id, target)));
    }
    edge::Entity::delete_many()
        .filter(edge::Column::DeskId.eq(source))
        .filter(edge::Column::Id.is_in(mine.iter().map(|e| e.id)))
        .exec(&txn)
        .await?;
    let mut moved = Vec::new();
    let mut moved_refs = Vec::new();
    for &id in ids {
        let n = &cards[&id];
        let mut am: node::ActiveModel = n.clone().into();
        am.desk_id = Set(target);
        am.version = Set(n.version + 1);
        am.updated_at = Set(OffsetDateTime::now_utc());
        moved.push(to_api(am.update(&txn).await?)?);
        moved_refs.extend(super::refs::of_node(&txn, id, target).await?);
    }
    // A regenerated stand-in can be removed again when another link is restored.
    let deleted_edges: HashSet<_> = gone_edges.iter().copied().collect();
    new_edges.retain(|e| !deleted_edges.contains(&(e.id, e.desk_id)));
    let stayed_refs = new_refs
        .into_iter()
        .filter(|r| !moving.contains(&r.node_id))
        .map(|r| super::refs::to_api(r, source))
        .collect::<Result<Vec<_>, _>>()?;
    txn.commit().await?;

    for (id, desk_id) in gone_edges {
        ctx.publish(Change::EdgeDeleted { id, desk_id });
    }
    for r in gone_refs {
        let desk_id = if moving.contains(&r.node_id) { source } else { target };
        ctx.publish(Change::RefDeleted { id: r.id, node_id: r.node_id, desk_id });
    }
    for n in &moved {
        ctx.publish(Change::NodeDeleted { id: n.id, desk_id: source });
        ctx.publish(Change::Node(n.clone()));
    }
    for r in moved_refs {
        ctx.publish(Change::Ref(r));
    }
    for e in new_edges {
        ctx.publish(Change::Edge(e));
    }
    // links on the cards that stayed (those on the moved card went out above)
    for r in stayed_refs {
        ctx.publish(Change::Ref(r));
    }
    Ok(moved)
}

/// The other card of a remembered connection.
fn partner(l: &moved_link::Model, id: i64) -> i64 {
    if l.from_node == id { l.to_node } else { l.from_node }
}

async fn links_of(db: &impl ConnectionTrait, id: i64) -> Result<Vec<moved_link::Model>, ApiError> {
    Ok(moved_link::Entity::find()
        .filter(Condition::any().add(moved_link::Column::FromNode.eq(id)).add(moved_link::Column::ToNode.eq(id)))
        .all(db)
        .await?)
}

/// The portals on `desk` leading to `to`.
async fn target_portals_to(db: &impl ConnectionTrait, desk: i64, to: i64) -> Result<Vec<i64>, ApiError> {
    Ok(node::Entity::find()
        .filter(node::Column::DeskId.eq(desk))
        .filter(node::Column::TargetDeskId.eq(to))
        .all(db)
        .await?
        .into_iter()
        .map(|p| p.id)
        .collect())
}

/// The remembered connections of a card to cards on other desks.
pub async fn remote_links(ctx: &Ctx<'_>, id: i64) -> Result<Vec<RemoteLink>, ApiError> {
    let n = owned(ctx, id).await?;
    let mut out = Vec::new();
    for l in links_of(ctx.db, id).await? {
        let Some(o) = node::Entity::find_by_id(partner(&l, id)).one(ctx.db).await? else { continue };
        if o.desk_id == n.desk_id {
            continue;
        }
        let desk = desks::owned(ctx, o.desk_id).await?;
        out.push(RemoteLink {
            id: l.id,
            kind: l.kind.parse().unwrap_or_default(),
            outgoing: l.from_node == id,
            node_id: o.id,
            title: o.title,
            desk_id: desk.id,
            desk: desk.name,
        });
    }
    out.sort_by(|a, b| (&a.desk, &a.title).cmp(&(&b.desk, &b.title)));
    Ok(out)
}

/// Forget a remembered connection (it will not come back).
pub async fn forget_remote_link(ctx: &Ctx<'_>, id: i64) -> Result<(), ApiError> {
    let l = moved_link::Entity::find_by_id(id).one(ctx.db).await?.ok_or(ApiError::NotFound)?;
    // both cards belong to the same user; checking one is enough
    owned(ctx, l.from_node).await?;
    moved_link::Entity::delete_by_id(id).exec(ctx.db).await?;
    Ok(())
}
