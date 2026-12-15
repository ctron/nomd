//! The event stream (WebSocket), against a server on a real port.

mod common;

use actix_web::{App, HttpServer, web};
use futures_util::{SinkExt, StreamExt};
use nomd_common::api::{Change, ChangeEvent, ServerEvent};
use nomd_server::AppState;
use std::time::Duration;
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{
        Error, Message,
        client::IntoClientRequest,
        http::{HeaderValue, StatusCode},
    },
};

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(5);

/// Start a server, returns its `host:port`.
fn start(state: web::Data<AppState>) -> String {
    let server = HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .wrap(
                actix_session::SessionMiddleware::builder(
                    actix_session::storage::CookieSessionStore::default(),
                    actix_web::cookie::Key::from(&[7; 64]),
                )
                .cookie_secure(false)
                .build(),
            )
            .configure(nomd_server::configure)
    })
    .workers(1)
    .disable_signals()
    .bind("127.0.0.1:0")
    .unwrap();
    let addr = server.addrs()[0].to_string();
    actix_web::rt::spawn(server.run());
    addr
}

async fn connect(addr: &str, headers: &[(&'static str, &str)]) -> Result<Ws, Error> {
    let mut req = format!("ws://{addr}/api/events").into_client_request().unwrap();
    for (name, value) in headers {
        req.headers_mut().insert(*name, HeaderValue::from_str(value).unwrap());
    }
    connect_async(req).await.map(|(ws, _)| ws)
}

fn rejected(res: Result<Ws, Error>) -> StatusCode {
    match res {
        Err(Error::Http(resp)) => resp.status(),
        other => panic!("expected a rejected handshake, got {other:?}"),
    }
}

async fn next(ws: &mut Ws) -> Message {
    timeout(WAIT, ws.next()).await.unwrap().unwrap().unwrap()
}

async fn next_event(ws: &mut Ws) -> ServerEvent {
    serde_json::from_str(next(ws).await.to_text().unwrap()).unwrap()
}

/// Log in as alice, returns the session cookie.
async fn login(addr: &str) -> String {
    let resp = reqwest::Client::new()
        .post(format!("http://{addr}/api/auth/login"))
        .header(nomd_common::CSRF_HEADER, nomd_common::CSRF_VALUE)
        .json(&serde_json::json!({"username": "alice", "password": "correct horse"}))
        .send()
        .await
        .unwrap();
    assert!(resp.status().is_success());
    let cookie = resp.headers()["set-cookie"].to_str().unwrap();
    cookie.split(';').next().unwrap().to_string()
}

#[actix_web::test]
async fn sends_hello_then_changes_of_the_user() {
    let (db, ta, _) = common::db_with_users().await;
    let state = common::state(&db);
    let addr = start(state.clone());

    let mut ws = connect(&addr, &[("authorization", &format!("Bearer {ta}"))]).await.unwrap();
    assert_eq!(next_event(&mut ws).await, ServerEvent::Hello);

    let change = |id| ChangeEvent { origin: None, change: Change::DeskDeleted { id } };
    state.bus.publish(2, change(1)); // bob's
    state.bus.publish(1, change(7));
    assert_eq!(next_event(&mut ws).await, ServerEvent::Change(Box::new(change(7))));

    ws.send(Message::Ping("x".into())).await.unwrap();
    assert_eq!(next(&mut ws).await, Message::Pong("x".into()));

    // ends on shutdown
    state.bus.close_all();
    assert!(matches!(next(&mut ws).await, Message::Close(Some(_))));
    assert!(timeout(WAIT, ws.next()).await.unwrap().is_none());
}

#[actix_web::test]
async fn drops_clients_that_do_not_answer_pings() {
    let (db, ta, _) = common::db_with_users().await;
    let mut config = nomd_common::config::ServerConfig::default();
    config.events.keepalive = Duration::from_millis(200);
    let addr = start(web::Data::new(AppState::new(db, &config)));
    let auth = format!("Bearer {ta}");

    // reading answers the pings
    let mut ws = connect(&addr, &[("authorization", &auth)]).await.unwrap();
    assert_eq!(next_event(&mut ws).await, ServerEvent::Hello);
    for _ in 0..4 {
        assert!(matches!(next(&mut ws).await, Message::Ping(_)));
    }

    // not reading for a while does not
    tokio::time::sleep(Duration::from_secs(1)).await;
    let end = async { while let Some(Ok(_)) = ws.next().await {} };
    timeout(WAIT, end).await.expect("connection is closed");
}

#[actix_web::test]
async fn requires_login_and_the_same_origin() {
    let (db, ta, _) = common::db_with_users().await;
    let mut config = nomd_common::config::ServerConfig::default();
    config.server.public_url = "https://nomd.example.com/".parse().unwrap();
    let addr = start(web::Data::new(AppState::new(db, &config)));

    assert_eq!(rejected(connect(&addr, &[]).await), StatusCode::UNAUTHORIZED);

    let cookie = login(&addr).await;
    for origin in ["https://evil.example", "http://127.0.0.1:1", "null"] {
        let res = connect(&addr, &[("cookie", &cookie), ("origin", origin)]).await;
        assert_eq!(rejected(res), StatusCode::FORBIDDEN, "{origin}");
    }
    for origin in [format!("http://{addr}"), "https://nomd.example.com".into()] {
        let mut ws = connect(&addr, &[("cookie", &cookie), ("origin", &origin)]).await.unwrap();
        assert_eq!(next_event(&mut ws).await, ServerEvent::Hello);
    }
    // a token is never sent by a browser on its own
    let auth = format!("Bearer {ta}");
    assert!(connect(&addr, &[("authorization", &auth), ("origin", "https://evil.example")]).await.is_ok());
}
