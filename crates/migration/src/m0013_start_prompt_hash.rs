//! Starts remember their first prompt (hashed): agents whose hooks don't see
//! the start's environment (Codex) are matched by it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum CardStarts {
    Table,
    PromptHash,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(CardStarts::Table)
                .add_column(ColumnDef::new(CardStarts::PromptHash).string())
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table(CardStarts::Table).drop_column(CardStarts::PromptHash).to_owned())
            .await
    }
}
