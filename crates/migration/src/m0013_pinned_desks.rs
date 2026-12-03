//! A pinned desk shows up in the navigation bar and first in the desk list.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Desks {
    Table,
    Pinned,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Desks::Table)
                .add_column(ColumnDef::new(Desks::Pinned).boolean().not_null().default(false))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table(Desks::Table).drop_column(Desks::Pinned).to_owned())
            .await
    }
}
