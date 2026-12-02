//! AI coding-assistant sessions, their todos and activity, and session nodes.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Machines {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Nodes {
    Table,
    SessionId,
}

#[derive(DeriveIden)]
enum AgentSessions {
    Table,
    Id,
    UserId,
    MachineId,
    Agent,
    ExternalId,
    Cwd,
    GitRepo,
    GitBranch,
    Title,
    Summary,
    LastPrompt,
    State,
    ResumeCmd,
    StartedAt,
    LastActivityAt,
    Version,
}

#[derive(DeriveIden)]
enum SessionTodos {
    Table,
    Id,
    SessionId,
    Ord,
    Content,
    Status,
}

#[derive(DeriveIden)]
enum SessionEvents {
    Table,
    Id,
    SessionId,
    Ts,
    Kind,
    Detail,
}

fn id<T: IntoIden>(col: T) -> ColumnDef {
    ColumnDef::new(col)
        .big_integer()
        .not_null()
        .auto_increment()
        .primary_key()
        .to_owned()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(AgentSessions::Table)
                .col(id(AgentSessions::Id))
                .col(ColumnDef::new(AgentSessions::UserId).big_integer().not_null())
                .col(ColumnDef::new(AgentSessions::MachineId).big_integer().not_null())
                .col(ColumnDef::new(AgentSessions::Agent).string().not_null())
                .col(ColumnDef::new(AgentSessions::ExternalId).string().not_null())
                .col(ColumnDef::new(AgentSessions::Cwd).string())
                .col(ColumnDef::new(AgentSessions::GitRepo).string())
                .col(ColumnDef::new(AgentSessions::GitBranch).string())
                .col(ColumnDef::new(AgentSessions::Title).string())
                .col(ColumnDef::new(AgentSessions::Summary).text())
                .col(ColumnDef::new(AgentSessions::LastPrompt).text())
                .col(ColumnDef::new(AgentSessions::State).string().not_null())
                .col(ColumnDef::new(AgentSessions::ResumeCmd).string())
                .col(ColumnDef::new(AgentSessions::StartedAt).timestamp_with_time_zone().not_null())
                .col(ColumnDef::new(AgentSessions::LastActivityAt).timestamp_with_time_zone().not_null())
                .col(ColumnDef::new(AgentSessions::Version).big_integer().not_null().default(1))
                .foreign_key(
                    ForeignKey::create()
                        .from(AgentSessions::Table, AgentSessions::UserId)
                        .to(Users::Table, Users::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(AgentSessions::Table, AgentSessions::MachineId)
                        .to(Machines::Table, Machines::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_sessions_identity")
                .table(AgentSessions::Table)
                .col(AgentSessions::MachineId)
                .col(AgentSessions::Agent)
                .col(AgentSessions::ExternalId)
                .unique()
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(SessionTodos::Table)
                .col(id(SessionTodos::Id))
                .col(ColumnDef::new(SessionTodos::SessionId).big_integer().not_null())
                .col(ColumnDef::new(SessionTodos::Ord).integer().not_null())
                .col(ColumnDef::new(SessionTodos::Content).text().not_null())
                .col(ColumnDef::new(SessionTodos::Status).string().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(SessionTodos::Table, SessionTodos::SessionId)
                        .to(AgentSessions::Table, AgentSessions::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_session_todos_session")
                .table(SessionTodos::Table)
                .col(SessionTodos::SessionId)
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(SessionEvents::Table)
                .col(id(SessionEvents::Id))
                .col(ColumnDef::new(SessionEvents::SessionId).big_integer().not_null())
                .col(ColumnDef::new(SessionEvents::Ts).timestamp_with_time_zone().not_null())
                .col(ColumnDef::new(SessionEvents::Kind).string().not_null())
                .col(ColumnDef::new(SessionEvents::Detail).text())
                .foreign_key(
                    ForeignKey::create()
                        .from(SessionEvents::Table, SessionEvents::SessionId)
                        .to(AgentSessions::Table, AgentSessions::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_session_events_session")
                .table(SessionEvents::Table)
                .col(SessionEvents::SessionId)
                .col(SessionEvents::Ts)
                .to_owned(),
        )
        .await?;

        // SQLite cannot add a foreign key to an existing table; the service
        // layer clears dangling references when a session is deleted.
        m.alter_table(
            Table::alter()
                .table(Nodes::Table)
                .add_column(ColumnDef::new(Nodes::SessionId).big_integer())
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(Table::alter().table(Nodes::Table).drop_column(Nodes::SessionId).to_owned())
            .await?;
        m.drop_table(Table::drop().table(SessionEvents::Table).to_owned()).await?;
        m.drop_table(Table::drop().table(SessionTodos::Table).to_owned()).await?;
        m.drop_table(Table::drop().table(AgentSessions::Table).to_owned()).await
    }
}
