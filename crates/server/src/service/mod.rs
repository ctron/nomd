pub mod desks;
pub mod edges;
pub mod integrations;
pub mod machines;
pub mod nodes;
pub mod ref_sync;
pub mod refs;
pub mod sessions;
pub mod starts;
pub mod tokens;
pub mod users;

use crate::events::EventBus;
use nomd_common::api::{Change, ChangeEvent};
use sea_orm::DatabaseConnection;

/// Context of a user-initiated operation.
pub struct Ctx<'a> {
    pub db: &'a DatabaseConnection,
    pub bus: &'a EventBus,
    pub user_id: i64,
    /// Client that caused the change, echoed in change events.
    pub origin: Option<String>,
}

impl Ctx<'_> {
    pub fn publish(&self, change: Change) {
        self.bus.publish(
            self.user_id,
            ChangeEvent {
                origin: self.origin.clone(),
                change,
            },
        );
    }
}
