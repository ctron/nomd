use sea_orm::entity::prelude::*;

/// A user's connection to GitHub or a JIRA instance.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "integrations")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub user_id: i64,
    /// github | jira
    pub kind: String,
    pub name: String,
    pub base_url: String,
    /// Host of `base_url` (lower case): references are matched by it
    pub host: String,
    pub api_url: String,
    /// none | token | basic
    pub auth: String,
    pub username: Option<String>,
    /// Encrypted with the server's secrets key
    pub secret: Option<String>,
    pub account: Option<String>,
    pub last_error: Option<String>,
    /// The credentials were refused: not used until they change or a check succeeds
    pub auth_failed: bool,
    pub checked_at: Option<TimeDateTimeWithTimeZone>,
    pub created_at: TimeDateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
