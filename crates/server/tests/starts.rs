mod common;

use actix_web::{App, http::StatusCode, test};
use nomd_common::api::*;
use nomd_server::configure;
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

macro_rules! machine {
    ($app:expr, $user:expr, $pw:expr, $name:expr) => {{
        let c: CreatedToken = json_of!($app, post, "", "/api/auth/machine-login",
            json!({"username": $user, "password": $pw, "machine": $name}));
        c.secret
    }};
}

const SID: &str = "6f1c2a8e-0b4d-4c1e-9a7b-3d2e1f0a9b8c";

#[actix_web::test]
async fn handing_off_a_card_to_another_agent_and_machine() {
    let (db, ta, _) = common::db_with_users().await;
    let app = app!(common::state(&db));
    let laptop = machine!(app, "alice", "correct horse", "laptop");
    let server = machine!(app, "alice", "correct horse", "server");
    let desk: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let card: Node = json_of!(app, post, &ta, format!("/api/desks/{}/nodes", desk.id),
        json!({"title": "Fix login", "body": "Safari only"}));
    let node = format!("/api/nodes/{}", card.id);
    let start = format!("{node}/start");
    let report = "/api/sessions/report";
    let note = format!("Keep the patch in progress. {} End of handoff.", "x".repeat(2200));
    let source: Session = json_of!(app, post, &laptop, report,
        json!({"agent": "claude", "external_id": SID, "summary": note, "recap": "Older recap"}));
    let _: Node = json_of!(app, patch, &ta, node, json!({"session": source.id}));

    let handoff = json!({"agent": "codex", "from_session": source.id});
    let ticket: StartTicket = json_of!(app, post, &server, start, &handoff);
    assert!(ticket.prompt.contains("Safari only"));
    assert!(ticket.prompt.contains(&note));
    assert!(!ticket.prompt.contains("Older recap"));
    assert_eq!(call!(app, post, &server, start, &handoff).status(), StatusCode::CONFLICT);
    let hash = nomd_common::start::prompt_hash(&ticket.prompt);
    let next = json!({"agent": "codex", "external_id": "replacement", "event": "prompt", "prompt_hash": hash});

    let _: Session = json_of!(app, post, &laptop, report, &next);
    let pending: Node = json_of!(app, get, &ta, node, json!({}));
    assert_eq!(pending.session_id, Some(source.id));
    let replacement: Session = json_of!(app, post, &server, report, &next);
    let handed_off: Node = json_of!(app, get, &ta, node, json!({}));
    assert_eq!(handed_off.session_id, Some(replacement.id));
    assert_eq!(handed_off.body, "Safari only");
    assert_eq!(call!(app, post, &server, start, &handoff).status(), StatusCode::CONFLICT);
    let old: Session = json_of!(app, get, &ta, format!("/api/sessions/{}", source.id), json!({}));
    assert_eq!(old.summary.as_deref(), Some(note.as_str()));

    let replacement_uri = format!("/api/sessions/{}", replacement.id);
    let _: Session = json_of!(app, post, &server, report,
        json!({"agent": "codex", "external_id": replacement.external_id, "recap": "The new agent's recap"}));
    let ticket: StartTicket = json_of!(app, post, &laptop, start,
        json!({"agent": "claude", "from_session": replacement.id}));
    assert!(ticket.prompt.contains("The new agent's recap"));
    assert_eq!(call!(app, delete, &ta, replacement_uri, json!({})).status(), StatusCode::NO_CONTENT);
    let _: Session = json_of!(app, post, &laptop, report,
        json!({"agent": "claude", "external_id": "late-session", "start_token": ticket.token}));
    let detached: Node = json_of!(app, get, &ta, node, json!({}));
    assert_eq!(detached.session_id, None);
}

