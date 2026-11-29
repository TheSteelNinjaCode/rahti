//! Create the `session` table, written by `cargo rahti generate session-store`.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Session::Table)
                    .if_not_exists()
                    .col(string_len(Session::Id, 64).primary_key())
                    .col(string_len_null(Session::Subject, 128))
                    .col(big_integer(Session::ExpiresAt))
                    .col(big_integer(Session::CreatedAt))
                    .to_owned(),
            )
            .await?;

        // "Sign out everywhere" selects by subject.
        manager
            .create_index(
                Index::create()
                    .name("idx_session_subject")
                    .table(Session::Table)
                    .col(Session::Subject)
                    .to_owned(),
            )
            .await?;

        // What the purge of expired rows selects by.
        manager
            .create_index(
                Index::create()
                    .name("idx_session_expires")
                    .table(Session::Table)
                    .col(Session::ExpiresAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Session::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum Session {
    Table,
    Id,
    Subject,
    ExpiresAt,
    CreatedAt,
}
