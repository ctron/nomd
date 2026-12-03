use sea_orm::entity::prelude::*;

/// A connection between two cards that a move put on different desks.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "moved_links")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub from_node: i64,
    pub to_node: i64,
    pub kind: String,
    pub from_ref: Option<i64>,
    pub to_ref: Option<i64>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
