pub use sea_orm_migration::prelude::*;

mod m0001_auth;
mod m0002_desk;
mod m0003_refs;
mod m0004_sessions;
mod m0005_recap;
mod m0006_last_message;
mod m0007_session_seen;
mod m0008_portals;
mod m0009_hidden;
mod m0010_moved_links;
mod m0011_card_starts;
mod m0012_integrations;
mod m0013_start_prompt_hash;
mod m0013_pinned_desks;
mod m0014_session_activity;
mod m0015_session_summary_at;
mod m0016_ref_ci;
mod m0017_start_from_session;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m0001_auth::Migration),
            Box::new(m0002_desk::Migration),
            Box::new(m0003_refs::Migration),
            Box::new(m0004_sessions::Migration),
            Box::new(m0005_recap::Migration),
            Box::new(m0006_last_message::Migration),
            Box::new(m0007_session_seen::Migration),
            Box::new(m0008_portals::Migration),
            Box::new(m0009_hidden::Migration),
            Box::new(m0010_moved_links::Migration),
            Box::new(m0011_card_starts::Migration),
            Box::new(m0012_integrations::Migration),
            Box::new(m0013_start_prompt_hash::Migration),
            Box::new(m0013_pinned_desks::Migration),
            Box::new(m0014_session_activity::Migration),
            Box::new(m0015_session_summary_at::Migration),
            Box::new(m0016_ref_ci::Migration),
            Box::new(m0017_start_from_session::Migration),
        ]
    }
}
