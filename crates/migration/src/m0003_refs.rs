//! References from nodes to GitHub, JIRA and other links.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Refs {
    Table,
    Id,
    NodeId,
    Kind,
    Key,
    Url,
    Title,
    State,
    FetchedAt,
    CreatedAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Refs::Table)
                .col(
                    ColumnDef::new(Refs::Id)
                        .big_integer()
                        .not_null()
                        .auto_increment()
                        .primary_key(),
                )
                .col(ColumnDef::new(Refs::NodeId).big_integer().not_null())
                .col(ColumnDef::new(Refs::Kind).string().not_null())
                .col(ColumnDef::new(Refs::Key).string().not_null())
                .col(ColumnDef::new(Refs::Url).string().not_null())
                .col(ColumnDef::new(Refs::Title).string())
                .col(ColumnDef::new(Refs::State).string())
                .col(ColumnDef::new(Refs::FetchedAt).timestamp_with_time_zone())
                .col(ColumnDef::new(Refs::CreatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Refs::Table, Refs::NodeId)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_refs_node_url")
                .table(Refs::Table)
                .col(Refs::NodeId)
                .col(Refs::Url)
                .unique()
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Refs::Table).to_owned()).await
    }
}
