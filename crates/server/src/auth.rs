//! Authentication: session cookie for the browser, bearer tokens for machines.

use crate::{AppState, SESSION_COOKIE, error::ApiError, service};
use actix_session::Session;
use actix_web::{
    Error, FromRequest, HttpRequest, HttpResponse,
    body::MessageBody,
    cookie::time::Duration,
    dev::{Payload, ServiceRequest, ServiceResponse},
    http::{Method, header},
    middleware::Next,
    web,
};
use nomd_common::{
    CSRF_HEADER, CSRF_VALUE,
    api::{LoginRequest, MachineLogin, Me, UpdateMe},
};
use std::{future::Future, pin::Pin};

const SESSION_USER: &str = "user_id";
struct RememberLogin;

// SessionMiddleware writes the encrypted cookie after the login handler returns.
pub async fn persist_login<B: MessageBody>(
    req: ServiceRequest,
    next: Next<B>,
    ttl: Duration,
) -> Result<ServiceResponse<B>, Error> {
    let mut res = next.call(req).await?;
    let response = res.response_mut();
    if response.extensions_mut().remove::<RememberLogin>().is_none() {
        return Ok(res);
    }

    let cookie = response
        .cookies()
        .find(|cookie| cookie.name() == SESSION_COOKIE)
        .map(|cookie| cookie.into_owned());
    if let Some(mut cookie) = cookie {
        cookie.set_max_age(ttl);
        response.del_cookie(SESSION_COOKIE);
        response.add_cookie(&cookie).map_err(actix_web::error::ErrorInternalServerError)?;
    }
    Ok(res)
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.route("/auth/login", web::post().to(login))
        .route("/auth/logout", web::post().to(logout))
        .route("/auth/machine-login", web::post().to(machine_login))
        .route("/me", web::get().to(me))
        .route("/me", web::patch().to(update_me));
}

/// How the request was authenticated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    Session,
    Token { token_id: i64, machine_id: Option<i64> },
}

/// An authenticated user, extracted from a bearer token or the session cookie.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub user_id: i64,
    pub via: Via,
}

fn has_csrf_header(req: &HttpRequest) -> bool {
    req.headers()
        .get(CSRF_HEADER)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == CSRF_VALUE)
}

fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn bearer(req: &HttpRequest) -> Option<String> {
    let value = req.headers().get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme.eq_ignore_ascii_case("bearer").then(|| token.trim().to_string())
}

impl FromRequest for AuthUser {
    type Error = ApiError;
    type Future = Pin<Box<dyn Future<Output = Result<Self, Self::Error>>>>;

    fn from_request(req: &HttpRequest, payload: &mut Payload) -> Self::Future {
        let req = req.clone();
        let session = Session::from_request(&req, payload).into_inner();
        Box::pin(async move {
            let state = req
                .app_data::<web::Data<AppState>>()
                .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("missing app state")))?;

            if let Some(token) = bearer(&req) {
                let t = service::tokens::lookup(&state.db, &token)
                    .await?
                    .ok_or(ApiError::Unauthorized)?;
                return Ok(AuthUser {
                    user_id: t.user_id,
                    via: Via::Token {
                        token_id: t.id,
                        machine_id: t.machine_id,
                    },
                });
            }

            let session = session.map_err(|_| ApiError::Unauthorized)?;
            let user_id = session
                .get::<i64>(SESSION_USER)
                .ok()
                .flatten()
                .ok_or(ApiError::Unauthorized)?;
            if !is_safe(req.method()) && !has_csrf_header(&req) {
                return Err(ApiError::Forbidden("missing CSRF header"));
            }
            Ok(AuthUser {
                user_id,
                via: Via::Session,
            })
        })
    }
}

async fn login(
    req: HttpRequest,
    state: web::Data<AppState>,
    session: Session,
    body: web::Json<LoginRequest>,
) -> Result<HttpResponse, ApiError> {
    if !has_csrf_header(&req) {
        return Err(ApiError::Forbidden("missing CSRF header"));
    }
    let user = service::users::authenticate(&state.db, &body.username, &body.password)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    session.renew();
    session
        .insert(SESSION_USER, user.id)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("session: {e}")))?;
    tracing::info!(user = %user.username, "login");
    let mut response = HttpResponse::Ok().json(Me {
        id: user.id,
        move_links: user.move_links.parse().unwrap_or_default(),
        username: user.username,
    });
    if body.remember_me {
        response.extensions_mut().insert(RememberLogin);
    }
    Ok(response)
}

async fn logout(req: HttpRequest, session: Session) -> Result<HttpResponse, ApiError> {
    if !has_csrf_header(&req) {
        return Err(ApiError::Forbidden("missing CSRF header"));
    }
    session.purge();
    Ok(HttpResponse::NoContent().finish())
}

async fn me(user: AuthUser, state: web::Data<AppState>) -> Result<HttpResponse, ApiError> {
    let u = service::users::get(&state.db, user.user_id)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok(HttpResponse::Ok().json(Me {
        id: u.id,
        move_links: u.move_links.parse().unwrap_or_default(),
        username: u.username,
    }))
}

async fn update_me(
    user: AuthUser,
    state: web::Data<AppState>,
    body: web::Json<UpdateMe>,
) -> Result<HttpResponse, ApiError> {
    if let Some(v) = body.move_links {
        service::users::set_move_links(&state.db, user.user_id, v).await?;
    }
    me(user, state).await
}

/// Used by `nomd login`: credentials in, machine token out.
async fn machine_login(state: web::Data<AppState>, body: web::Json<MachineLogin>) -> Result<HttpResponse, ApiError> {
    let body = body.into_inner();
    let user = service::users::authenticate(&state.db, &body.username, &body.password)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let name = format!("nomd login on {}", body.machine);
    let created =
        service::tokens::create_for_machine(&state.db, user.id, &name, &body.machine, body.hostname).await?;
    tracing::info!(user = %user.username, machine = %created.machine.name, "machine login");
    Ok(HttpResponse::Created().json(created))
}
