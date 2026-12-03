mod common;

use actix_web::{App, body::MessageBody, http::StatusCode, test};
use nomd_common::api::*;
use nomd_server::configure;
use serde_json::json;

macro_rules! app {
    ($state:expr) => {
        test::init_service(App::new().app_data($state.clone()).configure(configure)).await
    };
}

fn auth(token: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {token}"))
}

#[actix_web::test]
async fn desk_node_edge_flow() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&ta))
        .set_json(json!({"name": "work"})).to_request();
    let desk: Desk = test::call_and_read_body_json(&app, req).await;

    let mut ids = vec![];
    for (i, t) in ["a", "b", "c"].iter().enumerate() {
        let req = test::TestRequest::post().uri(&format!("/api/desks/{}/nodes", desk.id))
            .insert_header(auth(&ta))
            .set_json(json!({"title": t, "x": i as f64 * 100.0, "y": 0.0})).to_request();
        let n: Node = test::call_and_read_body_json(&app, req).await;
        assert_eq!(n.status, NodeStatus::Todo);
        ids.push(n.id);
    }

    // a -> b -> c
    for (from, to) in [(ids[0], ids[1]), (ids[1], ids[2])] {
        let req = test::TestRequest::post().uri(&format!("/api/desks/{}/edges", desk.id))
            .insert_header(auth(&ta)).set_json(json!({"from": from, "to": to})).to_request();
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CREATED);
    }

    // c -> a closes a cycle
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/edges", desk.id))
        .insert_header(auth(&ta)).set_json(json!({"from": ids[2], "to": ids[0]})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    // but relates_to is fine
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/edges", desk.id))
        .insert_header(auth(&ta))
        .set_json(json!({"from": ids[2], "to": ids[0], "kind": "relates_to"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CREATED);
    // duplicates are rejected
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/edges", desk.id))
        .insert_header(auth(&ta)).set_json(json!({"from": ids[0], "to": ids[1]})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CONFLICT);

    // bob sees nothing of alice's desk
    for uri in [format!("/api/desks/{}/snapshot", desk.id), format!("/api/nodes/{}", ids[0])] {
        let req = test::TestRequest::get().uri(&uri).insert_header(auth(&tb)).to_request();
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);
    }
    let req = test::TestRequest::get().uri("/api/desks").insert_header(auth(&tb)).to_request();
    let desks: Vec<Desk> = test::call_and_read_body_json(&app, req).await;
    assert!(desks.is_empty());

    // deleting b removes its edges
    let req = test::TestRequest::delete().uri(&format!("/api/nodes/{}", ids[1]))
        .insert_header(auth(&ta)).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NO_CONTENT);

    let req = test::TestRequest::get().uri(&format!("/api/desks/{}/snapshot", desk.id))
        .insert_header(auth(&ta)).to_request();
    let snap: DeskSnapshot = test::call_and_read_body_json(&app, req).await;
    assert_eq!(snap.nodes.len(), 2);
    assert_eq!(snap.edges.len(), 1);
    assert_eq!(snap.edges[0].kind, EdgeKind::RelatesTo);
}

#[actix_web::test]
async fn optimistic_concurrency() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&ta))
        .set_json(json!({"name": "work"})).to_request();
    let desk: Desk = test::call_and_read_body_json(&app, req).await;
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/nodes", desk.id))
        .insert_header(auth(&ta)).set_json(json!({"title": "x"})).to_request();
    let n: Node = test::call_and_read_body_json(&app, req).await;
    assert_eq!(n.version, 1);

    let uri = format!("/api/nodes/{}", n.id);
    let req = test::TestRequest::patch().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"version": 1, "title": "first", "status": "doing"})).to_request();
    let n2: Node = test::call_and_read_body_json(&app, req).await;
    assert_eq!((n2.version, n2.title.as_str(), n2.status), (2, "first", NodeStatus::Doing));

    // a stale edit is rejected
    let req = test::TestRequest::patch().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"version": 1, "title": "second"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CONFLICT);

    // moves without version always apply
    let req = test::TestRequest::patch().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"x": 10.5, "y": -3.0})).to_request();
    let n3: Node = test::call_and_read_body_json(&app, req).await;
    assert_eq!((n3.x, n3.y, n3.version, n3.title.as_str()), (10.5, -3.0, 3, "first"));

    // invalid values
    for body in [json!({"color": "red; background: url(x)"}), json!({"title": "  "}), json!({"w": 1.0})] {
        let req = test::TestRequest::patch().uri(&uri).insert_header(auth(&ta)).set_json(body).to_request();
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    }
}

#[actix_web::test]
async fn changes_are_published_with_origin() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&ta))
        .set_json(json!({"name": "work"})).to_request();
    let desk: Desk = test::call_and_read_body_json(&app, req).await;

    let mut rx = state.bus.subscribe(1);
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/nodes", desk.id))
        .insert_header(auth(&ta)).insert_header((ORIGIN_HEADER, "tab-1"))
        .set_json(json!({"title": "x"})).to_request();
    let n: Node = test::call_and_read_body_json(&app, req).await;

    let ev = rx.try_recv().unwrap();
    assert_eq!(ev.origin.as_deref(), Some("tab-1"));
    assert_eq!(ev.change, Change::Node(n));
}

