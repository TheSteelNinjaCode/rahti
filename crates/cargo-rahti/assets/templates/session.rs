//! The `session` table: the sessions that are still wanted.
//!
//! Written by `cargo rahti generate session-store`, and read and written only
//! by `src/session_store.rs`. One row per signed-in session. The session's
//! payload stays in its signed cookie; a row holds only what revoking needs.
//! Times are Unix seconds.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "session")]
pub struct Model {
    /// Random, and carried in the cookie beside the payload.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Whose session it is, as `rahti::auth::sign_in_as` was told.
    pub subject: Option<String>,
    pub expires_at: i64,
    pub created_at: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
