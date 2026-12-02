//! REST handlers for desks, nodes and edges.

use crate::{AppState, auth::AuthUser, error::ApiError, service};
use actix_web::{FromRequest, HttpRequest, HttpResponse, dev::Payload, web};
use nomd_common::api::{NewDesk, NewEdge, NewNode, NewRef, ORIGIN_HEADER, UpdateDesk, UpdateNode};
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
    .service(
        web::resource("/nodes/{id}")
            .route(web::get().to(get_node))
            .route(web::patch().to(update_node))
            .route(web::delete().to(delete_node)),
    )
    .route("/edges/{id}", web::delete().to(delete_edge))
    .route("/nodes/{id}/refs", web::post().to(create_ref))
    .route("/refs/{id}", web::delete().to(delete_ref));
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
    Ok(HttpResponse::Created().json(r))
}

async fn delete_ref(user: AuthUser, state: web::Data<AppState>, o: Origin, id: web::Path<i64>) -> Res {
    service::refs::delete(&ctx(&state, &user, o), *id).await?;
    Ok(HttpResponse::NoContent().finish())
}
