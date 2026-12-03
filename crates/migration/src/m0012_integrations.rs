//! Connections to GitHub and JIRA instances (per user, with encrypted
//! secrets), and what was fetched for references.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Integrations {
    Table,
    Id,
    UserId,
    Kind,
    Name,
    BaseUrl,
    Host,
    ApiUrl,
    Auth,
    Username,
    Secret,
    Account,
    LastError,
    AuthFailed,
    CheckedAt,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Refs {
    Table,
    Status,
    Assignee,
    FetchError,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.create_table(
            Table::create()
                .table(Integrations::Table)
                .col(ColumnDef::new(Integrations::Id).big_integer().not_null().auto_increment().primary_key())
                .col(ColumnDef::new(Integrations::UserId).big_integer().not_null())
                .col(ColumnDef::new(Integrations::Kind).string().not_null())
                .col(ColumnDef::new(Integrations::Name).string().not_null())
                .col(ColumnDef::new(Integrations::BaseUrl).string().not_null())
                .col(ColumnDef::new(Integrations::Host).string().not_null())
                .col(ColumnDef::new(Integrations::ApiUrl).string().not_null())
                .col(ColumnDef::new(Integrations::Auth).string().not_null())
                .col(ColumnDef::new(Integrations::Username).string())
                .col(ColumnDef::new(Integrations::Secret).string())
                .col(ColumnDef::new(Integrations::Account).string())
                .col(ColumnDef::new(Integrations::LastError).string())
                .col(ColumnDef::new(Integrations::AuthFailed).boolean().not_null().default(false))
                .col(ColumnDef::new(Integrations::CheckedAt).timestamp_with_time_zone())
                .col(ColumnDef::new(Integrations::CreatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Integrations::Table, Integrations::UserId)
                        .to(Users::Table, Users::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("integrations_user_kind_host")
                .table(Integrations::Table)
                .col(Integrations::UserId)
                .col(Integrations::Kind)
                .col(Integrations::Host)
                .unique()
                .to_owned(),
        )
        .await?;
        for col in [Refs::Status, Refs::Assignee, Refs::FetchError] {
            m.alter_table(Table::alter().table(Refs::Table).add_column(ColumnDef::new(col).string()).to_owned())
                .await?;
        }
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        for col in [Refs::Status, Refs::Assignee, Refs::FetchError] {
            m.alter_table(Table::alter().table(Refs::Table).drop_column(col).to_owned()).await?;
        }
        m.drop_table(Table::drop().table(Integrations::Table).to_owned()).await
    }
}