#[actix_web::test]
async fn starting_a_session_for_a_card() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let laptop = machine!(app, "alice", "correct horse", "laptop");
    let other = machine!(app, "alice", "correct horse", "server");
    let bobs = machine!(app, "bob", "battery staple", "bobs");

    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let nodes = format!("/api/desks/{}/nodes", work.id);
    let cause: Node = json_of!(app, post, &ta, nodes, json!({"title": "Find the cause", "status": "done"}));
    let fix: Node = json_of!(app, post, &ta, nodes, json!({"title": "Fix login", "kind": "bug", "body": "Safari only"}));
    let r = call!(app, post, &ta, format!("/api/desks/{}/edges", work.id), json!({"from": fix.id, "to": cause.id}));
    assert_eq!(r.status(), StatusCode::CREATED);
    let _: Value = json_of!(app, post, &ta, format!("/api/nodes/{}/refs", fix.id), json!({"url": "https://github.com/o/r/issues/5"}));
    let start = |n: i64| format!("/api/nodes/{n}/start");
    let report = |ext: &str| json!({"agent": "claude", "external_id": ext, "event": "start"});

    // only from machines, only own cards
    assert_eq!(call!(app, post, &ta, start(fix.id), json!({"agent": "claude"})).status(), StatusCode::BAD_REQUEST);
    assert_eq!(call!(app, post, &bobs, start(fix.id), json!({"agent": "claude"})).status(), StatusCode::NOT_FOUND);
    assert_eq!(call!(app, post, &laptop, start(fix.id), json!({"agent": "claude", "session_id": "nope"})).status(), StatusCode::BAD_REQUEST);

    // a start: the card is doing, the prompt has the card and what it depends on
    let t: StartTicket = json_of!(app, post, &laptop, start(fix.id), json!({"agent": "claude", "session_id": SID}));
    assert!(t.prompt.contains("Fix login") && t.prompt.contains("Safari only") && t.prompt.contains("Find the cause"));
    assert!(t.prompt.contains("https://github.com/o/r/issues/5"), "{}", t.prompt);
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", fix.id), json!({}));
    assert_eq!(n.status, NodeStatus::Doing);

    // while it comes up, a second start is refused
    let r = call!(app, post, &laptop, start(fix.id), json!({"agent": "claude"}));
    assert_eq!(r.status(), StatusCode::CONFLICT);

    // the same id from another machine does not take the card
    let _: Session = json_of!(app, post, &other, "/api/sessions/report", report(SID));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", fix.id), json!({}));
    assert_eq!(n.session_id, None);

    // the session with the preset id does: the card keeps id, kind and connections
    let s: Session = json_of!(app, post, &laptop, "/api/sessions/report", report(SID));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", fix.id), json!({}));
    assert_eq!((n.session_id, n.kind, n.title.as_str()), (Some(s.id), NodeKind::Bug, "Fix login"));
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", work.id), json!({}));
    assert_eq!(snap.edges.len(), 1);
    assert_eq!(snap.refs.len(), 1);
    let s: Session = json_of!(app, get, &ta, format!("/api/sessions/{}", s.id), json!({}));
    assert!(s.seen_at.is_some(), "on a desk: out of the inbox");

    // starting it again: refused, with how to resume
    let r = call!(app, post, &laptop, start(fix.id), json!({"agent": "claude"}));
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let body: Value = test::read_body_json(r).await;
    let msg = body["error"].as_str().unwrap_or_default().to_string();
    assert!(msg.contains(&format!("nomd resume {}", s.id)) && msg.contains("--force"), "{body}");

    // --force with a token (agents without a preset id): the card follows the new session
    let t: StartTicket = json_of!(app, post, &laptop, start(fix.id), json!({"agent": "codex", "force": true}));
    let s2: Session = json_of!(app, post, &laptop, "/api/sessions/report",
        json!({"agent": "codex", "external_id": "thread-2", "event": "start", "start_token": t.token}));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", fix.id), json!({}));
    assert_eq!(n.session_id, Some(s2.id));
    let old: Session = json_of!(app, get, &ta, format!("/api/sessions/{}", s.id), json!({}));
    assert!(old.seen_at.is_none(), "the old session is back in the inbox");
    // the token is used up
    let s3: Session = json_of!(app, post, &laptop, "/api/sessions/report",
        json!({"agent": "codex", "external_id": "thread-3", "event": "start", "start_token": t.token}));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", fix.id), json!({}));
    assert_eq!(n.session_id, Some(s2.id));

    // started twice (--force while the first had not come up yet): the
    // first one's start was replaced, so only the second takes the card
    let plain: Node = json_of!(app, post, &ta, nodes, json!({"title": "Docs"}));
    let t1: StartTicket = json_of!(app, post, &laptop, start(plain.id), json!({"agent": "codex"}));
    let t2: StartTicket = json_of!(app, post, &laptop, start(plain.id), json!({"agent": "codex", "force": true}));
    let late: Session = json_of!(app, post, &laptop, "/api/sessions/report",
        json!({"agent": "codex", "external_id": "thread-late", "start_token": t1.token, "event": "start"}));
    let s4: Session = json_of!(app, post, &laptop, "/api/sessions/report",
        json!({"agent": "codex", "external_id": "thread-4", "start_token": t2.token, "event": "start"}));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", plain.id), json!({}));
    assert_eq!(n.session_id, Some(s4.id));
    let late: Session = json_of!(app, get, &ta, format!("/api/sessions/{}", late.id), json!({}));
    assert!(late.seen_at.is_none(), "the other one stays in the inbox");

    // a session dropped on a card makes it its card
    let later: Node = json_of!(app, post, &ta, nodes, json!({"title": "Later"}));
    let n: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", later.id), json!({"session": s3.id}));
    assert_eq!((n.session_id, n.kind), (Some(s3.id), NodeKind::Task));
    let r = call!(app, patch, &ta, format!("/api/nodes/{}", later.id), json!({"session": s4.id}));
    assert_eq!(r.status(), StatusCode::CONFLICT, "has one already");
    let r = call!(app, patch, &tb, format!("/api/nodes/{}", later.id), json!({"session": s3.id}));
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    // kinds stay switchable on cards with a session, but not into a session card
    let n: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", later.id), json!({"kind": "feature"}));
    assert_eq!(n.kind, NodeKind::Feature);
    let r = call!(app, patch, &ta, format!("/api/nodes/{}", later.id), json!({"kind": "session"}));
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // desk links cannot be started
    let archive: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Archive"}));
    let link: Node = json_of!(app, post, &ta, nodes, json!({"kind": "portal", "title": "", "target_desk_id": archive.id}));
    assert_eq!(call!(app, post, &laptop, start(link.id), json!({"agent": "claude"})).status(), StatusCode::BAD_REQUEST);

    // deleting a session: its card stays what it was, without the session
    assert_eq!(call!(app, delete, &ta, format!("/api/sessions/{}", s3.id), json!({})).status(), StatusCode::NO_CONTENT);
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", later.id), json!({}));
    assert_eq!((n.session_id, n.kind), (None, NodeKind::Feature));
}

