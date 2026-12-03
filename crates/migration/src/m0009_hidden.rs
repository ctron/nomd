//! Cards can be hidden independently of their status; a desk can show its
//! hidden cards (a view setting).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Hidden,
}

#[derive(DeriveIden)]
enum Desks {
    Table,
    ShowHidden,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Nodes::Table)
                .add_column(ColumnDef::new(Nodes::Hidden).boolean().not_null().default(false))
                .to_owned(),
        )
        .await?;
        m.alter_table(
            Table::alter()
                .table(Desks::Table)
                .add_column(ColumnDef::new(Desks::ShowHidden).boolean().not_null().default(false))
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table(Desks::Table).drop_column(Desks::ShowHidden).to_owned())
            .await?;
        m.alter_table(Table::alter().table(Nodes::Table).drop_column(Nodes::Hidden).to_owned())
            .await
    }
}
