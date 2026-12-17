//! Thin client for the nomd REST API.

use gloo_net::http::{Request, RequestBuilder, Response};
use nomd_common::{
    CSRF_HEADER, CSRF_VALUE,
    api::{
        Desk, DeskSnapshot, Edge, ErrorBody, LoginRequest, Me, NewDesk, NewEdge, NewNode, NewRef,
        Node, ORIGIN_HEADER, Ref, UpdateDesk, UpdateNode, Session, UpdateSession, Machine,
        ApiToken, CreatedToken, NewToken, MoveNode, MoveNodes, UpdateMe, RemoteLink,
        Integration, NewIntegration, UpdateIntegration, ImportItem, ImportRequest, Imported,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub enum ApiError {
    Unauthorized,
    Status(u16, String),
    Network(String),
}

impl ApiError {
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Status(409, _))
    }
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

/// Random id of this browser tab, sent with every change.
pub fn origin() -> &'static str {
    static ORIGIN: OnceLock<String> = OnceLock::new();
    ORIGIN.get_or_init(|| format!("tab-{:x}", (js_sys::Math::random() * 1e15) as u64))
}

fn mutating(b: RequestBuilder) -> RequestBuilder {
    b.header(CSRF_HEADER, CSRF_VALUE).header(ORIGIN_HEADER, origin())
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

fn net(e: gloo_net::Error) -> ApiError {
    ApiError::Network(e.to_string())
}

async fn json<T: DeserializeOwned>(resp: Response) -> Result<T, ApiError> {
    check(resp).await?.json().await.map_err(net)
}

async fn get<T: DeserializeOwned>(url: &str) -> Result<T, ApiError> {
    json(Request::get(url).send().await.map_err(net)?).await
}

async fn send<B: Serialize, T: DeserializeOwned>(b: RequestBuilder, body: &B) -> Result<T, ApiError> {
    let resp = mutating(b).json(body).map_err(net)?.send().await.map_err(net)?;
    json(resp).await
}

async fn delete(url: &str) -> Result<(), ApiError> {
    let resp = mutating(Request::delete(url)).send().await.map_err(net)?;
    check(resp).await.map(|_| ())
}

// ---------------------------------------------------------------- auth

pub async fn me() -> Result<Me, ApiError> {
    get("/api/me").await
}

pub async fn login(username: String, password: String, remember_me: bool) -> Result<Me, ApiError> {
    let body = LoginRequest { username, password, remember_me };
    match send(Request::post("/api/auth/login"), &body).await {
        Err(ApiError::Unauthorized) => Err(ApiError::Status(401, "invalid username or password".into())),
        other => other,
    }
}

pub async fn logout() -> Result<(), ApiError> {
    let resp = mutating(Request::post("/api/auth/logout")).send().await.map_err(net)?;
    check(resp).await.map(|_| ())
}

// ---------------------------------------------------------------- desks

pub async fn desks() -> Result<Vec<Desk>, ApiError> {
    get("/api/desks").await
}

pub async fn create_desk(name: String) -> Result<Desk, ApiError> {
    send(Request::post("/api/desks"), &NewDesk { name }).await
}

pub async fn update_desk(id: i64, upd: UpdateDesk) -> Result<Desk, ApiError> {
    send(Request::patch(&format!("/api/desks/{id}")), &upd).await
}

pub async fn delete_desk(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/desks/{id}")).await
}

pub async fn snapshot(id: i64) -> Result<DeskSnapshot, ApiError> {
    get(&format!("/api/desks/{id}/snapshot")).await
}

// ---------------------------------------------------------------- nodes & edges

pub async fn create_node(desk: i64, new: NewNode) -> Result<Node, ApiError> {
    send(Request::post(&format!("/api/desks/{desk}/nodes")), &new).await
}

pub async fn get_node(id: i64) -> Result<Node, ApiError> {
    get(&format!("/api/nodes/{id}")).await
}

pub async fn update_node(id: i64, upd: UpdateNode) -> Result<Node, ApiError> {
    send(Request::patch(&format!("/api/nodes/{id}")), &upd).await
}

/// Move the selected cards to the desk a portal leads to.
pub async fn move_nodes(ids: Vec<i64>, portal: i64) -> Result<Vec<Node>, ApiError> {
    let destination = MoveNode { portal: Some(portal), desk: None };
    send(Request::post("/api/nodes/move"), &MoveNodes { ids, destination }).await
}

pub async fn move_to_desk(id: i64, desk: i64) -> Result<Node, ApiError> {
    send(Request::post(&format!("/api/nodes/{id}/move")), &MoveNode { portal: None, desk: Some(desk) }).await
}

pub async fn remote_links(id: i64) -> Result<Vec<RemoteLink>, ApiError> {
    get(&format!("/api/nodes/{id}/remote-links")).await
}

pub async fn forget_remote_link(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/remote-links/{id}")).await
}

pub async fn update_me(upd: UpdateMe) -> Result<Me, ApiError> {
    send(Request::patch("/api/me"), &upd).await
}

pub async fn delete_node(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/nodes/{id}")).await
}

pub async fn create_edge(desk: i64, new: NewEdge) -> Result<Edge, ApiError> {
    send(Request::post(&format!("/api/desks/{desk}/edges")), &new).await
}

pub async fn delete_edge(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/edges/{id}")).await
}

pub async fn create_ref(node: i64, url: String) -> Result<Ref, ApiError> {
    send(Request::post(&format!("/api/nodes/{node}/refs")), &NewRef { url }).await
}

pub async fn delete_ref(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/refs/{id}")).await
}

/// Fetch the card's GitHub/JIRA references now.
pub async fn refresh_refs(node: i64) -> Result<Vec<Ref>, ApiError> {
    send(Request::post(&format!("/api/nodes/{node}/refs/refresh")), &()).await
}

// ---------------------------------------------------------------- integrations

pub async fn integrations() -> Result<Vec<Integration>, ApiError> {
    get("/api/integrations").await
}

pub async fn create_integration(new: NewIntegration) -> Result<Integration, ApiError> {
    send(Request::post("/api/integrations"), &new).await
}

pub async fn update_integration(id: i64, upd: UpdateIntegration) -> Result<Integration, ApiError> {
    send(Request::patch(&format!("/api/integrations/{id}")), &upd).await
}

pub async fn delete_integration(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/integrations/{id}")).await
}

pub async fn check_integration(id: i64) -> Result<Integration, ApiError> {
    send(Request::post(&format!("/api/integrations/{id}/check")), &()).await
}

pub async fn search_integration(id: i64, q: &str) -> Result<Vec<ImportItem>, ApiError> {
    let q = String::from(js_sys::encode_uri_component(q));
    get(&format!("/api/integrations/{id}/search?q={q}")).await
}

pub async fn import_cards(desk: i64, req: ImportRequest) -> Result<Imported, ApiError> {
    send(Request::post(&format!("/api/desks/{desk}/import")), &req).await
}

// ---------------------------------------------------------------- sessions, machines, tokens

pub async fn sessions() -> Result<Vec<Session>, ApiError> {
    get("/api/sessions").await
}

pub async fn update_session(id: i64, upd: UpdateSession) -> Result<Session, ApiError> {
    send(Request::patch(&format!("/api/sessions/{id}")), &upd).await
}

pub async fn delete_session(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/sessions/{id}")).await
}

pub async fn machines() -> Result<Vec<Machine>, ApiError> {
    get("/api/machines").await
}

pub async fn delete_machine(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/machines/{id}")).await
}

pub async fn tokens() -> Result<Vec<ApiToken>, ApiError> {
    get("/api/tokens").await
}

pub async fn create_token(name: String, machine: String) -> Result<CreatedToken, ApiError> {
    send(Request::post("/api/tokens"), &NewToken { name, machine }).await
}

pub async fn delete_token(id: i64) -> Result<(), ApiError> {
    delete(&format!("/api/tokens/{id}")).await
}
