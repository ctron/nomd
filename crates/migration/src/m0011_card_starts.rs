//! Sessions about to be started for a card (`nomd start`): the session that
//! reports with the preset session id or the start token takes the card.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Machines {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum CardStarts {
    Table,
    Id,
    NodeId,
    MachineId,
    Agent,
    ExternalId,
    Token,
    Force,
    CreatedAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(CardStarts::Table)
                .col(ColumnDef::new(CardStarts::Id).big_integer().not_null().auto_increment().primary_key())
                .col(ColumnDef::new(CardStarts::NodeId).big_integer().not_null().unique_key())
                .col(ColumnDef::new(CardStarts::MachineId).big_integer().not_null())
                .col(ColumnDef::new(CardStarts::Agent).string().not_null())
                .col(ColumnDef::new(CardStarts::ExternalId).string())
                .col(ColumnDef::new(CardStarts::Token).string().not_null().unique_key())
                .col(ColumnDef::new(CardStarts::Force).boolean().not_null().default(false))
                .col(ColumnDef::new(CardStarts::CreatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(CardStarts::Table, CardStarts::NodeId)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(CardStarts::Table, CardStarts::MachineId)
                        .to(Machines::Table, Machines::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(CardStarts::Table).to_owned()).await
    }
}
