//! REST handlers for desks, nodes and edges.

use crate::{AppState, auth::AuthUser, error::ApiError, service};
use actix_web::{FromRequest, HttpRequest, HttpResponse, dev::Payload, web};
use crate::auth::Via;
use nomd_common::api::{
    ImportRequest, MoveNode, MoveNodes, NewDesk, NewEdge, NewIntegration, NewNode, NewRef, NewStart, NewToken, ORIGIN_HEADER,
    SessionReport, UpdateDesk, UpdateIntegration, UpdateNode, UpdateSession,
};
use std::future::{Ready, ready};

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(
        web::resource("/desks")
            .route(web::get().to(list_desks))
            .route(web::post().to(create_desk)),
    )
    .service(
        web::resource("/desks/{id}")
            .route(web::get().to(get_desk))
            .route(web::patch().to(update_desk))
            .route(web::delete().to(delete_desk)),
    )
    .route("/desks/{id}/snapshot", web::get().to(snapshot))
    .route("/desks/{id}/nodes", web::post().to(create_node))
    .route("/desks/{id}/edges", web::post().to(create_edge))
    .route("/nodes/move", web::post().to(move_nodes))
    .service(
        web::resource("/nodes/{id}")
            .route(web::get().to(get_node))
            .route(web::patch().to(update_node))
            .route(web::delete().to(delete_node)),
    )
    .route("/nodes/{id}/move", web::post().to(move_node))
    .route("/nodes/{id}/start", web::post().to(start_node))
    .route("/nodes/{id}/remote-links", web::get().to(remote_links))
    .route("/remote-links/{id}", web::delete().to(forget_remote_link))
    .route("/edges/{id}", web::delete().to(delete_edge))
    .route("/nodes/{id}/refs", web::post().to(create_ref))
    .route("/nodes/{id}/refs/refresh", web::post().to(refresh_refs))
    .route("/refs/{id}", web::delete().to(delete_ref))
    .service(
        web::resource("/integrations")
            .route(web::get().to(list_integrations))
            .route(web::post().to(create_integration)),
    )
    .service(
        web::resource("/integrations/{id}")
            .route(web::patch().to(update_integration))
            .route(web::delete().to(delete_integration)),
    )
    .route("/integrations/{id}/check", web::post().to(check_integration))
    .route("/integrations/{id}/search", web::get().to(search_integration))
    .route("/desks/{id}/import", web::post().to(import_cards))
    .route("/sessions", web::get().to(list_sessions))
    .route("/sessions/report", web::post().to(report_session))
    .service(
        web::resource("/sessions/{id}")
            .route(web::get().to(get_session))
            .route(web::patch().to(update_session))
            .route(web::delete().to(delete_session)),
    )
    .route("/machines", web::get().to(list_machines))
    .route("/machines/{id}", web::delete().to(delete_machine))
    .service(
        web::resource("/tokens")
            .route(web::get().to(list_tokens))
            .route(web::post().to(create_token)),
    )
    .route("/tokens/{id}", web::delete().to(delete_token));
}

/// The client that made the request (the `x-nomd-origin` header).
pub struct Origin(pub Option<String>);

impl FromRequest for Origin {
    type Error = actix_web::Error;
    type Future = Ready<Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _: &mut Payload) -> Self::Future {
        let origin = req
            .headers()
            .get(ORIGIN_HEADER)
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.is_empty() && v.len() <= 64)
            .map(str::to_string);
        ready(Ok(Origin(origin)))
    }
}

fn ctx<'a>(state: &'a AppState, user: &AuthUser, origin: Origin) -> service::Ctx<'a> {
    service::Ctx {
        db: &state.db,
        bus: &state.bus,
        user_id: user.user_id,
        origin: origin.0,
    }
}

type Res = Result<HttpResponse, ApiError>;

async fn list_desks(user: AuthUser, state: web::Data<AppState>, o: Origin) -> Res {
    Ok(HttpResponse::Ok().json(service::desks::list(&ctx(&state, &user, o)).await?))
}

async fn create_desk(user: AuthUser, state: web::Data<AppState>, o: Origin, body: web::Json<NewDesk>) -> Res {
    let d = service::desks::create(&ctx(&state, &user, o), body.into_inner()).await?;
    Ok(HttpResponse::Created().json(d))
}

async fn get_desk(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    let d = service::desks::owned(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::Ok().json(service::desks::to_api(d)))
}

async fn update_desk(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<UpdateDesk>,
) -> Res {
    let d = service::desks::update(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(d))
}

