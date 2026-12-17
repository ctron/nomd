//! GitHub/JIRA connections against a mock of both APIs.

mod common;

use actix_web::{App, HttpRequest, HttpResponse, HttpServer, http::StatusCode, test, web};
use nomd_common::api::*;
use nomd_server::{configure, service};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use time::OffsetDateTime;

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

// ---------------------------------------------------------------- the mock

#[derive(Default)]
struct Mock {
    /// "o/r/7" → issue
    github: HashMap<String, Value>,
    /// repositories only visible with a token
    private: HashSet<String>,
    /// "jira1/KEY-1" → issue
    jira: HashMap<String, Value>,
    rate_limited: bool,
    queued_pr: Option<u64>,
    /// head sha → (check runs, commit statuses); PR "o/r/4" has head sha "o-r-4"
    checks: HashMap<String, (Value, Value)>,
    /// (path, Authorization header)
    requests: Vec<(String, Option<String>)>,
    /// (path, jql) of JIRA searches
    searches: Vec<(String, String)>,
}

type Shared = Arc<Mutex<Mock>>;

fn gh_issue(repo: &str, n: u64, title: &str, extra: Value) -> Value {
    let mut v = json!({
        "html_url": format!("https://github.com/{repo}/issues/{n}"), "number": n, "title": title,
        "state": "open", "labels": [], "assignee": null
    });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

fn jira_issue(key: &str, summary: &str, category: &str) -> Value {
    json!({"key": key, "fields": {
        "summary": summary, "issuetype": {"name": "Bug"},
        "status": {"name": if category == "done" { "Closed" } else { "In Progress" }, "statusCategory": {"key": category}},
        "assignee": {"displayName": "Jane Doe"}
    }})
}

/// The query string of a search.
fn q(query: &str) -> String {
    form_urlencoded::Serializer::new(String::new()).append_pair("q", query).finish()
}

const GOOD: &str = "Bearer good";

async fn mock(req: HttpRequest, body: web::Bytes, m: web::Data<Shared>) -> HttpResponse {
    let path = req.path().to_string();
    let authz = req.headers().get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string);
    let mut m = m.lock().unwrap();
    m.requests.push((path.clone(), authz.clone()));
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let bad_token = authz.as_deref().is_some_and(|a| a != GOOD && !a.starts_with("Basic "));
    if bad_token {
        return HttpResponse::Unauthorized().json(json!({"message": "Bad credentials"}));
    }
    match segs.as_slice() {
        ["gh", ..] if m.rate_limited => HttpResponse::Forbidden()
            .insert_header(("x-ratelimit-remaining", "0"))
            .insert_header(("x-ratelimit-reset", (OffsetDateTime::now_utc().unix_timestamp() + 3600).to_string()))
            .json(json!({"message": "API rate limit exceeded"})),
        ["gh", "graphql"] if authz.as_deref() == Some(GOOD) => {
            let query: Value = serde_json::from_slice(&body).unwrap();
            let number = query["variables"]["number"].as_u64().unwrap();
            HttpResponse::Ok().json(json!({
                "data": {"repository": {"pullRequest": {"isInMergeQueue": m.queued_pr == Some(number)}}}
            }))
        }
        ["gh", "user"] => HttpResponse::Ok().json(json!({"login": "alice-gh"})),
        ["gh", "rate_limit"] => HttpResponse::Ok().json(json!({"resources": {"core": {"remaining": 59}}})),
        ["gh", "repos", o, r, "issues", n] => {
            let repo = format!("{o}/{r}");
            if m.private.contains(&repo) && authz.is_none() {
                return HttpResponse::NotFound().json(json!({"message": "Not Found"}));
            }
            match m.github.get(&format!("{repo}/{n}")) {
                Some(v) => HttpResponse::Ok().json(v),
                None => HttpResponse::NotFound().json(json!({"message": "Not Found"})),
            }
        }
        ["gh", "repos", o, r, "pulls", n] => HttpResponse::Ok().json(json!({"head": {"sha": format!("{o}-{r}-{n}")}})),
        ["gh", "repos", _, _, "commits", sha, what] => match (m.checks.get(*sha), *what) {
            (Some((runs, _)), "check-runs") => HttpResponse::Ok().json(runs),
            (Some((_, statuses)), "status") => HttpResponse::Ok().json(statuses),
            _ => HttpResponse::NotFound().json(json!({"message": "Not Found"})),
        },
        ["gh", "search", "issues"] => {
            let items: Vec<&Value> = m.github.values().collect();
            HttpResponse::Ok().json(json!({"total_count": items.len(), "items": items}))
        }
        [inst, "rest", "api", "2", "issue", key] => match m.jira.get(&format!("{inst}/{key}")) {
            Some(v) => HttpResponse::Ok().json(v),
            None => HttpResponse::NotFound().json(json!({"errorMessages": ["Issue does not exist"]})),
        },
        ["jiracloud", "rest", "api", "2", "search"] => HttpResponse::Gone().json(json!({
            "errorMessages": ["The requested API has been removed. Please migrate to the /rest/api/3/search/jql API."]
        })),
        [inst, "rest", "api", "2", "search", ..] => {
            let q: Value = serde_json::from_slice(&body).unwrap();
            m.searches.push((path.clone(), q["jql"].as_str().unwrap().to_string()));
            let prefix = format!("{inst}/");
            let issues: Vec<&Value> =
                m.jira.iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(_, v)| v).collect();
            HttpResponse::Ok().json(json!({"issues": issues}))
        }
        [_, "rest", "api", "2", "myself"] => HttpResponse::Ok().json(json!({"displayName": "Alice A."})),
        [_, "rest", "api", "2", "serverInfo"] => HttpResponse::Ok().json(json!({"serverTitle": "Public JIRA"})),
        _ => HttpResponse::NotFound().finish(),
    }
}

