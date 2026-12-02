//! Thin client for the nomd REST API.

use gloo_net::http::{Request, RequestBuilder, Response};
use nomd_common::{
    CSRF_HEADER, CSRF_VALUE,
    api::{ErrorBody, LoginRequest, Me},
};
use serde::de::DeserializeOwned;

#[derive(Clone, Debug)]
pub enum ApiError {
    Unauthorized,
    // the status is used for conflict handling (409) in later phases
    #[allow(dead_code)]
    Status(u16, String),
    Network(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("not logged in"),
            Self::Status(_, msg) => f.write_str(msg),
            Self::Network(msg) => write!(f, "network error: {msg}"),
        }
    }
}

fn mutating(b: RequestBuilder) -> RequestBuilder {
    b.header(CSRF_HEADER, CSRF_VALUE)
}

async fn check(resp: Response) -> Result<Response, ApiError> {
    match resp.status() {
        200..=299 => Ok(resp),
        401 => Err(ApiError::Unauthorized),
        s => {
            let msg = resp
                .json::<ErrorBody>()
                .await
                .map(|e| e.error)
                .unwrap_or_else(|_| format!("HTTP {s}"));
            Err(ApiError::Status(s, msg))
        }
    }
}

async fn json<T: DeserializeOwned>(resp: Response) -> Result<T, ApiError> {
    check(resp)
        .await?
        .json()
        .await
        .map_err(|e| ApiError::Network(e.to_string()))
}

fn net(e: gloo_net::Error) -> ApiError {
    ApiError::Network(e.to_string())
}

pub async fn me() -> Result<Me, ApiError> {
    json(Request::get("/api/me").send().await.map_err(net)?).await
}

pub async fn login(username: String, password: String) -> Result<Me, ApiError> {
    let resp = mutating(Request::post("/api/auth/login"))
        .json(&LoginRequest { username, password })
        .map_err(net)?
        .send()
        .await
        .map_err(net)?;
    match json(resp).await {
        Err(ApiError::Unauthorized) => Err(ApiError::Status(401, "invalid username or password".into())),
        other => other,
    }
}

pub async fn logout() -> Result<(), ApiError> {
    let resp = mutating(Request::post("/api/auth/logout")).send().await.map_err(net)?;
    check(resp).await.map(|_| ())
}
