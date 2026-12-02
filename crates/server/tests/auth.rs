use actix_session::{SessionMiddleware, storage::CookieSessionStore};
use actix_web::{App, cookie::Key, http::StatusCode, test, web};
use nomd_common::api::Me;
use nomd_server::{AppState, configure, db, service};
use serde_json::json;

macro_rules! app {
    ($db:expr) => {
        test::init_service(
            App::new()
                .app_data(web::Data::new(AppState::new($db.clone(), &Default::default())))
                .wrap(
                    SessionMiddleware::builder(CookieSessionStore::default(), Key::generate())
                        .cookie_secure(false)
                        .build(),
                )
                .configure(configure),
        )
        .await
    };
}

async fn setup() -> sea_orm::DatabaseConnection {
    let db = db::connect_memory().await.unwrap();
    service::users::create(&db, "alice", "correct horse").await.unwrap();
    db
}

#[actix_web::test]
async fn me_requires_auth() {
    let db = setup().await;
    let app = app!(db);
    let resp = test::call_service(&app, test::TestRequest::get().uri("/api/me").to_request()).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[actix_web::test]
async fn login_requires_csrf_header() {
    let db = setup().await;
    let app = app!(db);
    let req = test::TestRequest::post()
        .uri("/api/auth/login")
        .set_json(json!({"username": "alice", "password": "correct horse"}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
}

#[actix_web::test]
async fn wrong_password_rejected() {
    let db = setup().await;
    let app = app!(db);
    let req = test::TestRequest::post()
        .uri("/api/auth/login")
        .insert_header(("x-requested-with", "nomd"))
        .set_json(json!({"username": "alice", "password": "wrong"}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[actix_web::test]
async fn login_session_then_logout() {
    let db = setup().await;
    let app = app!(db);
    let req = test::TestRequest::post()
        .uri("/api/auth/login")
        .insert_header(("x-requested-with", "nomd"))
        .set_json(json!({"username": "alice", "password": "correct horse"}))
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let cookie = resp.response().cookies().next().expect("session cookie").into_owned();

    let req = test::TestRequest::get().uri("/api/me").cookie(cookie.clone()).to_request();
    let me: Me = test::call_and_read_body_json(&app, req).await;
    assert_eq!(me.username, "alice");

    // mutating request without CSRF header is refused
    let req = test::TestRequest::post().uri("/api/auth/logout").cookie(cookie.clone()).to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::FORBIDDEN);

    let req = test::TestRequest::post()
        .uri("/api/auth/logout")
        .insert_header(("x-requested-with", "nomd"))
        .cookie(cookie)
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let removed = resp.response().cookies().next().expect("removal cookie");
    assert_eq!(removed.value(), "");
}

#[actix_web::test]
async fn bearer_token() {
    let db = setup().await;
    let user = service::users::authenticate(&db, "alice", "correct horse").await.unwrap().unwrap();
    let (_, token) = service::tokens::create(&db, user.id, None, "test").await.unwrap();
    let app = app!(db);

    let req = test::TestRequest::get()
        .uri("/api/me")
        .insert_header(("authorization", format!("Bearer {token}")))
        .to_request();
    let me: Me = test::call_and_read_body_json(&app, req).await;
    assert_eq!(me.id, user.id);

    let req = test::TestRequest::get()
        .uri("/api/me")
        .insert_header(("authorization", "Bearer nomd_bogus"))
        .to_request();
    assert_eq!(test::call_service(&app, req).await.status(), StatusCode::UNAUTHORIZED);
}

#[actix_web::test]
async fn unknown_api_route_is_404_not_spa() {
    let db = setup().await;
    let app = app!(db);
    let resp = test::call_service(&app, test::TestRequest::get().uri("/api/nope").to_request()).await;
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}