async fn delete_desk(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::desks::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn snapshot(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    Ok(HttpResponse::Ok().json(service::desks::snapshot(&ctx(&state, &user, o), *id).await?))
}

async fn create_node(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<NewNode>,
) -> Res {
    let n = service::nodes::create(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Created().json(n))
}

async fn move_node(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<MoveNode>,
) -> Res {
    let n = service::nodes::move_to(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(n))
}

async fn move_nodes(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    body: web::Json<MoveNodes>,
) -> Res {
    let MoveNodes { ids, destination } = body.into_inner();
    let nodes = service::nodes::move_many(&ctx(&state, &user, o), &ids, destination).await?;
    Ok(HttpResponse::Ok().json(nodes))
}

async fn remote_links(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    let l = service::nodes::remote_links(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::Ok().json(l))
}

async fn forget_remote_link(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::nodes::forget_remote_link(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn get_node(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    Ok(HttpResponse::Ok().json(service::nodes::get(&ctx(&state, &user, o), *id).await?))
}

async fn update_node(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<UpdateNode>,
) -> Res {
    let n = service::nodes::update(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(n))
}

async fn delete_node(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::nodes::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn create_edge(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<NewEdge>,
) -> Res {
    let e = service::edges::create(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Created().json(e))
}

async fn delete_edge(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::edges::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn create_ref(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<NewRef>,
) -> Res {
    let r = service::refs::create(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    if r.kind.is_remote() {
        service::ref_sync::spawn(state.clone(), user.user_id, Some(vec![r.id]));
    }
    Ok(HttpResponse::Created().json(r))
}

async fn refresh_refs(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    let refs = service::ref_sync::refresh_node(&state, &ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::Ok().json(refs))
}

async fn list_integrations(user: AuthUser, state: web::Data<AppState>, o: Origin) -> Res {
    Ok(HttpResponse::Ok().json(service::integrations::list(&ctx(&state, &user, o)).await?))
}

async fn create_integration(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    body: web::Json<NewIntegration>,
) -> Res {
    let i = service::integrations::create(&ctx(&state, &user, o), &state.integrations, body.into_inner()).await?;
    // references to that host can be fetched now
    service::ref_sync::spawn(state.clone(), user.user_id, None);
    Ok(HttpResponse::Created().json(i))
}

async fn update_integration(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<UpdateIntegration>,
) -> Res {
    let i = service::integrations::update(&ctx(&state, &user, o), &state.integrations, *id, body.into_inner()).await?;
    service::ref_sync::spawn(state.clone(), user.user_id, None);
    Ok(HttpResponse::Ok().json(i))
}

async fn delete_integration(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::integrations::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn check_integration(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    let i = service::integrations::check(&ctx(&state, &user, o), &state.integrations, *id).await?;
    if i.last_error.is_none() {
        service::ref_sync::spawn(state.clone(), user.user_id, None);
    }
    Ok(HttpResponse::Ok().json(i))
}

#[derive(serde::Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search_integration(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    q: web::Query<SearchQuery>,
) -> Res {
    let items = service::integrations::search(&ctx(&state, &user, o), &state.integrations, *id, &q.q).await?;
    Ok(HttpResponse::Ok().json(items))
}

async fn import_cards(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<ImportRequest>,
) -> Res {
    let nodes = service::integrations::import(&ctx(&state, &user, o), &state.integrations, *id, body.into_inner()).await?;
    Ok(HttpResponse::Created().json(nodes))
}

async fn delete_ref(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::refs::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

// ---------------------------------------------------------------- sessions

async fn list_sessions(user: AuthUser, state: web::Data<AppState>, o: Origin) -> Res {
    Ok(HttpResponse::Ok().json(service::sessions::list(&ctx(&state, &user, o)).await?))
}

async fn get_session(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    Ok(HttpResponse::Ok().json(service::sessions::get(&ctx(&state, &user, o), *id).await?))
}

async fn update_session(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<UpdateSession>,
) -> Res {
    let s = service::sessions::update(&ctx(&state, &user, o), *id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(s))
}

async fn delete_session(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::sessions::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

/// `nomd start`: from a machine, like reports.
async fn start_node(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    id: web::Path<i64>,
    body: web::Json<NewStart>,
) -> Res {
    let Via::Token { machine_id: Some(machine_id), .. } = user.via else {
        return Err(ApiError::BadRequest("starting needs a machine token (`nomd login`)".into()));
    };
    let t = service::starts::create(&ctx(&state, &user, o), machine_id, *id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(t))
}

/// Reports come from machines: the token determines the machine.
async fn report_session(
    user: AuthUser,
    state: web::Data<AppState>,
    o: Origin,
    body: web::Json<SessionReport>,
) -> Res {
    let Via::Token { machine_id: Some(machine_id), .. } = user.via else {
        return Err(ApiError::BadRequest("reports need a machine token (`nomd login`)".into()));
    };
    let s = service::sessions::report(&ctx(&state, &user, o), machine_id, body.into_inner()).await?;
    Ok(HttpResponse::Ok().json(s))
}

// ---------------------------------------------------------------- machines & tokens

async fn list_machines(user: AuthUser, state: web::Data<AppState>) -> Res {
    Ok(HttpResponse::Ok().json(service::machines::list(&state.db, user.user_id).await?))
}

async fn delete_machine(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::machines::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}

async fn list_tokens(user: AuthUser, state: web::Data<AppState>) -> Res {
    Ok(HttpResponse::Ok().json(service::tokens::list(&state.db, user.user_id).await?))
}

async fn create_token(user: AuthUser, state: web::Data<AppState>, body: web::Json<NewToken>) -> Res {
    let t = service::tokens::create_for_machine(&state.db, user.user_id, &body.name, &body.machine, None).await?;
    Ok(HttpResponse::Created().json(t))
}

async fn delete_token(user: AuthUser, state: web::Data<AppState>, id: web::Path<i64>) -> Res {
    if !service::tokens::delete(&state.db, user.user_id, *id).await? {
        return Err(ApiError::NotFound);
    }
    Ok(HttpResponse::NoContent().finish())
}
