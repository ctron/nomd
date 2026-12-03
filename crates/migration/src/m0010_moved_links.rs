//! Connections between cards that a move put on different desks, so they come
//! back when the cards meet again; edges a move created towards portals are
//! marked, so only those are cleaned up later.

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
}

#[derive(DeriveIden)]
enum Edges {
    Table,
    ViaMove,
}

#[derive(DeriveIden)]
enum MovedLinks {
    Table,
    Id,
    FromNode,
    ToNode,
    Kind,
    FromRef,
    ToRef,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(MovedLinks::Table)
                .col(ColumnDef::new(MovedLinks::Id).big_integer().not_null().auto_increment().primary_key())
                .col(ColumnDef::new(MovedLinks::FromNode).big_integer().not_null())
                .col(ColumnDef::new(MovedLinks::ToNode).big_integer().not_null())
                .col(ColumnDef::new(MovedLinks::Kind).string().not_null())
                // the card links the move created on either card, if any
                .col(ColumnDef::new(MovedLinks::FromRef).big_integer())
                .col(ColumnDef::new(MovedLinks::ToRef).big_integer())
                .foreign_key(
                    ForeignKey::create()
                        .from(MovedLinks::Table, MovedLinks::FromNode)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(MovedLinks::Table, MovedLinks::ToNode)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(MovedLinks::Table, MovedLinks::FromRef)
                        .to(Refs::Table, Refs::Id)
                        .on_delete(ForeignKeyAction::SetNull),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(MovedLinks::Table, MovedLinks::ToRef)
                        .to(Refs::Table, Refs::Id)
                        .on_delete(ForeignKeyAction::SetNull),
                )
                .to_owned(),
        )
        .await?;
        for (name, col) in [("idx_moved_links_from", MovedLinks::FromNode), ("idx_moved_links_to", MovedLinks::ToNode)] {
            m.create_index(Index::create().name(name).table(MovedLinks::Table).col(col).to_owned())
                .await?;
        }
        m.alter_table(
            Table::alter()
                .table(Edges::Table)
                .add_column(ColumnDef::new(Edges::ViaMove).boolean().not_null().default(false))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table(Edges::Table).drop_column(Edges::ViaMove).to_owned())
            .await?;
        m.drop_table(Table::drop().table(MovedLinks::Table).to_owned()).await
    }
}
