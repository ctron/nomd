use actix_session::{SessionMiddleware, storage::CookieSessionStore};
use actix_web::{
    App,
    cookie::{Key, SameSite, time::Duration},
    http::StatusCode,
    middleware, test, web,
};
use nomd_common::api::Me;
use nomd_server::{AppState, SESSION_COOKIE, auth, configure, db, service};
use serde_json::json;

macro_rules! app {
    ($db:expr) => {
        test::init_service(
            App::new()
                .app_data(web::Data::new(AppState::new($db.clone(), &Default::default())))
                .wrap(
                    SessionMiddleware::builder(CookieSessionStore::default(), Key::generate())
                        .cookie_secure(false)
                        .cookie_name(SESSION_COOKIE.into())
                        .cookie_same_site(SameSite::Strict)
                        .build(),
                )
                .wrap(middleware::from_fn(|req, next| auth::persist_login(req, next, Duration::hours(2))))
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
    check_login_session(None).await;
    check_login_session(Some(false)).await;
}

#[actix_web::test]
async fn remembered_login_session_then_logout() {
    check_login_session(Some(true)).await;
}

async fn check_login_session(remember_me: Option<bool>) {
    let db = setup().await;
    let app = app!(db);
    let mut credentials = json!({"username": "alice", "password": "correct horse"});
    if let Some(remember_me) = remember_me {
        credentials["remember_me"] = json!(remember_me);
    }
    let req = test::TestRequest::post()
        .uri("/api/auth/login")
        .insert_header(("x-requested-with", "nomd"))
        .set_json(credentials)
        .to_request();
    let resp = test::call_service(&app, req).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let cookie = resp.response().cookies().next().expect("session cookie").into_owned();
    assert_eq!(cookie.name(), SESSION_COOKIE);
    assert_eq!(cookie.max_age(), remember_me.unwrap_or_default().then(|| Duration::hours(2)));
    assert_eq!(cookie.expires(), None);
    assert_eq!(cookie.http_only(), Some(true));
    assert_eq!(cookie.same_site(), Some(SameSite::Strict));
    assert_eq!(resp.response().cookies().count(), 1);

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
    assert_eq!(removed.name(), SESSION_COOKIE);
    assert_eq!(removed.max_age(), Some(Duration::ZERO));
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
