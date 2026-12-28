//! Roles given until a moment (`role_loans`): what a plugin with `accounts:roles` gives a member.
//!
//! * **The end is part of the question.** Every reader asks for loans whose end is still to come
//!   ([`in_force`]), so a loan gives nothing from that moment on every server; deleting it later
//!   ([`UserService::end_loans`]) is only tidying.
//! * **Never an administrator role**: [`crate::AccessService`] leaves a loan of one out, so a role
//!   made an administrator role after it was lent gives its borrowers nothing.
//! * **Beside `user_roles`, not in it**: a loan neither replaces nor ends a role an administrator
//!   assigned, does not count as an administrator or as someone who may manage roles, and is
//!   taken back only by whoever gave it.

use chrono::{DateTime, Utc};
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query, SelectStatement};
use corlith_db::{Timestamp, upsert};
use serde::Serialize;
use uuid::Uuid;

use crate::user::UserService;

pub const TABLE: &str = "role_loans";

/// One role lent to one account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleLoan {
    pub user_id: Uuid,
    pub role: String,
    /// Who gave it: `plugin:<id>`.
    pub given_by: String,
    pub ends_at: DateTime<Utc>,
}

/// The roles lent to `user` whose end is still to come.
pub(crate) fn in_force(user: Uuid) -> SelectStatement {
    lent_to(&[user]).column("role").to_owned()
}

/// The accounts among `users` with each role lent to them whose end is still to come.
pub(crate) fn in_force_among(users: &[Uuid]) -> SelectStatement {
    lent_to(users).columns(["user_id", "role"]).to_owned()
}

fn lent_to(users: &[Uuid]) -> SelectStatement {
    Query::select()
        .from(TABLE)
        .and_where(Expr::col("user_id").is_in(users.iter().copied()))
        .and_where(Expr::col("ends_at").gt(Timestamp::now()))
        .to_owned()
}

impl UserService {
    /// The loans of `user` in force, by role.
    pub async fn loans_of(&self, user: Uuid) -> Result<Vec<RoleLoan>> {
        self.loans(
            Query::select()
                .and_where(Expr::col("user_id").eq(user))
                .and_where(Expr::col("ends_at").gt(Timestamp::now())),
        )
        .await
    }

    /// Everything `given_by` lent, ended or not.
    pub async fn loans_by(&self, given_by: &str) -> Result<Vec<RoleLoan>> {
        self.loans(Query::select().and_where(Expr::col("given_by").eq(given_by)))
            .await
    }

    /// Everything lent by anyone, ended or not.
    pub async fn all_loans(&self) -> Result<Vec<RoleLoan>> {
        self.loans(&mut Query::select()).await
    }

    async fn loans(&self, select: &mut SelectStatement) -> Result<Vec<RoleLoan>> {
        let rows: Vec<(Uuid, String, String, Timestamp)> = self
            .db
            .fetch_all(
                &select
                    .columns(["user_id", "role", "given_by", "ends_at"])
                    .from(TABLE)
                    .order_by("role", Order::Asc)
                    .order_by("given_by", Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|(user_id, role, given_by, ends_at)| RoleLoan {
                user_id,
                role,
                given_by,
                ends_at: ends_at.as_datetime(),
            })
            .collect())
    }

    /// Store `loan`, or its new end. Raw: which roles may be lent is the gate's to decide.
    pub async fn lend_role(&self, gate: &crate::Authorized, loan: &RoleLoan) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        self.db
            .execute(
                &Query::insert()
                    .into_table(TABLE)
                    .columns(["user_id", "role", "given_by", "ends_at"])
                    .values([
                        loan.user_id.into(),
                        loan.role.as_str().into(),
                        loan.given_by.as_str().into(),
                        Timestamp::from_datetime(loan.ends_at)?.into(),
                    ])
                    .map_err(Error::internal)?
                    .on_conflict(upsert(&["user_id", "role", "given_by"], &["ends_at"]))
                    .to_owned(),
            )
            .await
            .map(drop)
    }

    /// Delete `loans`. How many there were.
    pub async fn end_loans(&self, gate: &crate::Authorized, loans: &[RoleLoan]) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        let mut ended = 0;
        for loan in loans {
            ended += self
                .db
                .execute(
                    &Query::delete()
                        .from_table(TABLE)
                        .and_where(Expr::col("user_id").eq(loan.user_id))
                        .and_where(Expr::col("role").eq(loan.role.as_str()))
                        .and_where(Expr::col("given_by").eq(loan.given_by.as_str()))
                        .to_owned(),
                )
                .await?;
        }
        Ok(ended)
    }
}
