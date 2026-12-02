//! The nomd server: REST API, authentication and the embedded web frontend.

pub mod api;
pub mod assets;
pub mod auth;
pub mod db;
pub mod error;
pub mod events;
pub mod key;
pub mod service;

pub use sea_orm;

use actix_session::{SessionMiddleware, config::PersistentSession, storage::CookieSessionStore};
use actix_web::{App, HttpServer, cookie::SameSite, middleware, web};
use nomd_common::config::ServerConfig;
use sea_orm::DatabaseConnection;

pub const SESSION_COOKIE: &str = "nomd_session";

pub struct AppState {
    pub db: DatabaseConnection,
    pub bus: events::EventBus,
    /// Keepalive interval of the event stream
    pub keepalive: std::time::Duration,
}

impl AppState {
    pub fn new(db: DatabaseConnection, config: &ServerConfig) -> Self {
        Self {
            db,
            bus: events::EventBus::new(config.events.channel_capacity),
            keepalive: config.events.keepalive,
        }
    }
}

/// Register all routes on a service config. Used by the server and by tests.
pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::scope("/api")
            .configure(auth::routes)
            .configure(api::routes)
            .configure(events::routes),
    )
        .configure(assets::routes);
}

pub async fn run(config: ServerConfig, db: DatabaseConnection) -> anyhow::Result<()> {
    let key = key::load_or_create(&config.server.data_dir)?;
    let state = web::Data::new(AppState::new(db, &config));
    let ttl = actix_web::cookie::time::Duration::try_from(config.auth.session_ttl)?;
    let secure = config.auth.cookie_secure;

    tracing::info!(bind = %config.server.bind, url = %config.server.public_url, "starting server");

    let state_for_shutdown = state.clone();
    let server = HttpServer::new(move || {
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
    .disable_signals()
    .bind(&config.server.bind)?
    .run();

    let handle = server.handle();
    tokio::spawn(async move {
        shutdown_signal().await;
        tracing::info!("shutting down");
        // long-lived event streams would otherwise keep the old process alive
        state_for_shutdown.bus.close_all();
        handle.stop(true).await;
    });

    server.await?;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("installing SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}