#[actix_web::test]
async fn event_stream_starts_with_hello() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::get().uri("/api/events").insert_header(auth(&ta)).to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.headers().get("content-type").unwrap(), "text/event-stream");

    let mut body = Box::pin(resp.into_body());
    let chunk = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await.unwrap().unwrap();
    let text = String::from_utf8(chunk.to_vec()).unwrap();
    let data = text.strip_prefix("data: ").unwrap().trim();
    assert_eq!(serde_json::from_str::<ServerEvent>(data).unwrap(), ServerEvent::Hello);

    // the next message is a published change
    let mut rx_probe = state.bus.subscribe(1); // keeps the channel alive for the check below
    state.bus.publish(1, ChangeEvent { origin: None, change: Change::DeskDeleted { id: 7 } });
    let chunk = std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await.unwrap().unwrap();
    let text = String::from_utf8(chunk.to_vec()).unwrap();
    let data = text.strip_prefix("data: ").unwrap().trim();
    assert!(matches!(
        serde_json::from_str::<ServerEvent>(data).unwrap(),
        ServerEvent::Change(ev) if matches!(ev.change, Change::DeskDeleted { id: 7 })
    ));
    assert!(rx_probe.try_recv().is_ok());
}

#[actix_web::test]
async fn references() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&ta))
        .set_json(json!({"name": "work"})).to_request();
    let desk: Desk = test::call_and_read_body_json(&app, req).await;
    let req = test::TestRequest::post().uri(&format!("/api/desks/{}/nodes", desk.id))
        .insert_header(auth(&ta)).set_json(json!({"title": "x"})).to_request();
    let n: Node = test::call_and_read_body_json(&app, req).await;
    let uri = format!("/api/nodes/{}/refs", n.id);

    let req = test::TestRequest::post().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"url": "https://github.com/a/b/pull/7/files"})).to_request();
    let r: Ref = test::call_and_read_body_json(&app, req).await;
    assert_eq!((r.kind, r.key.as_str(), r.desk_id), (RefKind::GithubPr, "a/b#7", desk.id));

    // same link again (normalized) is a conflict, bad links are rejected
    let req = test::TestRequest::post().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"url": "https://github.com/a/b/pull/7"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CONFLICT);
    let req = test::TestRequest::post().uri(&uri).insert_header(auth(&ta))
        .set_json(json!({"url": "javascript:alert(1)"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    // bob cannot add to or delete from alice's node
    let req = test::TestRequest::post().uri(&uri).insert_header(auth(&tb))
        .set_json(json!({"url": "https://example.com"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);
    let req = test::TestRequest::delete().uri(&format!("/api/refs/{}", r.id)).insert_header(auth(&tb)).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);

    let req = test::TestRequest::get().uri(&format!("/api/desks/{}/snapshot", desk.id))
        .insert_header(auth(&ta)).to_request();
    let snap: DeskSnapshot = test::call_and_read_body_json(&app, req).await;
    // (fetched in the background: without a connection for github.com, nothing is filled in)
    let keys: Vec<_> = snap.refs.iter().map(|x| (x.id, x.key.as_str(), x.fetch_error.as_deref(), x.title.as_deref())).collect();
    assert_eq!(keys, [(r.id, "a/b#7", None, None)]);

    let req = test::TestRequest::delete().uri(&format!("/api/refs/{}", r.id)).insert_header(auth(&ta)).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NO_CONTENT);
}

#[actix_web::test]
async fn pinned_desks_come_first() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let mut ids = vec![];
    for name in ["alpha", "beta", "gamma"] {
        let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&ta))
            .set_json(json!({"name": name})).to_request();
        let d: Desk = test::call_and_read_body_json(&app, req).await;
        assert!(!d.pinned);
        ids.push(d.id);
    }

    // pinning is a setting: no version needed
    let req = test::TestRequest::patch().uri(&format!("/api/desks/{}", ids[2])).insert_header(auth(&ta))
        .set_json(json!({"pinned": true})).to_request();
    let d: Desk = test::call_and_read_body_json(&app, req).await;
    assert!(d.pinned && d.name == "gamma");

    let names = |list: Vec<Desk>| list.into_iter().map(|d| (d.name, d.pinned)).collect::<Vec<_>>();
    let req = test::TestRequest::get().uri("/api/desks").insert_header(auth(&ta)).to_request();
    let list: Vec<Desk> = test::call_and_read_body_json(&app, req).await;
    assert_eq!(names(list), [("gamma".into(), true), ("alpha".into(), false), ("beta".into(), false)]);

    // others cannot pin it
    let req = test::TestRequest::patch().uri(&format!("/api/desks/{}", ids[0])).insert_header(auth(&tb))
        .set_json(json!({"pinned": true})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);

    // unpinning puts it back in place
    let req = test::TestRequest::patch().uri(&format!("/api/desks/{}", ids[2])).insert_header(auth(&ta))
        .set_json(json!({"pinned": false})).to_request();
    let d: Desk = test::call_and_read_body_json(&app, req).await;
    assert!(!d.pinned);
    let req = test::TestRequest::get().uri("/api/desks").insert_header(auth(&ta)).to_request();
    let list: Vec<Desk> = test::call_and_read_body_json(&app, req).await;
    assert_eq!(names(list), [("alpha".into(), false), ("beta".into(), false), ("gamma".into(), false)]);
}
