//! Desk portals (cards that stand for another desk), the per-desk "hide done"
//! view setting, and the user's choice of what happens to connections when a
//! card moves to another desk.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Desks {
    Table,
    HideDone,
}

#[derive(DeriveIden)]
enum Users {
    Table,
    MoveLinks,
}

#[derive(DeriveIden)]
enum Nodes {
    Table,
    TargetDeskId,
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.alter_table(
            Table::alter()
                .table(Desks::Table)
                .add_column(ColumnDef::new(Desks::HideDone).boolean().not_null().default(false))
                .to_owned(),
        )
        .await?;
        m.alter_table(
            Table::alter()
                .table(Users::Table)
                .add_column(ColumnDef::new(Users::MoveLinks).string().not_null().default("portal"))
                .to_owned(),
        )
        .await?;
        // a portal disappears with the desk it leads to; SQLite can add a
        // column with a foreign key only through plain SQL
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE nodes ADD COLUMN target_desk_id integer REFERENCES desks(id) ON DELETE CASCADE",
            )
            .await?;
        m.create_index(
            Index::create()
                .name("idx_nodes_target_desk")
                .table(Nodes::Table)
                .col(Nodes::TargetDeskId)
                .to_owned(),
        )
        .await
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_index(Index::drop().name("idx_nodes_target_desk").table(Nodes::Table).to_owned())
            .await?;
        m.alter_table(Table::alter().table(Nodes::Table).drop_column(Nodes::TargetDeskId).to_owned())
            .await?;
        m.alter_table(Table::alter().table(Users::Table).drop_column(Users::MoveLinks).to_owned())
            .await?;
        m.alter_table(Table::alter().table(Desks::Table).drop_column(Desks::HideDone).to_owned())
            .await
    }
}
