mod common;

use actix_web::{App, http::StatusCode, test};
use nomd_common::api::*;
use nomd_server::configure;
use serde_json::json;
use time::{Duration, OffsetDateTime};

macro_rules! app {
    ($state:expr) => {
        test::init_service(App::new().app_data($state.clone()).configure(configure)).await
    };
}

fn auth(token: &str) -> (&'static str, String) {
    ("authorization", format!("Bearer {token}"))
}

#[actix_web::test]
async fn machine_login_and_reports() {
    let (db, user_token, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    // wrong password
    let req = test::TestRequest::post().uri("/api/auth/machine-login")
        .set_json(json!({"username": "alice", "password": "nope", "machine": "laptop"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::UNAUTHORIZED);

    let req = test::TestRequest::post().uri("/api/auth/machine-login")
        .set_json(json!({"username": "alice", "password": "correct horse", "machine": "laptop", "hostname": "laptop.local"}))
        .to_request();
    let created: CreatedToken = test::call_and_read_body_json(&app, req).await;
    assert_eq!(created.machine.name, "laptop");
    let token = created.secret;

    // a token without machine cannot report
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&user_token))
        .set_json(json!({"agent": "claude", "external_id": "abc"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);

    let mut rx = state.bus.subscribe(1);
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({
            "agent": "claude", "external_id": "abc", "cwd": "/src/nomd", "git_branch": "main",
            "event": "prompt", "prompt": "Implement the session tracking\nwith details",
            "resume_cmd": "claude --resume abc"
        }))
        .to_request();
    let s: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s.title.as_deref(), Some("Implement the session tracking"));
    assert_eq!((s.machine.as_str(), s.state), ("laptop", SessionState::Active));
    assert!(matches!(rx.try_recv().unwrap().change, Change::Session(ref x) if x.id == s.id));

    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({
            "agent": "claude", "external_id": "abc", "event": "todos", "activity": "Editing files",
            "todos": [{"content": "schema", "status": "completed"}, {"content": "api", "status": "in_progress"}, {"content": "ui"}]
        }))
        .to_request();
    let s2: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s2.id, s.id);
    assert_eq!(s2.todo_progress(), (1, 3));
    assert_eq!(s2.activity.as_deref(), Some("Editing files"));
    assert_eq!(s2.title, s.title, "later prompts do not rename the session");

    // a late report from the offline queue does not override newer state
    let late = OffsetDateTime::now_utc() - Duration::minutes(10);
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "ended", "todos": [], "at": rfc3339(late)}))
        .to_request();
    let s3: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s3.state, SessionState::Active);
    assert_eq!(s3.todos.len(), 3);
    assert_eq!(s3.activity.as_deref(), Some("Editing files"));

    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "ended", "event": "end"}))
        .to_request();
    let s4: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s4.state, SessionState::Ended);
    assert_eq!(s4.activity, None);

    // a finished turn ending with a question: shows the question
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "follow_up", "last_message": "Shall I commit?"}))
        .to_request();
    let follow_up: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!((follow_up.state, follow_up.activity.as_deref()), (SessionState::FollowUp, Some("Shall I commit?")));

    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "waiting", "last_message": "Which suite?"}))
        .to_request();
    let waiting: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(waiting.activity.as_deref(), Some("Which suite?"));

    let finished = || test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "event": "tool_finished"}))
        .to_request();
    let waiting: Session = test::call_and_read_body_json(&app, finished()).await;
    assert_eq!(waiting.state, SessionState::Waiting);
    assert_eq!(waiting.activity.as_deref(), Some("Which suite?"));

    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "waiting", "activity": APPROVAL_NEEDED}))
        .to_request();
    let _: Session = test::call_and_read_body_json(&app, req).await;
    let active: Session = test::call_and_read_body_json(&app, finished()).await;
    assert_eq!((active.state, active.activity), (SessionState::Active, None));

    // the last message: kept until the next one, a late one does not replace it;
    // without a recap it is what the session shows once the agent stopped
    let msg = |text: &str, at| {
        test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
            .set_json(json!({"agent": "claude", "external_id": "abc", "state": "idle", "event": "stop", "last_message": text, "at": rfc3339(at)}))
            .to_request()
    };
    let m: Session = test::call_and_read_body_json(&app, msg("Done: the schema.", OffsetDateTime::now_utc())).await;
    assert_eq!(m.last_message.as_deref(), Some("Done: the schema."));
    assert!(m.last_message_at.is_some());
    let last = m.last_state().unwrap();
    assert_eq!((last.label, last.text), ("Last message", "Done: the schema."));
    let m: Session = test::call_and_read_body_json(&app, msg("An older message", late)).await;
    assert_eq!(m.last_message.as_deref(), Some("Done: the schema."));
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "state": "active", "prompt": "next"})).to_request();
    let m: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(m.last_message.as_deref(), Some("Done: the schema."), "kept while working");
    assert_eq!(m.last_state(), None, "but not shown while the agent works");

    let active = |text, written_at| {
        test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
            .set_json(json!({"agent": "claude", "external_id": "abc", "state": "active", "last_message": text, "last_message_at": rfc3339(written_at)}))
            .to_request()
    };
    let written_at = OffsetDateTime::now_utc();
    let m: Session = test::call_and_read_body_json(&app, active("Checking the API.", written_at)).await;
    assert_eq!(m.last_message_at, Some(written_at));
    let m: Session = test::call_and_read_body_json(&app, active("An old transcript entry", late)).await;
    assert_eq!(m.last_message.as_deref(), Some("Checking the API."));

    let report_summary = |text, at| {
        test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
            .set_json(json!({"agent": "claude", "external_id": "abc", "summary": text, "event": "summary", "at": rfc3339(at)}))
            .to_request()
    };
    let summary_at = written_at - Duration::seconds(1);
    let s: Session = test::call_and_read_body_json(&app, report_summary("Ready for review", summary_at)).await;
    assert_eq!(s.summary.as_deref(), Some("Ready for review"));
    assert_eq!(s.summary_at, Some(summary_at));
    assert_eq!(s.last_message_at, Some(written_at));
    let s: Session = test::call_and_read_body_json(&app, report_summary("Earlier handoff", late)).await;
    assert_eq!(s.summary.as_deref(), Some("Ready for review"));
    assert_eq!(s.summary_at, Some(summary_at));

    // recaps: the newest one wins, a repeated or older one changes nothing
    let t1 = OffsetDateTime::now_utc() - Duration::minutes(5);
    let recap = |text: &str, at| {
        test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
            .set_json(json!({"agent": "claude", "external_id": "abc", "recap": text, "recap_at": rfc3339(at)}))
            .to_request()
    };
    let r: Session = test::call_and_read_body_json(&app, recap("Schema done; next: the API.", t1)).await;
    assert_eq!(r.recap.as_deref(), Some("Schema done; next: the API."));
    assert_eq!(r.recap_at, Some(t1));
    let r: Session = test::call_and_read_body_json(&app, recap("An older recap", t1 - Duration::minutes(1))).await;
    assert_eq!(r.recap.as_deref(), Some("Schema done; next: the API."));
    let r: Session = test::call_and_read_body_json(&app, recap("API done.", OffsetDateTime::now_utc())).await;
    assert_eq!(r.recap.as_deref(), Some("API done."));
    assert_eq!(r.last_state().map(|l| l.label), Some("Last known state"), "a recap wins over the last message");
    // reports without a recap keep it
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token))
        .set_json(json!({"agent": "claude", "external_id": "abc", "event": "stop"})).to_request();
    let r: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(r.recap.as_deref(), Some("API done."));

    // the same external id on another machine is another session
    let req = test::TestRequest::post().uri("/api/auth/machine-login")
        .set_json(json!({"username": "alice", "password": "correct horse", "machine": "desktop"}))
        .to_request();
    let other: CreatedToken = test::call_and_read_body_json(&app, req).await;
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&other.secret))
        .set_json(json!({"agent": "claude", "external_id": "abc"})).to_request();
    let s5: Session = test::call_and_read_body_json(&app, req).await;
    assert_ne!(s5.id, s.id);

    let req = test::TestRequest::get().uri("/api/sessions").insert_header(auth(&user_token)).to_request();
    let all: Vec<Session> = test::call_and_read_body_json(&app, req).await;
    assert_eq!(all.len(), 2);

    // invalid input
    for body in [json!({"agent": "bad agent!", "external_id": "x"}), json!({"agent": "claude", "external_id": ""})] {
        let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&token)).set_json(body).to_request();
        assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    }
}

