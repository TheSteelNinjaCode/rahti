//! Create the `job_schedule` table, written by `cargo rahti generate job-store`.

use sea_orm_migration::{prelude::*, schema::*};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(JobSchedule::Table)
                    .if_not_exists()
                    .col(string_len(JobSchedule::Name, 64).primary_key())
                    .col(big_integer(JobSchedule::FiredAt))
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(JobSchedule::Table).to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum JobSchedule {
    Table,
    Name,
    FiredAt,
}
