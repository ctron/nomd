//! Desks with their nodes and edges.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[derive(DeriveIden)]
enum Users {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Desks {
    Table,
    Id,
    UserId,
    Name,
    Version,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Nodes {
    Table,
    Id,
    DeskId,
    Kind,
    Title,
    Body,
    Status,
    Color,
    X,
    Y,
    W,
    H,
    Version,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Edges {
    Table,
    Id,
    DeskId,
    FromNode,
    ToNode,
    Kind,
    CreatedAt,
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
                .table(Desks::Table)
                .col(id(Desks::Id))
                .col(ColumnDef::new(Desks::UserId).big_integer().not_null())
                .col(ColumnDef::new(Desks::Name).string().not_null())
                .col(ColumnDef::new(Desks::Version).big_integer().not_null().default(1))
                .col(ColumnDef::new(Desks::CreatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Desks::Table, Desks::UserId)
                        .to(Users::Table, Users::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Nodes::Table)
                .col(id(Nodes::Id))
                .col(ColumnDef::new(Nodes::DeskId).big_integer().not_null())
                .col(ColumnDef::new(Nodes::Kind).string().not_null())
                .col(ColumnDef::new(Nodes::Title).string().not_null())
                .col(ColumnDef::new(Nodes::Body).text().not_null().default(""))
                .col(ColumnDef::new(Nodes::Status).string().not_null())
                .col(ColumnDef::new(Nodes::Color).string())
                .col(ColumnDef::new(Nodes::X).double().not_null())
                .col(ColumnDef::new(Nodes::Y).double().not_null())
                .col(ColumnDef::new(Nodes::W).double().not_null())
                .col(ColumnDef::new(Nodes::H).double().not_null())
                .col(ColumnDef::new(Nodes::Version).big_integer().not_null().default(1))
                .col(ColumnDef::new(Nodes::CreatedAt).timestamp_with_time_zone().not_null())
                .col(ColumnDef::new(Nodes::UpdatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Nodes::Table, Nodes::DeskId)
                        .to(Desks::Table, Desks::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_nodes_desk")
                .table(Nodes::Table)
                .col(Nodes::DeskId)
                .to_owned(),
        )
        .await?;

        m.create_table(
            Table::create()
                .table(Edges::Table)
                .col(id(Edges::Id))
                .col(ColumnDef::new(Edges::DeskId).big_integer().not_null())
                .col(ColumnDef::new(Edges::FromNode).big_integer().not_null())
                .col(ColumnDef::new(Edges::ToNode).big_integer().not_null())
                .col(ColumnDef::new(Edges::Kind).string().not_null())
                .col(ColumnDef::new(Edges::CreatedAt).timestamp_with_time_zone().not_null())
                .foreign_key(
                    ForeignKey::create()
                        .from(Edges::Table, Edges::DeskId)
                        .to(Desks::Table, Desks::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Edges::Table, Edges::FromNode)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .from(Edges::Table, Edges::ToNode)
                        .to(Nodes::Table, Nodes::Id)
                        .on_delete(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_edges_unique")
                .table(Edges::Table)
                .col(Edges::FromNode)
                .col(Edges::ToNode)
                .col(Edges::Kind)
                .unique()
                .to_owned(),
        )
        .await?;
        m.create_index(
            Index::create()
                .name("idx_edges_desk")
                .table(Edges::Table)
                .col(Edges::DeskId)
                .to_owned(),
        )
        .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.drop_table(Table::drop().table(Edges::Table).to_owned()).await?;
        m.drop_table(Table::drop().table(Nodes::Table).to_owned()).await?;
        m.drop_table(Table::drop().table(Desks::Table).to_owned()).await
    }
}