/// The mock's address.
fn start_mock(m: Shared) -> String {
    let data = web::Data::new(m);
    let server = HttpServer::new(move || App::new().app_data(data.clone()).default_service(web::to(mock)))
        .workers(1)
        .bind(("127.0.0.1", 0))
        .unwrap();
    let addr = server.addrs()[0];
    actix_web::rt::spawn(server.run());
    format!("http://{addr}")
}

/// Let background fetches finish.
async fn settle() {
    actix_web::rt::time::sleep(Duration::from_millis(300)).await;
}

fn count(m: &Shared, prefix: &str) -> usize {
    m.lock().unwrap().requests.iter().filter(|(p, _)| p.starts_with(prefix)).count()
}

// ---------------------------------------------------------------- tests

#[actix_web::test]
async fn fetching_referenced_issues() {
    let (db, ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let m: Shared = Arc::default();
    {
        let mut m = m.lock().unwrap();
        m.github.insert("o/r/1".into(), gh_issue("o/r", 1, "Crash on start", json!({"labels": [{"name": "bug"}]})));
        m.github.insert(
            "o/r/2".into(),
            gh_issue("o/r", 2, "Fix crash", json!({
                "html_url": "https://github.com/o/r/pull/2", "state": "closed",
                "pull_request": {"merged_at": "2026-11-01T10:00:00Z"}, "assignee": {"login": "alice-gh"}
            })),
        );
        m.github.insert("secret/r/3".into(), gh_issue("secret/r", 3, "Hidden", json!({})));
        m.private.insert("secret/r".into());
        m.jira.insert("jira1/ONE-1".into(), jira_issue("ONE-1", "First instance", "indeterminate"));
        m.jira.insert("jira2/TWO-1".into(), jira_issue("TWO-1", "Second instance", "done"));
    }
    let mock = start_mock(m.clone());

    // connections: the secret is never sent back, bob sees none of alice's
    let r = call!(app, post, &ta, "/api/integrations", json!({
        "kind": "github", "auth": "token", "secret": "good", "api_url": format!("{mock}/gh")
    }));
    assert_eq!(r.status(), StatusCode::CREATED);
    let body = test::read_body(r).await;
    assert!(!String::from_utf8_lossy(&body).contains("good"));
    let gh: Integration = serde_json::from_slice(&body).unwrap();
    assert_eq!((gh.name.as_str(), gh.base_url.as_str(), gh.has_secret, gh.account.as_deref(), gh.last_error.as_deref()),
        ("GitHub", "https://github.com", true, Some("alice-gh"), None));
    assert_eq!(gh.default_query.as_deref(), Some("is:open assignee:@me"));
    assert_eq!(call!(app, post, &ta, "/api/integrations", json!({"kind": "github", "auth": "token", "secret": "x"})).status(),
        StatusCode::CONFLICT, "one per host");
    assert_eq!(call!(app, post, &ta, "/api/integrations", json!({"kind": "jira", "auth": "token"})).status(),
        StatusCode::BAD_REQUEST, "no address, no token");
    for (n, inst) in [("one", "jira1"), ("two", "jira2")] {
        let r = call!(app, post, &ta, "/api/integrations", json!({
            "kind": "jira", "base_url": format!("https://jira-{n}.example.com/"), "auth": "basic",
            "username": "alice@example.com", "secret": "tok", "api_url": format!("{mock}/{inst}")
        }));
        assert_eq!(r.status(), StatusCode::CREATED);
    }
    let bobs: Vec<Integration> = json_of!(app, get, &tb, "/api/integrations", json!(null));
    assert!(bobs.is_empty());
    assert_eq!(call!(app, patch, &tb, format!("/api/integrations/{}", gh.id), json!({"name": "x"})).status(), StatusCode::NOT_FOUND);
    assert_eq!(call!(app, delete, &tb, format!("/api/integrations/{}", gh.id), json!(null)).status(), StatusCode::NOT_FOUND);

    let desk: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let card: Node = json_of!(app, post, &ta, format!("/api/desks/{}/nodes", desk.id), json!({"title": "Crash"}));
    let refs_uri = format!("/api/nodes/{}/refs", card.id);
    for url in [
        "o/r#2",                                          // short form: turns out to be a merged PR
        "https://github.com/o/r/issues/1",
        "https://jira-two.example.com/browse/TWO-1",      // matched to the second instance by host
        "https://jira-other.example.com/browse/XX-1",     // no connection: left alone
        "https://github.com/o/r/issues/99",               // not there
    ] {
        assert_eq!(call!(app, post, &ta, refs_uri, json!({"url": url})).status(), StatusCode::CREATED, "{url}");
    }
    let refs: Vec<Ref> = json_of!(app, post, &ta, format!("{refs_uri}/refresh"), json!(null));
    let got: Vec<_> = refs
        .iter()
        .map(|r| (r.kind, r.key.as_str(), r.title.as_deref(), r.state.as_deref(), r.status, r.assignee.as_deref(), r.fetch_error.as_deref()))
        .collect();
    assert_eq!(got, [
        (RefKind::GithubPr, "o/r#2", Some("Fix crash"), Some("merged"), Some(RefStatus::Closed), Some("alice-gh"), None),
        (RefKind::GithubIssue, "o/r#1", Some("Crash on start"), Some("open"), Some(RefStatus::Open), None, None),
        (RefKind::Jira, "TWO-1", Some("Second instance"), Some("Closed"), Some(RefStatus::Closed), Some("Jane Doe"), None),
        (RefKind::Jira, "XX-1", None, None, None, None, None),
        (RefKind::GithubIssue, "o/r#99", None, None, None, None, Some("not found (or no access)")),
    ]);
    assert_eq!(refs[0].url, "https://github.com/o/r/pull/2");
    {
        let m = m.lock().unwrap();
        assert!(m.requests.iter().filter(|(p, _)| p.starts_with("/gh/repos")).all(|(_, a)| a.as_deref() == Some(GOOD)));
        assert!(m.requests.iter().any(|(p, a)| p.starts_with("/jira2/") && a.as_deref().is_some_and(|a| a.starts_with("Basic "))));
        assert!(!m.requests.iter().any(|(p, _)| p.contains("XX-1")));
    }

    // refused credentials: the connection is marked and not used until it changes
    settle().await;
    let r: Integration = json_of!(app, patch, &ta, format!("/api/integrations/{}", gh.id), json!({"secret": "bad"}));
    assert!(r.last_error.as_deref().unwrap().contains("Bad credentials"), "{r:?}");
    settle().await;
    let before = count(&m, "/gh/repos");
    let refs: Vec<Ref> = json_of!(app, post, &ta, format!("{refs_uri}/refresh"), json!(null));
    assert!(refs[1].fetch_error.as_deref().unwrap().contains("credentials refused"));
    assert_eq!(refs[1].title.as_deref(), Some("Crash on start"), "what was fetched before stays");
    assert_eq!(count(&m, "/gh/repos"), before, "not asked again");
    let r: Integration = json_of!(app, patch, &ta, format!("/api/integrations/{}", gh.id), json!({"secret": "good"}));
    assert_eq!(r.last_error, None);
    settle().await;

    // search: items referenced already are marked; import makes cards
    let items: Vec<ImportItem> =
        json_of!(app, get, &ta, format!("/api/integrations/{}/search?q=is%3Aopen", gh.id), json!(null));
    let mut seen: Vec<_> = items.iter().map(|i| (i.key.as_str(), i.on_desk.as_ref().map(|d| d.name.as_str()))).collect();
    seen.sort();
    assert_eq!(seen, [("o/r#1", Some("Work")), ("o/r#2", Some("Work")), ("secret/r#3", None)]);
    let inbox: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Inbox"}));
    let import = format!("/api/desks/{}/import", inbox.id);
    let imported: Imported = json_of!(app, post, &ta, import, json!({
        "urls": ["https://github.com/secret/r/issues/3", "https://github.com/o/r/issues/1",
                 "https://jira-one.example.com/browse/ONE-1"],
        "x": 100.0, "y": 50.0
    }));
    assert_eq!(imported.refs.len(), 2);
    let got: Vec<_> = imported.nodes.iter().map(|n| (n.title.as_str(), n.kind, n.status, n.x, n.y)).collect();
    assert_eq!(got, [
        ("#3 Hidden", NodeKind::Task, NodeStatus::Todo, 100.0, 50.0),
        ("ONE-1: First instance", NodeKind::Bug, NodeStatus::Doing, 100.0 + DEFAULT_NODE_W + 40.0, 50.0),
    ]);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", inbox.id), json!(null));
    let mut refs: Vec<_> = snap.refs.iter().map(|r| (r.key.as_str(), r.title.as_deref(), r.status)).collect();
    refs.sort_by_key(|r| r.0);
    assert_eq!(refs, [("ONE-1", Some("First instance"), Some(RefStatus::Active)), ("secret/r#3", Some("Hidden"), Some(RefStatus::Open))]);
    let again: Imported = json_of!(app, post, &ta, import, json!({"urls": ["https://github.com/secret/r/issues/3"]}));
    assert!(again.nodes.is_empty(), "already on a card");
    assert_eq!(call!(app, post, &tb, import, json!({"urls": []})).status(), StatusCode::NOT_FOUND);
    assert_eq!(call!(app, post, &ta, import, json!({"urls": ["https://example.com/x"]})).status(), StatusCode::BAD_REQUEST);

    // the background refresh: open cards after the interval, done cards daily
    settle().await;
    let now = OffsetDateTime::now_utc();
    assert_eq!(service::ref_sync::refresh_stale(&state, now).await.unwrap(), 0, "all fresh");
    let _: Node = json_of!(app, patch, &ta, format!("/api/nodes/{}", card.id), json!({"status": "done", "version": card.version}));
    let later = now + time::Duration::minutes(16);
    // the two imported cards (inbox; one of them is "doing"); the done card's five wait
    assert_eq!(service::ref_sync::refresh_stale(&state, later).await.unwrap(), 2);
    assert_eq!(service::ref_sync::refresh_stale(&state, now + time::Duration::hours(25)).await.unwrap(), 7);
}

#[actix_web::test]
async fn ci_of_open_prs() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let m: Shared = Arc::default();
    let pr = |n: u64, extra: Value| {
        let mut v = gh_issue("o/r", n, "A PR", json!({"html_url": format!("https://github.com/o/r/pull/{n}"), "pull_request": {"merged_at": null}}));
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    let runs = |status: &str, conclusion: Value| json!({"check_runs": [{"status": "completed", "conclusion": "success"}, {"status": status, "conclusion": conclusion}]});
    {
        let mut m = m.lock().unwrap();
        m.github.insert("o/r/4".into(), pr(4, json!({})));
        m.github.insert("o/r/5".into(), pr(5, json!({})));
        m.github.insert("o/r/6".into(), pr(6, json!({"state": "closed"})));
        m.checks.insert("o-r-4".into(), (runs("in_progress", Value::Null), json!({"statuses": [{"state": "success"}]})));
        // PR 5: no checks visible (404) → no CI status, but no error either
        m.checks.insert("o-r-6".into(), (runs("completed", json!("failure")), json!({"statuses": []})));
    }
    let mock = start_mock(m.clone());
    let r = call!(app, post, &ta, "/api/integrations", json!({
        "kind": "github", "auth": "token", "secret": "good", "api_url": format!("{mock}/gh")
    }));
    assert_eq!(r.status(), StatusCode::CREATED);
    let desk: Desk = json_of!(app, post, &ta, "/api/desks", json!({"name": "Work"}));
    let card: Node = json_of!(app, post, &ta, format!("/api/desks/{}/nodes", desk.id), json!({"title": "PRs"}));
    let refs_uri = format!("/api/nodes/{}/refs", card.id);
    for n in [4, 5, 6] {
        assert_eq!(call!(app, post, &ta, refs_uri, json!({"url": format!("https://github.com/o/r/pull/{n}")})).status(), StatusCode::CREATED);
    }
    let refs: Vec<Ref> = json_of!(app, post, &ta, format!("{refs_uri}/refresh"), json!(null));
    let got: Vec<_> = refs.iter().map(|r| (r.key.as_str(), r.ci, r.fetch_error.as_deref())).collect();
    assert_eq!(got, [("o/r#4", Some(CiStatus::Pending), None), ("o/r#5", None, None), ("o/r#6", None, None)], "closed PRs: not asked");
    assert_eq!(count(&m, "/gh/repos/o/r/commits/o-r-6"), 0);

    // running CI is refreshed after a minute, the others after the interval
    settle().await;
    let now = OffsetDateTime::now_utc();
    assert_eq!(service::ref_sync::refresh_stale(&state, now).await.unwrap(), 0, "all fresh");
    m.lock().unwrap().checks.get_mut("o-r-4").unwrap().0 = runs("completed", json!("timed_out"));
    assert_eq!(service::ref_sync::refresh_stale(&state, now + time::Duration::minutes(2)).await.unwrap(), 1);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", desk.id), json!(null));
    assert_eq!(snap.refs.iter().find(|r| r.key == "o/r#4").unwrap().ci, Some(CiStatus::Failure));
    assert_eq!(service::ref_sync::refresh_stale(&state, now + time::Duration::minutes(4)).await.unwrap(), 0, "failed: settled");

    m.lock().unwrap().queued_pr = Some(5);
    let refs: Vec<Ref> = json_of!(app, post, &ta, format!("{refs_uri}/refresh"), json!(null));
    let queued = refs.iter().find(|r| r.key == "o/r#5").unwrap();
    assert_eq!((queued.ci, queued.status), (Some(CiStatus::MergeQueued), Some(RefStatus::Active)));

    m.lock().unwrap().queued_pr = None;
    assert_eq!(service::ref_sync::refresh_stale(&state, now + time::Duration::minutes(2)).await.unwrap(), 1);
    let snap: DeskSnapshot = json_of!(app, get, &ta, format!("/api/desks/{}/snapshot", desk.id), json!(null));
    let dequeued = snap.refs.iter().find(|r| r.key == "o/r#5").unwrap();
    assert_eq!((dequeued.ci, dequeued.status), (None, Some(RefStatus::Open)));
}

#[actix_web::test]
async fn anonymous_connections() {
    let (db, _ta, tb) = common::db_with_users().await;
    let state = common::state(&db);
    let app = app!(state);
    let m: Shared = Arc::default();
    {
        let mut m = m.lock().unwrap();
        m.github.insert("pub/r/1".into(), gh_issue("pub/r", 1, "Public", json!({})));
        m.github.insert("pub/r/2".into(), gh_issue("pub/r", 2, "Public too", json!({})));
        m.github.insert("secret/r/3".into(), gh_issue("secret/r", 3, "Hidden", json!({})));
        m.private.insert("secret/r".into());
        m.jira.insert("jira1/PUB-1".into(), jira_issue("PUB-1", "Public issue", "new"));
        m.jira.insert("jiracloud/CLD-1".into(), jira_issue("CLD-1", "Cloud issue", "new"));
    }
    let mock = start_mock(m.clone());

    let gh: Integration = json_of!(app, post, &tb, "/api/integrations", json!({
        "kind": "github", "api_url": format!("{mock}/gh"), "secret": "ignored without auth"
    }));
    assert_eq!((gh.auth, gh.has_secret, gh.default_query.as_deref()), (IntegrationAuth::None, false, None));
    assert_eq!(gh.account.as_deref(), Some("anonymous (59 requests left this hour)"));
    let jira: Integration = json_of!(app, post, &tb, "/api/integrations", json!({
        "kind": "jira", "base_url": "https://issues.example.org/jira", "api_url": format!("{mock}/jira1")
    }));
    assert_eq!(jira.account.as_deref(), Some("anonymous (Public JIRA)"));
    let jql = jira.default_query.clone().unwrap();

    // the API address can be changed (and is checked again), or reset to the web address
    let moved: Integration = json_of!(app, patch, &tb, format!("/api/integrations/{}", jira.id),
        json!({"api_url": format!("{mock}/no/where/")}));
    assert_eq!(moved.api_url, format!("{mock}/no/where"));
    assert!(moved.last_error.is_some(), "the check fails there");
    let reset: Integration = json_of!(app, patch, &tb, format!("/api/integrations/{}", jira.id), json!({"api_url": ""}));
    assert_eq!(reset.api_url, "https://issues.example.org/jira");
    assert_eq!(call!(app, patch, &tb, format!("/api/integrations/{}", jira.id), json!({"api_url": "ftp://x"})).status(),
        StatusCode::BAD_REQUEST);
    let back: Integration = json_of!(app, patch, &tb, format!("/api/integrations/{}", jira.id),
        json!({"api_url": format!("{mock}/jira1")}));
    assert_eq!((back.last_error, back.account.as_deref()), (None, Some("anonymous (Public JIRA)")));
    assert!(!jql.contains("currentUser"), "{jql}");

    let desk: Desk = json_of!(app, post, &tb, "/api/desks", json!({"name": "Open source"}));
    let card: Node = json_of!(app, post, &tb, format!("/api/desks/{}/nodes", desk.id), json!({"title": "Watch"}));
    let refs_uri = format!("/api/nodes/{}/refs", card.id);
    for url in ["pub/r#1", "secret/r#3", "https://issues.example.org/jira/browse/PUB-1"] {
        assert_eq!(call!(app, post, &tb, refs_uri, json!({"url": url})).status(), StatusCode::CREATED);
    }
    let refs: Vec<Ref> = json_of!(app, post, &tb, format!("{refs_uri}/refresh"), json!(null));
    let got: Vec<_> = refs.iter().map(|r| (r.key.as_str(), r.title.as_deref(), r.fetch_error.as_deref())).collect();
    assert_eq!(got, [
        ("pub/r#1", Some("Public"), None),
        ("secret/r#3", None, Some("not found or not visible without a token")),
        ("PUB-1", Some("Public issue"), None),
    ]);
    assert_eq!(refs[2].url, "https://issues.example.org/jira/browse/PUB-1", "the context path is kept");
    assert!(m.lock().unwrap().requests.iter().all(|(_, a)| a.is_none()), "no credentials sent");

    // search works anonymously; JIRA Server uses /search
    let items: Vec<ImportItem> = json_of!(app, get, &tb,
        format!("/api/integrations/{}/search?{}", jira.id, q(&jql)), json!(null));
    assert_eq!(items.len(), 1);
    assert_eq!(m.lock().unwrap().searches, [("/jira1/rest/api/2/search".to_string(), jql.clone())]);

    // JIRA Cloud behind its own domain: /search is gone, /search/jql is used instead
    let cloud: Integration = json_of!(app, post, &tb, "/api/integrations", json!({
        "kind": "jira", "base_url": "https://issues.example.com", "api_url": format!("{mock}/jiracloud")
    }));
    m.lock().unwrap().searches.clear();
    let items: Vec<ImportItem> = json_of!(app, get, &tb,
        format!("/api/integrations/{}/search?{}", cloud.id, q(&jql)), json!(null));
    assert_eq!(items.len(), 1);
    assert_eq!(m.lock().unwrap().searches, [("/jiracloud/rest/api/2/search/jql".to_string(), jql)]);

    // a key or link imports that one issue, without searching
    m.lock().unwrap().searches.clear();
    for key in ["CLD-1", "cld-1", "https://issues.example.com/browse/CLD-1"] {
        let items: Vec<ImportItem> =
            json_of!(app, get, &tb, format!("/api/integrations/{}/search?{}", cloud.id, q(key)), json!(null));
        assert_eq!(items.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["CLD-1"], "{key}");
    }
    assert!(m.lock().unwrap().searches.is_empty());

    // rate limited: no more requests until the reset
    settle().await;
    m.lock().unwrap().rate_limited = true;
    assert_eq!(call!(app, post, &tb, refs_uri, json!({"url": "pub/r#2"})).status(), StatusCode::CREATED);
    settle().await;
    let before = count(&m, "/gh/");
    let refs: Vec<Ref> = json_of!(app, post, &tb, format!("{refs_uri}/refresh"), json!(null));
    assert!(refs[0].fetch_error.as_deref().unwrap().starts_with("rate limited until"), "{:?}", refs[0]);
    assert_eq!(refs[0].title.as_deref(), Some("Public"), "kept");
    assert_eq!(count(&m, "/gh/"), before, "waits for the reset");
}
