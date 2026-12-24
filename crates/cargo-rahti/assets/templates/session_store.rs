//! Sessions recorded in this application's own database.
//!
//! Written by `cargo rahti generate session-store`, and yours from then on.
//! A row here is what makes a session revocable: the auth guard asks
//! [`SeaSessionStore`] about every session cookie it is shown, and a session
//! with no row is no session. Signing out deletes the row, and
//! `rahti::auth::revoke_sessions(subject)` deletes every row of one account.
//!
//! The row holds no payload, only what revoking needs. The test that calls
//! `rahti::auth::conformance` holds this file to the store contract.

use crate::rahti::auth::{SessionRecord, SessionStore, SessionStoreError, SessionStoreFuture};
use sea_orm::{
    ActiveValue::Set,
    ColumnTrait, DatabaseConnection, DbErr, EntityTrait, PaginatorTrait, QueryFilter,
    sea_query::{Expr, OnConflict},
};

use crate::db::{db, is_connected};
use crate::models::session::{ActiveModel, Column, Entity};

fn failed(error: DbErr) -> SessionStoreError {
    SessionStoreError::new(error)
}

fn seconds(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The connection, or an error the guard can log. `db()` panics when
/// `DATABASE_URL` was never set, and a panic here would fail every request
/// that carries a session cookie.
fn connection() -> Result<&'static DatabaseConnection, SessionStoreError> {
    if is_connected() {
        Ok(db())
    } else {
        Err(SessionStoreError::new("the database is not connected"))
    }
}

/// The application's database as a [`SessionStore`].
#[derive(Debug)]
pub struct SeaSessionStore;

impl SessionStore for SeaSessionStore {
    fn insert(&self, session: SessionRecord) -> SessionStoreFuture<'_, ()> {
        Box::pin(async move {
            let row = ActiveModel {
                id: Set(session.id),
                subject: Set(session.subject),
                expires_at: Set(seconds(session.expires)),
                created_at: Set(seconds(session.created)),
            };
            // An id is 128 random bits, so a conflict is the same session
            // written twice, and the later write is the current one.
            Entity::insert(row)
                .on_conflict(
                    OnConflict::column(Column::Id)
                        .update_columns([Column::Subject, Column::ExpiresAt])
                        .to_owned(),
                )
                .exec_without_returning(connection()?)
                .await
                .map_err(failed)?;
            Ok(())
        })
    }

    fn is_live<'a>(&'a self, id: &'a str, now: u64) -> SessionStoreFuture<'a, bool> {
        Box::pin(async move {
            let live = Entity::find()
                .filter(Column::Id.eq(id))
                .filter(Column::ExpiresAt.gt(seconds(now)))
                .count(connection()?)
                .await
                .map_err(failed)?;
            Ok(live == 1)
        })
    }

    fn extend<'a>(&'a self, id: &'a str, expires: u64) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            Entity::update_many()
                .col_expr(Column::ExpiresAt, Expr::value(seconds(expires)))
                .filter(Column::Id.eq(id))
                .exec(connection()?)
                .await
                .map_err(failed)?;
            Ok(())
        })
    }

    fn revoke<'a>(&'a self, id: &'a str) -> SessionStoreFuture<'a, ()> {
        Box::pin(async move {
            Entity::delete_many()
                .filter(Column::Id.eq(id))
                .exec(connection()?)
                .await
                .map_err(failed)?;
            Ok(())
        })
    }

    fn revoke_subject<'a>(&'a self, subject: &'a str) -> SessionStoreFuture<'a, u64> {
        Box::pin(async move {
            let deleted = Entity::delete_many()
                .filter(Column::Subject.eq(subject))
                .exec(connection()?)
                .await
                .map_err(failed)?;
            Ok(deleted.rows_affected)
        })
    }

    fn purge(&self, now: u64) -> SessionStoreFuture<'_, u64> {
        Box::pin(async move {
            let deleted = Entity::delete_many()
                .filter(Column::ExpiresAt.lte(seconds(now)))
                .exec(connection()?)
                .await
                .map_err(failed)?;
            Ok(deleted.rows_affected)
        })
    }
}