#[actix_web::test]
async fn session_nodes() {
    let (db, user_token, bob_token) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);

    let req = test::TestRequest::post().uri("/api/auth/machine-login")
        .set_json(json!({"username": "alice", "password": "correct horse", "machine": "laptop"})).to_request();
    let created: CreatedToken = test::call_and_read_body_json(&app, req).await;
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&created.secret))
        .set_json(json!({"agent": "codex", "external_id": "s1", "title": "Refactor"})).to_request();
    let s: Session = test::call_and_read_body_json(&app, req).await;

    let req = test::TestRequest::post().uri("/api/desks").insert_header(auth(&user_token))
        .set_json(json!({"name": "work"})).to_request();
    let desk: Desk = test::call_and_read_body_json(&app, req).await;
    let nodes_uri = format!("/api/desks/{}/nodes", desk.id);

    assert_eq!(s.seen_at, None, "a new session is unseen");
    let req = test::TestRequest::post().uri(&nodes_uri).insert_header(auth(&user_token))
        .set_json(json!({"kind": "session", "session_id": s.id, "title": ""})).to_request();
    let n: Node = test::call_and_read_body_json(&app, req).await;
    // placing it on a desk marks it seen
    let s_uri = format!("/api/sessions/{}", s.id);
    let get_s = || test::TestRequest::get().uri(&s_uri).insert_header(auth(&user_token)).to_request();
    let placed: Session = test::call_and_read_body_json(&app, get_s()).await;
    let seen_at = placed.seen_at.expect("seen once placed");
    // it stays seen when the agent continues
    let req = test::TestRequest::post().uri("/api/sessions/report").insert_header(auth(&created.secret))
        .set_json(json!({"agent": "codex", "external_id": "s1", "state": "active", "prompt": "more"})).to_request();
    let again: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(again.seen_at, Some(seen_at));
    // un-tick and tick by hand; not for bob
    let seen = |v: bool, tok: &str| test::TestRequest::patch().uri(&s_uri).insert_header(auth(tok))
        .set_json(json!({"seen": v})).to_request();
    let r: Session = test::call_and_read_body_json(&app, seen(false, &user_token)).await;
    assert_eq!(r.seen_at, None);
    let r: Session = test::call_and_read_body_json(&app, seen(true, &user_token)).await;
    assert!(r.seen_at.is_some());
    assert_eq!(test::call_service(&app, seen(false, &bob_token)).await.status(), StatusCode::NOT_FOUND);
    assert_eq!((n.kind, n.session_id, n.title.as_str()), (NodeKind::Session, Some(s.id), "Refactor"));

    // once per desk
    let req = test::TestRequest::post().uri(&nodes_uri).insert_header(auth(&user_token))
        .set_json(json!({"kind": "session", "session_id": s.id, "title": ""})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::CONFLICT);
    // kind and session must match
    let req = test::TestRequest::post().uri(&nodes_uri).insert_header(auth(&user_token))
        .set_json(json!({"kind": "task", "session_id": s.id, "title": "x"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    let req = test::TestRequest::patch().uri(&format!("/api/nodes/{}", n.id)).insert_header(auth(&user_token))
        .set_json(json!({"kind": "task"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::BAD_REQUEST);
    // bob cannot see or use alice's session
    let req = test::TestRequest::get().uri(&format!("/api/sessions/{}", s.id)).insert_header(auth(&bob_token)).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);

    // the summary can be edited and removed, by its owner only
    let s_uri = format!("/api/sessions/{}", s.id);
    let req = test::TestRequest::patch().uri(&s_uri).insert_header(auth(&bob_token))
        .set_json(json!({"summary": "mine now"})).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NOT_FOUND);
    let req = test::TestRequest::patch().uri(&s_uri).insert_header(auth(&user_token))
        .set_json(json!({"summary": "  Halfway; next: tests  "})).to_request();
    let s2: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s2.summary.as_deref(), Some("Halfway; next: tests"));
    let summary_at = s2.summary_at.unwrap();
    let req = test::TestRequest::patch().uri(&s_uri).insert_header(auth(&user_token))
        .set_json(json!({"state": "idle"})).to_request();
    let s2: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s2.summary.as_deref(), Some("Halfway; next: tests"), "other updates keep it");
    assert_eq!(s2.summary_at, Some(summary_at));
    let req = test::TestRequest::patch().uri(&s_uri).insert_header(auth(&user_token))
        .set_json(json!({"summary": ""})).to_request();
    let s2: Session = test::call_and_read_body_json(&app, req).await;
    assert_eq!(s2.summary, None);
    assert!(s2.summary_at.is_some_and(|at| at >= summary_at));

    // deleting the session turns the node into a task
    let req = test::TestRequest::delete().uri(&format!("/api/sessions/{}", s.id)).insert_header(auth(&user_token)).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::NO_CONTENT);
    let req = test::TestRequest::get().uri(&format!("/api/nodes/{}", n.id)).insert_header(auth(&user_token)).to_request();
    let n2: Node = test::call_and_read_body_json(&app, req).await;
    assert_eq!((n2.kind, n2.session_id), (NodeKind::Task, None));
    assert!(n2.version > n.version);
}

fn rfc3339(t: OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339).unwrap()
}
