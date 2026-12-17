mod common;

use actix_web::{App, http::StatusCode, test};
use nomd_common::api::*;
use nomd_server::configure;
use sea_orm::ConnectionTrait;
use serde_json::{Value, json};

macro_rules! app {
    ($state:expr) => {
        test::init_service(App::new().app_data($state.clone()).configure(configure)).await
    };
}

fn auth(token: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {token}"))
}

macro_rules! call {
    ($app:expr, $method:ident, $tok:expr, $uri:expr, $body:expr) => {{
        let req = test::TestRequest::$method().uri(&$uri).insert_header(auth($tok)).set_json($body).to_request();
        test::call_service(&$app, req).await
    }};
}

macro_rules! json_of {
    ($app:expr, $method:ident, $tok:expr, $uri:expr, $body:expr) => {{
        let req = test::TestRequest::$method().uri(&$uri).insert_header(auth($tok)).set_json($body).to_request();
        test::call_and_read_body_json(&$app, req).await
    }};
}

#[actix_web::test]
async fn portals_and_moving() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let archive: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Archive"}));
    let bobs: Desk = json_of!(app, post, &tb, "/api/desks", json!({"name": "Bob"}));
    let nodes = |d: i64| format!("/api/desks/{d}/nodes");
    let edges = |d: i64| format!("/api/desks/{d}/edges");

    // portal validation
    let r = call!(app, post, &ta, nodes(work.id), json!({"kind": "portal", "title": ""}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "no target");
    let r = call!(app, post, &ta, nodes(work.id), json!({"kind": "portal", "title": "", "target_desk_id": work.id}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "own desk");
    let r = call!(app, post, &ta, nodes(work.id), json!({"kind": "portal", "title": "", "target_desk_id": bobs.id}));
    assert_eq!(r.status(), StatusCode::NOT_FOUND, "bob's desk");
    let r = call!(app, post, &ta, nodes(work.id), json!({"kind": "task", "title": "x", "target_desk_id": archive.id}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "tasks have no target");
    let portal: Node = json_of!(app, post, &ta, nodes(work.id), json!({"kind": "portal", "title": "", "target_desk_id": archive.id}));
    assert_eq!((portal.kind, portal.title.as_str(), portal.target_desk_id), (NodeKind::Portal, "Archive", Some(archive.id)));
    let r = call!(app, post, &ta, nodes(work.id), json!({"kind": "portal", "title": "", "target_desk_id": archive.id}));
    assert_eq!(r.status(), StatusCode::CONFLICT, "a second link to the same desk");
    let r = call!(app, patch, &ta, format!("/api/nodes/{}", portal.id), json!({"kind": "task"}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "a portal stays a portal");

    // x -> done -> y, plus a relation y ~ done
    let mk = |t: &str| json!({"title": t});
    let x: Node = json_of!(app, post, &ta, nodes(work.id), mk("x"));
    let done: Node = json_of!(app, post, &ta, nodes(work.id), mk("done"));
    let y: Node = json_of!(app, post, &ta, nodes(work.id), mk("y"));
    for (f, t, k) in [(x.id, done.id, "depends_on"), (done.id, y.id, "depends_on"), (y.id, done.id, "relates_to")] {
        assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": f, "to": t, "kind": k})).status(), StatusCode::CREATED);
    }

    // bob cannot move alice's cards, nor through alice's portal
    let r = call!(app, post, &tb, format!("/api/nodes/{}/move", done.id), json!({"portal": portal.id}));
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    // only onto portals
    let r = call!(app, post, &ta, format!("/api/nodes/{}/move", done.id), json!({"portal": x.id}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // default (portal): connections attach to the portal
    let me: Me = json_of!(app, get, &ta, "/api/me", json!({}));
    assert_eq!(me.move_links, MoveLinks::Portal);
    let moved: Node = json_of!(app, post, &ta, format!("/api/nodes/{}/move", done.id), json!({"portal": portal.id}));
    assert_eq!((moved.desk_id, moved.x, moved.y), (archive.id, done.x, done.y));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", work.id), json!({}));
    assert!(snap.nodes.iter().all(|n| n.id != done.id));
    let mut got: Vec<(i64, i64, EdgeKind)> = snap.edges.iter().map(|e| (e.from, e.to, e.kind)).collect();
    got.sort_by_key(|e| (e.0, e.1, e.2.as_str()));
    let mut want = vec![
        (x.id, portal.id, EdgeKind::DependsOn),
        // portal -> y depends_on, and y ~ portal; nothing closes a cycle here
        (portal.id, y.id, EdgeKind::DependsOn),
        (y.id, portal.id, EdgeKind::RelatesTo),
    ];
    want.sort_by_key(|e| (e.0, e.1, e.2.as_str()));
    assert_eq!(got, want);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", archive.id), json!({}));
    assert_eq!(snap.nodes.iter().map(|n| n.id).collect::<Vec<_>>(), vec![done.id]);
    assert!(snap.edges.is_empty());

    // desk list counts cards
    let desks: Vec<Desk> = json_of!(app, get, &ta, "/api/desks", json!({}));
    let count = |id: i64| desks.iter().find(|d| d.id == id).and_then(|d| d.cards);
    assert_eq!((count(work.id), count(archive.id)), (Some(3), Some(1)));
    assert_eq!(count(bobs.id), None, "only own desks");

    // y depends on w: redirected, "y depends on the portal" would close a cycle
    // (the portal depends on y), so it becomes a relation, which already exists
    let w: Node = json_of!(app, post, &ta, nodes(work.id), mk("w"));
    assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": y.id, "to": w.id})).status(), StatusCode::CREATED);
    let _: Node = json_of!(app, post, &ta, format!("/api/nodes/{}/move", w.id), json!({"portal": portal.id}));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", work.id), json!({}));
    let around_y: Vec<_> = snap.edges.iter().filter(|e| e.from == y.id || e.to == y.id).map(|e| (e.from, e.to, e.kind)).collect();
    assert_eq!(around_y.len(), 2, "{around_y:?}");
    assert!(!snap.edges.iter().any(|e| (e.from, e.to, e.kind) == (y.id, portal.id, EdgeKind::DependsOn)));

    // "both": a portal back on Archive gets the connection there, and card links on both sides
    let me: Me = json_of!(app, patch, &ta, "/api/me", json!({"move_links": "both"}));
    assert_eq!(me.move_links, MoveLinks::Both);
    let back: Node = json_of!(app, post, &ta, nodes(archive.id), json!({"kind": "portal", "title": "", "target_desk_id": work.id}));
    let z: Node = json_of!(app, post, &ta, nodes(work.id), mk("z"));
    assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": z.id, "to": x.id})).status(), StatusCode::CREATED);
    let _: Node = json_of!(app, post, &ta, format!("/api/nodes/{}/move", z.id), json!({"portal": portal.id}));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", archive.id), json!({}));
    assert!(snap.edges.iter().any(|e| (e.from, e.to) == (z.id, back.id)), "z depends on the portal back to Work");
    let links: Vec<(&str, Option<&str>)> = snap.refs.iter().filter(|r| r.node_id == z.id).map(|r| (r.key.as_str(), r.title.as_deref())).collect();
    assert_eq!(links, vec![(format!("#{}", x.id).as_str(), Some("x (Work)"))]);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", work.id), json!({}));
    assert!(snap.edges.iter().any(|e| (e.from, e.to) == (portal.id, x.id)), "the portal depends on x");
    let r = snap.refs.iter().find(|r| r.node_id == x.id).expect("x links to z");
    assert_eq!((r.kind, r.url.clone(), r.title.as_deref()), (RefKind::Card, format!("/node/{}", z.id), Some("z (Archive)")));

    // a session already on the target desk cannot move there
    let created: Value = json_of!(app, post, &ta, "/api/tokens", json!({"name": "m", "machine": "laptop"}));
    let mt = created["secret"].as_str().unwrap().to_string();
    let s: Session = json_of!(app, post, &mt, "/api/sessions/report", json!({"agent": "claude", "external_id": "s"}));
    let sw: Node = json_of!(app, post, &ta, nodes(work.id), json!({"kind": "session", "title": "", "session_id": s.id}));
    let _: Node = json_of!(app, post, &ta, nodes(archive.id), json!({"kind": "session", "title": "", "session_id": s.id}));
    let r = call!(app, post, &ta, format!("/api/nodes/{}/move", sw.id), json!({"portal": portal.id}));
    assert_eq!(r.status(), StatusCode::CONFLICT);
    // portals do not move
    let r = call!(app, post, &ta, format!("/api/nodes/{}/move", portal.id), json!({"portal": portal.id}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // card links by hand: #id, own cards only, not itself
    let r: Ref = json_of!(app, post, &ta, format!("/api/nodes/{}/refs", y.id), json!({"url": format!("#{}", done.id)}));
    assert_eq!((r.kind, r.title.as_deref()), (RefKind::Card, Some("done (Archive)")));
    let r = call!(app, post, &ta, format!("/api/nodes/{}/refs", y.id), json!({"url": format!("#{}", y.id)}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let bn: Node = json_of!(app, post, &tb, nodes(bobs.id), mk("bob's"));
    let r = call!(app, post, &ta, format!("/api/nodes/{}/refs", y.id), json!({"url": format!("#{}", bn.id)}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // hide done is a desk setting; renaming still needs the version
    let d: Desk = json_of!(app, patch, &ta, format!("/api/desks/{}", work.id), json!({"hide_done": true}));
    assert!(d.hide_done);
    let r = call!(app, patch, &ta, format!("/api/desks/{}", work.id), json!({"name": "Work!"}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let d: Desk = json_of!(app, patch, &ta, format!("/api/desks/{}", work.id), json!({"name": "Work!", "version": d.version}));
    assert!(d.hide_done && d.name == "Work!");

    // bug and feature cards; kinds switch freely among the plain ones
    let bug: Node = json_of!(app, post, &ta, nodes(work.id), json!({"title": "crash", "kind": "bug"}));
    assert_eq!(bug.kind, NodeKind::Bug);
    let f: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", bug.id), json!({"kind": "feature"}));
    assert_eq!(f.kind, NodeKind::Feature);
    let r = call!(app, patch, &ta, format!("/api/nodes/{}", bug.id), json!({"kind": "portal"}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // hiding a card is independent of its status; showing hidden cards is a desk setting
    let c: Node = json_of!(app, post, &ta, nodes(work.id), json!({"title": "Later"}));
    assert!(!c.hidden);
    let c: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", c.id), json!({"hidden": true}));
    assert!(c.hidden && c.status == NodeStatus::Todo);
    let c: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", c.id), json!({"status": "done"}));
    assert!(c.hidden && c.status == NodeStatus::Done);
    let r = call!(app, patch, &tb, format!("/api/nodes/{}", c.id), json!({"hidden": false}));
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let d: Desk = json_of!(app, patch, &ta, format!("/api/desks/{}", work.id), json!({"show_hidden": true}));
    assert!(d.show_hidden && d.hide_done);

    // deleting a desk removes the portals leading to it
    assert_eq!(call!(app, delete, &ta, format!("/api/desks/{}", archive.id), json!({})).status(), StatusCode::NO_CONTENT);
    let r = call!(app, get, &ta, format!("/api/nodes/{}", portal.id), json!({}));
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
}

/// Edges of a desk as (from title, kind, to title), sorted.
macro_rules! edge_names {
    ($app:expr, $tok:expr, $desk:expr) => {{
        let snap: DeskSnapshot = json_of!($app, get, $tok, format!("/api/desks/{}/snapshot", $desk), json!({}));
        let title = |id: i64| snap.nodes.iter().find(|n| n.id == id).map(|n| n.title.clone()).unwrap_or_else(|| format!("?{id}"));
        let mut v: Vec<(String, String, String)> = snap.edges.iter().map(|e| (title(e.from), e.kind.to_string(), title(e.to))).collect();
        v.sort();
        v
    }};
}

fn names(v: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
    let mut v: Vec<_> = v.iter().map(|(a, k, b)| (a.to_string(), k.to_string(), b.to_string())).collect();
    v.sort();
    v
}

#[actix_web::test]
async fn connections_come_back_when_cards_meet_again() {
    let (db, ta, _tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let nodes = |d: i64| format!("/api/desks/{d}/nodes");
    let edges = |d: i64| format!("/api/desks/{d}/edges");
    let mv = |n: i64| format!("/api/nodes/{n}/move");

    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let archive: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Archive"}));
    let old: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Old"}));
    let portal = |d: &Desk, to: &Desk| json!({"kind": "portal", "title": "", "target_desk_id": to.id, "x": 0, "y": d.id * 7});
    let to_archive: Node = json_of!(app, post, &ta, nodes(work.id), portal(&work, &archive));
    let back: Node = json_of!(app, post, &ta, nodes(archive.id), portal(&archive, &work));
    let mk = |t: &str| json!({"title": t});
    let a: Node = json_of!(app, post, &ta, nodes(work.id), mk("a"));
    let b: Node = json_of!(app, post, &ta, nodes(work.id), mk("b"));
    let c: Node = json_of!(app, post, &ta, nodes(work.id), mk("c"));
    for (f, t, k) in [(a.id, b.id, "depends_on"), (c.id, b.id, "relates_to")] {
        assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": f, "to": t, "kind": k})).status(), StatusCode::CREATED);
    }

    // a leaves: its connection goes through the desk links on both sides
    let _: Node = json_of!(app, post, &ta, mv(a.id), json!({"portal": to_archive.id}));
    assert_eq!(edge_names!(app, &ta, work.id), names(&[("Archive", "depends_on", "b"), ("c", "relates_to", "b")]));
    assert_eq!(edge_names!(app, &ta, archive.id), names(&[("a", "depends_on", "Work")]));

    // b follows: a and b are connected again, the stand-ins are gone
    let _: Node = json_of!(app, post, &ta, mv(b.id), json!({"portal": to_archive.id}));
    assert_eq!(edge_names!(app, &ta, archive.id), names(&[("a", "depends_on", "b"), ("Work", "relates_to", "b")]));
    assert_eq!(edge_names!(app, &ta, work.id), names(&[("c", "relates_to", "Archive")]));

    // and back again: b returns to c; a connection to the desk link drawn by
    // hand is not a stand-in and stays
    assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": c.id, "to": to_archive.id, "kind": "depends_on"})).status(), StatusCode::CREATED);
    let _: Node = json_of!(app, post, &ta, mv(b.id), json!({"portal": back.id}));
    assert_eq!(
        edge_names!(app, &ta, work.id),
        names(&[("Archive", "depends_on", "b"), ("c", "relates_to", "b"), ("c", "depends_on", "Archive")])
    );
    assert_eq!(edge_names!(app, &ta, archive.id), names(&[("a", "depends_on", "Work")]));

    // with card links: they go away when the cards meet again
    let _: Me = json_of!(app, patch, &ta, "/api/me", json!({"move_links": "reference"}));
    let _: Node = json_of!(app, post, &ta, mv(c.id), json!({"portal": to_archive.id}));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", archive.id), json!({}));
    assert_eq!(snap.refs.iter().filter(|r| r.node_id == c.id && r.kind == RefKind::Card).count(), 1);
    let _: Node = json_of!(app, post, &ta, mv(b.id), json!({"portal": to_archive.id}));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", archive.id), json!({}));
    assert!(snap.refs.iter().all(|r| r.kind != RefKind::Card), "{:?}", snap.refs);
    assert_eq!(edge_names!(app, &ta, archive.id), names(&[("a", "depends_on", "b"), ("c", "relates_to", "b")]));
    assert_eq!(edge_names!(app, &ta, work.id), vec![]);

    // a third desk: a card connected (through a desk link) to a card on Old
    // keeps that through Archive's link to Old, never a link-to-link arrow
    let _: Me = json_of!(app, patch, &ta, "/api/me", json!({"move_links": "portal"}));
    let w_old: Node = json_of!(app, post, &ta, nodes(work.id), portal(&work, &old));
    let a_old: Node = json_of!(app, post, &ta, nodes(archive.id), portal(&archive, &old));
    let d: Node = json_of!(app, post, &ta, nodes(work.id), mk("d"));
    let e: Node = json_of!(app, post, &ta, nodes(work.id), mk("e"));
    assert_eq!(call!(app, post, &ta, edges(work.id), json!({"from": d.id, "to": e.id, "kind": "depends_on"})).status(), StatusCode::CREATED);
    let _: Node = json_of!(app, post, &ta, mv(e.id), json!({"portal": w_old.id}));
    let _: Node = json_of!(app, post, &ta, mv(d.id), json!({"portal": to_archive.id}));
    let arch = edge_names!(app, &ta, archive.id);
    assert!(arch.contains(&("d".into(), "depends_on".into(), "Old".into())), "{arch:?}");
    assert!(edge_names!(app, &ta, work.id).iter().all(|(f, _, t)| !(f == "Archive" && t == "Old")));
    // d and e meet on Old: connected again
    let _: Node = json_of!(app, post, &ta, mv(d.id), json!({"portal": a_old.id}));
    assert_eq!(edge_names!(app, &ta, old.id), names(&[("d", "depends_on", "e")]));
}

#[actix_web::test]
async fn moving_to_a_desk_from_a_list() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let nodes = |d: i64| format!("/api/desks/{d}/nodes");
    let mv = |n: i64| format!("/api/nodes/{n}/move");
    let remote = |n: i64| format!("/api/nodes/{n}/remote-links");

    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let later: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Later"}));
    let archive: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Archive"}));
    let mk = |t: &str| json!({"title": t});
    let a: Node = json_of!(app, post, &ta, nodes(work.id), mk("a"));
    let b: Node = json_of!(app, post, &ta, nodes(work.id), mk("b"));
    let r = call!(app, post, &ta, format!("/api/desks/{}/edges", work.id), json!({"from": a.id, "to": b.id}));
    assert_eq!(r.status(), StatusCode::CREATED);

    assert_eq!(call!(app, post, &ta, mv(a.id), json!({"desk": work.id})).status(), StatusCode::BAD_REQUEST, "same desk");
    assert_eq!(call!(app, post, &ta, mv(a.id), json!({})).status(), StatusCode::BAD_REQUEST, "nowhere");
    assert_eq!(call!(app, post, &tb, mv(a.id), json!({"desk": later.id})).status(), StatusCode::NOT_FOUND);

    // no desk link to Later on Work: nothing on the desks, only remembered
    let moved: Node = json_of!(app, post, &ta, mv(a.id), json!({"desk": later.id}));
    assert_eq!(moved.desk_id, later.id);
    assert_eq!(edge_names!(app, &ta, work.id), vec![]);
    assert_eq!(edge_names!(app, &ta, later.id), vec![]);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", later.id), json!({}));
    assert!(snap.refs.is_empty());
    let la: Vec<RemoteLink> = json_of!(app, get, &ta, remote(a.id), json!({}));
    let lb: Vec<RemoteLink> = json_of!(app, get, &ta, remote(b.id), json!({}));
    assert_eq!((la.len(), lb.len()), (1, 1));
    assert_eq!((la[0].node_id, la[0].desk.as_str(), la[0].outgoing, la[0].kind), (b.id, "Work", true, EdgeKind::DependsOn));
    assert_eq!((lb[0].node_id, lb[0].desk.as_str(), lb[0].outgoing), (a.id, "Later", false));
    assert_eq!(call!(app, get, &tb, remote(a.id), json!({})).status(), StatusCode::NOT_FOUND);

    // b follows: connected again, nothing left to list
    let _: Node = json_of!(app, post, &ta, mv(b.id), json!({"desk": later.id}));
    assert_eq!(edge_names!(app, &ta, later.id), names(&[("a", "depends_on", "b")]));
    let la: Vec<RemoteLink> = json_of!(app, get, &ta, remote(a.id), json!({}));
    assert!(la.is_empty());

    // with a desk link to the target: as if dropped on it (setting: portal)
    let _: Node = json_of!(app, post, &ta, nodes(later.id), json!({"kind": "portal", "title": "", "target_desk_id": archive.id}));
    let _: Node = json_of!(app, post, &ta, mv(a.id), json!({"desk": archive.id}));
    assert_eq!(edge_names!(app, &ta, later.id), names(&[("Archive", "depends_on", "b")]));
    let lb: Vec<RemoteLink> = json_of!(app, get, &ta, remote(b.id), json!({}));
    assert_eq!(lb.len(), 1);

    // forgetting: it does not come back
    assert_eq!(call!(app, delete, &tb, format!("/api/remote-links/{}", lb[0].id), json!({})).status(), StatusCode::NOT_FOUND);
    assert_eq!(call!(app, delete, &ta, format!("/api/remote-links/{}", lb[0].id), json!({})).status(), StatusCode::NO_CONTENT);
    let _: Node = json_of!(app, post, &ta, mv(b.id), json!({"desk": archive.id}));
    assert_eq!(edge_names!(app, &ta, archive.id), vec![]);
}

#[actix_web::test]
async fn batch_move_keeps_internal_edges_and_rejects_the_whole_selection() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let source: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Source"}));
    let target: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Target"}));
    let nodes = format!("/api/desks/{}/nodes", source.id);
    let edges = format!("/api/desks/{}/edges", source.id);
    let source_snapshot = format!("/api/desks/{}/snapshot", source.id);
    let target_snapshot = format!("/api/desks/{}/snapshot", target.id);
    let portal: Node = json_of!(app, post, &ta, nodes, json!({
        "kind": "portal", "title": "", "target_desk_id": target.id
    }));
    let a: Node = json_of!(app, post, &ta, nodes, json!({"title": "a", "x": 20}));
    let b: Node = json_of!(app, post, &ta, nodes, json!({"title": "b", "x": 320}));
    let c: Node = json_of!(app, post, &ta, nodes, json!({"title": "c"}));
    let internal: Edge = json_of!(app, post, &ta, edges, json!({"from": a.id, "to": b.id}));
    let _: Edge = json_of!(app, post, &ta, edges, json!({"from": b.id, "to": c.id}));

    let rejected = call!(app, post, &ta, "/api/nodes/move", json!({
        "ids": [a.id, portal.id], "portal": portal.id
    }));
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    // Fail the second card write after the first card and its edges have been updated.
    db.execute_unprepared(&format!(
        "CREATE TRIGGER reject_batch_move BEFORE UPDATE OF desk_id ON nodes
         WHEN OLD.id = {} BEGIN SELECT RAISE(ABORT, 'test move failure'); END",
        b.id
    )).await.unwrap();
    let failed = call!(app, post, &ta, "/api/nodes/move", json!({
        "ids": [a.id, b.id], "portal": portal.id
    }));
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    db.execute_unprepared("DROP TRIGGER reject_batch_move").await.unwrap();
    let before: DeskSnapshot = json_of!(app, get, &ta, source_snapshot, json!({}));
    assert_eq!(before.nodes.len(), 4);
    assert_eq!(before.edges.len(), 2);
    assert!(before.edges.contains(&internal));
    let empty: DeskSnapshot = json_of!(app, get, &ta, target_snapshot, json!({}));
    assert!(empty.nodes.is_empty());
    assert!(empty.edges.is_empty());

    let moved: Vec<Node> = json_of!(app, post, &ta, "/api/nodes/move", json!({
        "ids": [a.id, b.id], "portal": portal.id
    }));
    assert_eq!(moved.iter().map(|n| (n.id, n.desk_id, n.x)).collect::<Vec<_>>(),
        vec![(a.id, target.id, a.x), (b.id, target.id, b.x)]);
    let there: DeskSnapshot = json_of!(app, get, &ta, target_snapshot, json!({}));
    assert_eq!(there.edges.len(), 1);
    let edge = &there.edges[0];
    assert_eq!((edge.id, edge.from, edge.to, edge.kind), (internal.id, a.id, b.id, internal.kind));
    let here: DeskSnapshot = json_of!(app, get, &ta, source_snapshot, json!({}));
    assert_eq!(here.edges.len(), 1);
    assert_eq!((here.edges[0].from, here.edges[0].to), (portal.id, c.id));
}
