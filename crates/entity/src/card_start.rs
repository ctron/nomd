use sea_orm::entity::prelude::*;

/// A session about to be started for a card (`nomd start`).
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "card_starts")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub node_id: i64,
    pub machine_id: i64,
    pub agent: String,
    /// The session id preset for the agent, if it takes one
    pub external_id: Option<String>,
    pub token: String,
    /// `nomd_common::start::prompt_hash` of the first prompt
    pub prompt_hash: Option<String>,
    pub force: bool,
    /// The session the card must still be linked to when this start is claimed.
    pub from_session: Option<i64>,
    pub created_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
