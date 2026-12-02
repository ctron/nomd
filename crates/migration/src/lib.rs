pub use sea_orm_migration::prelude::*;

mod m0001_auth;
mod m0002_desk;
mod m0003_refs;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m0001_auth::Migration),
            Box::new(m0002_desk::Migration),
            Box::new(m0003_refs::Migration),
        ]
    }
}
