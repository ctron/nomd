use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum AgentSessions {
    Table,
    SummaryAt,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .add_column(ColumnDef::new(AgentSessions::SummaryAt).timestamp_with_time_zone())
                .to_owned(),
        )
        .await?;
        // shortcut: undated handoffs use the last recorded activity, so only later messages can supersede them
        m.get_connection()
            .execute_unprepared(
                "UPDATE agent_sessions SET summary_at = COALESCE((\
                 SELECT MAX(ts) FROM session_events \
                 WHERE session_id = agent_sessions.id AND kind = 'summary'), last_activity_at) \
                 WHERE summary IS NOT NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(AgentSessions::Table)
                .drop_column(AgentSessions::SummaryAt)
                .to_owned(),
        )
        .await
    }
}