/// Codex runs its hooks in a shared daemon that doesn't see the start's
/// environment: the session is recognized by its first prompt.
#[actix_web::test]
async fn matched_by_the_first_prompt() {
    use nomd_entity::card_start;
    use nomd_server::sea_orm::{EntityTrait, QueryFilter, ColumnTrait, ActiveModelTrait, IntoActiveModel, Set};
    let (db, ta, _tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let laptop = machine!(app, "alice", "correct horse", "laptop");
    let other = machine!(app, "alice", "correct horse", "server");

    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let nodes = format!("/api/desks/{}/nodes", work.id);
    let card: Node = json_of!(app, post, &ta, nodes, json!({"title": "Show ongoing work", "body": "the last prompt"}));
    let t: StartTicket = json_of!(app, post, &laptop, format!("/api/nodes/{}/start", card.id), json!({"agent": "codex"}));
    let hash = nomd_common::start::prompt_hash(&t.prompt);
    let report = |ext: &str, hash: &str| json!({"agent": "codex", "external_id": ext, "event": "prompt", "prompt_hash": hash});

    // the session starts without the token; another machine, another prompt: nothing
    let _: Session = json_of!(app, post, &laptop, "/api/sessions/report", json!({"agent": "codex", "external_id": "s-1", "event": "start:startup"}));
    let _: Session = json_of!(app, post, &other, "/api/sessions/report", report("s-x", &hash));
    let _: Session = json_of!(app, post, &laptop, "/api/sessions/report", report("s-1", &nomd_common::start::prompt_hash("hello")));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", card.id), json!({}));
    assert_eq!(n.session_id, None);
    // its first prompt (whitespace as the terminal left it) takes the card
    let typed = t.prompt.replace('\n', "\r\n");
    let s: Session = json_of!(app, post, &laptop, "/api/sessions/report", report("s-1", &nomd_common::start::prompt_hash(&typed)));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", card.id), json!({}));
    assert_eq!(n.session_id, Some(s.id));
    // used up: the same prompt in another session doesn't move the card
    let _: Session = json_of!(app, post, &laptop, "/api/sessions/report", report("s-2", &hash));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", card.id), json!({}));
    assert_eq!(n.session_id, Some(s.id));

    // too late: a start is recognized by its prompt only for a while
    let late: Node = json_of!(app, post, &ta, nodes, json!({"title": "Later"}));
    let t: StartTicket = json_of!(app, post, &laptop, format!("/api/nodes/{}/start", late.id), json!({"agent": "codex"}));
    let start = card_start::Entity::find().filter(card_start::Column::NodeId.eq(late.id)).one(&db).await.unwrap().unwrap();
    let mut am = start.into_active_model();
    am.created_at = Set(time::OffsetDateTime::now_utc() - time::Duration::minutes(11));
    am.update(&db).await.unwrap();
    let _: Session = json_of!(app, post, &laptop, "/api/sessions/report", report("s-3", &nomd_common::start::prompt_hash(&t.prompt)));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", late.id), json!({}));
    assert_eq!(n.session_id, None);
}

/// A session card on the desk, dropped on another card: merged into it.
#[actix_web::test]
async fn session_card_dropped_on_a_card() {
    let (db, ta, _tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let laptop = machine!(app, "alice", "correct horse", "laptop");
    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let nodes = format!("/api/desks/{}/nodes", work.id);
    let edges = format!("/api/desks/{}/edges", work.id);
    let snapshot = format!("/api/desks/{}/snapshot", work.id);

    let s: Session = json_of!(app, post, &laptop, "/api/sessions/report", json!({"agent": "codex", "external_id": "t-1", "event": "start"}));
    let sc: Node = json_of!(app, post, &ta, nodes, json!({"kind": "session", "title": "", "session_id": s.id}));
    let task: Node = json_of!(app, post, &ta, nodes, json!({"title": "Show ongoing work"}));
    let dep: Node = json_of!(app, post, &ta, nodes, json!({"title": "Inbox"}));
    let elsewhere: Node = json_of!(app, post, &ta, nodes, json!({"title": "Notes"}));
    // the session card: a dependency the task has too, one of its own, one to the task
    for (from, to) in [(sc.id, dep.id), (task.id, dep.id), (elsewhere.id, sc.id), (sc.id, task.id)] {
        let _: Edge = json_of!(app, post, &ta, edges, json!({"from": from, "to": to, "kind": "depends_on"}));
    }
    for (n, url) in [(sc.id, "https://github.com/o/r/issues/1"), (sc.id, "https://github.com/o/r/issues/2"), (task.id, "https://github.com/o/r/issues/1")] {
        let _: Ref = json_of!(app, post, &ta, format!("/api/nodes/{n}/refs"), json!({"url": url}));
    }
    let _: Ref = json_of!(app, post, &ta, format!("/api/nodes/{}/refs", elsewhere.id), json!({"url": format!("#{}", sc.id)}));

    let n: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", task.id), json!({"session": s.id}));
    assert_eq!((n.session_id, n.kind, n.title.as_str()), (Some(s.id), NodeKind::Task, "Show ongoing work"));
    assert_eq!(call!(app, get, &ta, format!("/api/nodes/{}", sc.id), json!({})).status(), StatusCode::NOT_FOUND);

    let snap: DeskSnapshot = json_of!(app, get, &ta, snapshot, json!({}));
    let mut e: Vec<(i64, i64)> = snap.edges.iter().map(|e| (e.from, e.to)).collect();
    e.sort();
    let mut want = vec![(task.id, dep.id), (elsewhere.id, task.id)];
    want.sort();
    assert_eq!(e, want, "connections moved, without duplicates or a loop");
    let mut r: Vec<(i64, String)> = snap.refs.iter().map(|r| (r.node_id, r.key.clone())).collect();
    r.sort();
    let mut want = vec![(task.id, "o/r#1".to_string()), (task.id, "o/r#2".to_string()), (elsewhere.id, format!("#{}", task.id))];
    want.sort();
    assert_eq!(r, want, "references moved, card links follow");

    // a card with a session of its own (not a session card) isn't merged
    let s2: Session = json_of!(app, post, &laptop, "/api/sessions/report", json!({"agent": "codex", "external_id": "t-2", "event": "start"}));
    let other: Node = json_of!(app, post, &ta, nodes, json!({"title": "Other"}));
    let _: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", other.id), json!({"session": s2.id}));
    let r = call!(app, patch, &ta, format!("/api/nodes/{}", dep.id), json!({"session": s2.id}));
    assert_eq!(r.status(), StatusCode::CONFLICT);
}

/// opencode is started with a preset session id of its own format.
#[actix_web::test]
async fn opencode_session_ids() {
    let (db, ta, _tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let laptop = machine!(app, "alice", "correct horse", "laptop");
    let work: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let card: Node = json_of!(app, post, &ta, format!("/api/desks/{}/nodes", work.id), json!({"title": "Port it"}));
    let start = format!("/api/nodes/{}/start", card.id);
    for bad in ["ses_", "ses_a b", "ses_a;rm", "xyz_0123"] {
        let r = call!(app, post, &laptop, start, json!({"agent": "opencode", "session_id": bad}));
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
    let sid = "ses_0f3e7d1f2a114b2c9a436b8e6f1c2a52";
    let _: StartTicket = json_of!(app, post, &laptop, start, json!({"agent": "opencode", "session_id": sid}));
    let s: Session = json_of!(app, post, &laptop, "/api/sessions/report", json!({"agent": "opencode", "external_id": sid, "event": "prompt"}));
    let n: Node = json_of!(app, get, &ta, format!("/api/nodes/{}", card.id), json!({}));
    assert_eq!(n.session_id, Some(s.id));
}
