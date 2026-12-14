//! The trunk-built frontend, embedded into the binary in release builds
//! (read from disk in debug builds).

use actix_web::http::header;
use actix_web::{HttpRequest, HttpResponse, web};

include!(concat!(env!("OUT_DIR"), "/frontend.rs"));

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.default_service(web::to(serve));
}

async fn serve(req: HttpRequest) -> HttpResponse {
    let path = req.path().trim_start_matches('/');

    // unknown API routes must not fall back to the SPA
    if path == "api" || path.starts_with("api/") {
        return HttpResponse::NotFound().finish();
    }

    if let Some(resp) = file(path, true) {
        return resp;
    }
    // SPA fallback: client side routes are handled by the frontend
    file("index.html", false).unwrap_or_else(|| HttpResponse::NotFound().finish())
}

fn file(path: &str, cacheable: bool) -> Option<HttpResponse> {
    let path = if path.is_empty() { "index.html" } else { path };
    let content = Frontend::get(path)?;
    let mime = content.metadata.mimetype();
    let mut resp = HttpResponse::Ok();
    resp.content_type(mime);
    // trunk adds content hashes to asset names, index.html must always be revalidated
    if cacheable && path != "index.html" {
        resp.insert_header((header::CACHE_CONTROL, "public, max-age=31536000, immutable"));
    } else {
        resp.insert_header((header::CACHE_CONTROL, "no-cache"));
    }
    Some(resp.body(content.data.into_owned()))
}

#[actix_web::test]
async fn serves_frontend() {
    use actix_web::{App, test};

    let app = test::init_service(App::new().configure(routes)).await;
    let index = test::TestRequest::get().uri("/").to_request();
    assert!(test::call_service(&app, index).await.status().is_success());
    let wasm = Frontend::iter()
        .find(|file| file.ends_with(".wasm"))
        .unwrap();
    let request = test::TestRequest::get()
        .uri(&format!("/{wasm}"))
        .to_request();
    let body = test::call_and_read_body(&app, request).await;
    assert!(body.starts_with(b"\0asm"));
}
