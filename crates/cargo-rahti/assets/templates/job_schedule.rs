//! The `job_schedule` table: when each recurring schedule last fired.
//!
//! Written by `cargo rahti generate job-store`, and read and written only by
//! `src/job_store.rs`. One row per schedule name. A scheduler reads the mark
//! to find its next occurrence, so one missed while no process was running
//! fires on the next start, and moves it to claim an occurrence, so several
//! processes on this database submit each one once.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "job_schedule")]
pub struct Model {
    /// The schedule's name, as `Scheduler` was given it.
    #[sea_orm(primary_key, auto_increment = false)]
    pub name: String,
    /// Unix milliseconds.
    pub fired_at: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
