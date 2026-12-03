//! The agent's last message, shown when there is no recap.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum AgentSessions {
    Table,
    LastMessage,
    LastMessageAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        // SQLite: one column per ALTER TABLE
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .add_column(ColumnDef::new(AgentSessions::LastMessage).text())
                .to_owned(),
        )
        .await?;
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .add_column(ColumnDef::new(AgentSessions::LastMessageAt).timestamp_with_time_zone())
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for col in [AgentSessions::LastMessageAt, AgentSessions::LastMessage] {
            m.alter_table(Table::alter().table(AgentSessions::Table).drop_column(col).to_owned())
                .await?;
        }
        Ok(())
    }
}
