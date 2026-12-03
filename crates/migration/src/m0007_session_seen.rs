//! Sessions the user has dealt with (placed on a desk, or ticked off) are
//! "seen" and leave the desk's session inbox.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum AgentSessions {
    Table,
    SeenAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .add_column(ColumnDef::new(AgentSessions::SeenAt).timestamp_with_time_zone())
                .to_owned(),
        )
        .await?;
        // what is already on a desk, or archived, has been dealt with
        m.get_connection()
            .execute_unprepared(
                "UPDATE agent_sessions SET seen_at = last_activity_at \
                 WHERE state = 'archived' \
                 OR id IN (SELECT session_id FROM nodes WHERE session_id IS NOT NULL)",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .drop_column(AgentSessions::SeenAt)
                .to_owned(),
        )
        .await
    }
}
