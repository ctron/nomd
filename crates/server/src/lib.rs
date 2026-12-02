//! The nomd server: REST API, authentication and the embedded web frontend.

pub mod assets;
pub mod auth;
pub mod db;
pub mod error;
pub mod key;
pub mod service;

pub use sea_orm;

use actix_session::{SessionMiddleware, config::PersistentSession, storage::CookieSessionStore};
use actix_web::{App, HttpServer, cookie::SameSite, middleware, web};
use nomd_common::config::ServerConfig;
use sea_orm::DatabaseConnection;

pub const SESSION_COOKIE: &str = "nomd_session";

#[derive(Clone)]
pub struct AppState {
    pub db: DatabaseConnection,
}

/// Register all routes on a service config. Used by the server and by tests.
pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(web::scope("/api").configure(auth::routes))
        .configure(assets::routes);
}

pub async fn run(config: ServerConfig, db: DatabaseConnection) -> anyhow::Result<()> {
    let key = key::load_or_create(&config.server.data_dir)?;
    let state = web::Data::new(AppState { db });
    let ttl = actix_web::cookie::time::Duration::try_from(config.auth.session_ttl)?;
    let secure = config.auth.cookie_secure;

    tracing::info!(bind = %config.server.bind, url = %config.server.public_url, "starting server");

    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .app_data(web::JsonConfig::default().error_handler(error::json_error))
            .wrap(
                SessionMiddleware::builder(CookieSessionStore::default(), key.clone())
                    .cookie_name(SESSION_COOKIE.into())
                    .cookie_secure(secure)
                    .cookie_http_only(true)
                    .cookie_same_site(SameSite::Strict)
                    .session_lifecycle(PersistentSession::default().session_ttl(ttl))
                    .build(),
            )
            .wrap(middleware::Logger::new("%r %s %Dms").exclude("/api/events"))
            .configure(configure)
    })
    .bind(&config.server.bind)?
    .run()
    .await?;
    Ok(())
}
