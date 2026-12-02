#![allow(dead_code)]

use nomd_server::{AppState, db, service};
use sea_orm::DatabaseConnection;

pub async fn db_with_users() -> (DatabaseConnection, String, String) {
    let db = db::connect_memory().await.unwrap();
    let a = service::users::create(&db, "alice", "correct horse").await.unwrap();
    let b = service::users::create(&db, "bob", "battery staple").await.unwrap();
    let (_, ta) = service::tokens::create(&db, a.id, None, "t").await.unwrap();
    let (_, tb) = service::tokens::create(&db, b.id, None, "t").await.unwrap();
    (db, ta, tb)
}

pub fn state(db: &DatabaseConnection) -> actix_web::web::Data<AppState> {
    actix_web::web::Data::new(AppState::new(db.clone(), &Default::default()))
}
