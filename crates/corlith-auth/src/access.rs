//! The [`Principal`] (who is acting, and what they may do) and its resolution.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::boxed::Boxed;
use corlith_core::{Error, Result};
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use corlith_db::{Db, FromAnyRow, Statement, Tx};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::user::UserSummary;
use crate::{ANONYMOUS_ROLE, AUTHENTICATED_ROLE};

/// The acting identity and its effective permissions.
///
/// Serializable because it is shared with the frontend as the `auth` prop: it carries
/// nothing beyond the user's id, username and email, role names and permission ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    /// `None` for anonymous visitors.
    pub user: Option<UserSummary>,
    pub roles: BTreeSet<String>,
    /// Union of the roles' explicit grants. Admins hold every permission regardless.
    pub permissions: BTreeSet<String>,
    pub is_admin: bool,
}

impl Default for Principal {
    /// An anonymous visitor with no permissions.
    fn default() -> Self {
        Self::anonymous(Vec::<String>::new())
    }
}

impl Principal {
    /// An anonymous visitor holding `permissions`.
    pub fn anonymous<I, S>(permissions: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            user: None,
            roles: BTreeSet::from([ANONYMOUS_ROLE.to_owned()]),
            permissions: permissions.into_iter().map(Into::into).collect(),
            is_admin: false,
        }
    }

    pub fn is_authenticated(&self) -> bool {
        self.user.is_some()
    }

    pub fn user_id(&self) -> Option<Uuid> {
        self.user.as_ref().map(|user| user.id)
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.roles.contains(role)
    }

    /// Whether the principal holds `permission`. Admins hold everything.
    pub fn can(&self, permission: &str) -> bool {
        self.is_admin || self.permissions.contains(permission)
    }

    /// Whether the principal holds at least one of `permissions`.
    pub fn can_any<'a>(&self, permissions: impl IntoIterator<Item = &'a str>) -> bool {
        permissions
            .into_iter()
            .any(|permission| self.can(permission))
    }

    /// `Ok` if the principal holds `permission`; otherwise [`Error::Unauthenticated`] for
    /// anonymous visitors (logging in might help) or [`Error::AccessDenied`] for users.
    pub fn require(&self, permission: &str) -> Result<()> {
        if self.can(permission) {
            Ok(())
        } else if self.is_authenticated() {
            Err(Error::access_denied(format!(
                "missing permission `{permission}`"
            )))
        } else {
            Err(Error::Unauthenticated)
        }
    }
}

/// Resolves session user ids to principals.
#[derive(Debug, Clone)]
pub struct AccessService {
    db: Db,
}

impl AccessService {
    /// A service over `db`.
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    /// This service on another handle of the database, e.g. a [`corlith_db::Scope`]'s, so
    /// its reads see that transaction's changes.
    pub fn on(&self, db: Db) -> Self {
        Self { db }
    }

    /// The principal for a session's user id. No id, an unknown id, a deleted user or a
    /// blocked user all resolve to the anonymous principal, so blocking or deleting an
    /// account ends its existing sessions' privileges immediately.
    pub async fn principal_for(&self, user_id: Option<Uuid>) -> Result<Principal> {
        self.resolve(user_id, None).await
    }

    /// As [`principal_for`](Self::principal_for), but also anonymous when the account's
    /// credential epoch is no longer `credential_epoch` — the value the session was issued
    /// under ([`LoginOutcome::Success`](crate::LoginOutcome::Success)). A password change
    /// or reset, or [`UserService::end_sessions`](crate::UserService::end_sessions), bumps
    /// the epoch and so ends every such session.
    pub async fn principal_for_session(
        &self,
        user_id: Option<Uuid>,
        credential_epoch: i64,
    ) -> Result<Principal> {
        self.resolve(user_id, Some(credential_epoch)).await
    }

    /// The principals of those of the accounts `ids` that are active, as
    /// [`principal_for`](Self::principal_for) gives each, with their credential epochs: read
    /// with the same five statements however many they are. A caller with very many asks for some
    /// hundreds at a time. One account alone takes three, on every request, so that way stays beside
    /// this one; `cb_principals_are_the_same_together_and_alone` holds the two to the same answers.
    pub async fn principals(&self, ids: &[Uuid]) -> Result<BTreeMap<Uuid, (Principal, i64)>> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let users: Vec<(Uuid, String, String, i64)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "username", "email", "credential_epoch"])
                    .from("users")
                    .and_where(Expr::col("id").is_in(ids.iter().copied()))
                    .and_where(Expr::col("status").eq("active"))
                    .to_owned(),
            )
            .await?;
        if users.is_empty() {
            return Ok(BTreeMap::new());
        }
        let ids: Vec<Uuid> = users.iter().map(|(id, ..)| *id).collect();
        let assigned: Vec<(Uuid, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["user_id", "role"])
                    .from("user_roles")
                    .and_where(Expr::col("user_id").is_in(ids.iter().copied()))
                    .to_owned(),
            )
            .await?;
        let lent: Vec<(Uuid, String)> = self
            .db
            .fetch_all(&crate::loan::in_force_among(&ids))
            .await?;
        let named: BTreeSet<&str> = assigned
            .iter()
            .chain(&lent)
            .map(|(_, role)| role.as_str())
            .chain([AUTHENTICATED_ROLE])
            .collect();
        let roles: Vec<(String, bool)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["name", "is_admin"])
                    .from("roles")
                    .and_where(Expr::col("name").is_in(named.iter().copied()))
                    .to_owned(),
            )
            .await?;
        let grants: Vec<(String, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["role", "permission"])
                    .from("role_permissions")
                    .and_where(Expr::col("role").is_in(named.iter().copied()))
                    .to_owned(),
            )
            .await?;
        let is_admin: BTreeMap<&str, bool> = roles
            .iter()
            .map(|(name, is_admin)| (name.as_str(), *is_admin))
            .collect();
        let mut held: BTreeMap<Uuid, BTreeSet<&str>> = BTreeMap::new();
        for (id, role) in &assigned {
            held.entry(*id).or_default().insert(role);
        }
        for (id, role) in &lent {
            // An administrator role is never lent.
            if is_admin.get(role.as_str()) == Some(&false) {
                held.entry(*id).or_default().insert(role);
            }
        }
        Ok(users
            .into_iter()
            .map(|(id, username, email, epoch)| {
                let mut roles = held.remove(&id).unwrap_or_default();
                roles.insert(AUTHENTICATED_ROLE);
                roles.retain(|role| is_admin.contains_key(role));
                let principal = Principal {
                    user: Some(UserSummary {
                        id,
                        username,
                        email,
                    }),
                    permissions: grants
                        .iter()
                        .filter(|(role, _)| roles.contains(role.as_str()))
                        .map(|(_, permission)| permission.clone())
                        .collect(),
                    is_admin: roles.iter().any(|role| is_admin.get(role) == Some(&true)),
                    roles: roles.into_iter().map(str::to_owned).collect(),
                };
                (id, (principal, epoch))
            })
            .collect())
    }

    /// [`principal_for`](Self::principal_for), read through `tx`'s own connection: a caller
    /// inside a write transaction never waits for a second connection of the pool (thirty-sixth
    /// review AC2), and sees what `tx` has written.
    pub async fn principal_in(tx: &mut Tx, user_id: Option<Uuid>) -> Result<Principal> {
        resolve(On::Tx(tx), user_id, None).await
    }

    ///
    /// Boxed ([`corlith_core::boxed`]).
    fn resolve(&self, user_id: Option<Uuid>, epoch: Option<i64>) -> Boxed<'_, Result<Principal>> {
        Box::pin(self.resolve_now(user_id, epoch))
    }

    async fn resolve_now(&self, user_id: Option<Uuid>, epoch: Option<i64>) -> Result<Principal> {
        resolve(On::Db(&self.db), user_id, epoch).await
    }
}

/// Where a principal is read: the pool, or one open transaction.
enum On<'a> {
    Db(&'a Db),
    Tx(&'a mut Tx),
}

impl On<'_> {
    async fn fetch_optional<T: FromAnyRow>(
        &mut self,
        statement: &impl Statement,
    ) -> Result<Option<T>> {
        match self {
            Self::Db(db) => db.fetch_optional(statement).await,
            Self::Tx(tx) => tx.fetch_optional(statement).await,
        }
    }

    async fn fetch_all<T: FromAnyRow>(&mut self, statement: &impl Statement) -> Result<Vec<T>> {
        match self {
            Self::Db(db) => db.fetch_all(statement).await,
            Self::Tx(tx) => tx.fetch_all(statement).await,
        }
    }
}

/// The principal of `user_id` (anonymous unless the account is active and, given `epoch`, its
/// credential epoch is still that), read on `on`.
async fn resolve(mut on: On<'_>, user_id: Option<Uuid>, epoch: Option<i64>) -> Result<Principal> {
    let user: Option<UserSummary> = match user_id {
        Some(id) => on
            .fetch_optional::<(Uuid, String, String, i64)>(
                &Query::select()
                    .columns(["id", "username", "email", "credential_epoch"])
                    .from("users")
                    .and_where(Expr::col("id").eq(id))
                    .and_where(Expr::col("status").eq("active"))
                    .to_owned(),
            )
            .await?
            .filter(|(.., current)| epoch.is_none_or(|epoch| epoch == *current))
            .map(|(id, username, email, _)| UserSummary {
                id,
                username,
                email,
            }),
        None => None,
    };
    let base_role = if user.is_some() {
        AUTHENTICATED_ROLE
    } else {
        ANONYMOUS_ROLE
    };
    let mut held = Expr::col("name").eq(base_role);
    if let Some(user) = &user {
        held = held.or(Expr::col("name").in_subquery(
            Query::select()
                .column("role")
                .from("user_roles")
                .and_where(Expr::col("user_id").eq(user.id))
                .to_owned(),
        ));
        // Lent roles, until they end; an administrator role is never lent.
        held = held.or(Expr::col("is_admin")
            .eq(false)
            .and(Expr::col("name").in_subquery(crate::loan::in_force(user.id))));
    }
    let roles: Vec<(String, bool)> = on
        .fetch_all(
            &Query::select()
                .columns(["name", "is_admin"])
                .from("roles")
                .and_where(held)
                .to_owned(),
        )
        .await?;
    let is_admin = roles.iter().any(|(_, is_admin)| *is_admin);
    let roles: Vec<String> = roles.into_iter().map(|(name, _)| name).collect();
    let permissions: Vec<(String,)> = if roles.is_empty() {
        Vec::new()
    } else {
        on.fetch_all(
            &Query::select()
                .distinct()
                .column("permission")
                .from("role_permissions")
                .and_where(Expr::col("role").is_in(roles.iter().map(String::as_str)))
                .to_owned(),
        )
        .await?
    };
    Ok(Principal {
        user,
        roles: roles.into_iter().collect(),
        permissions: permissions
            .into_iter()
            .map(|(permission,)| permission)
            .collect(),
        is_admin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> UserSummary {
        UserSummary {
            id: Uuid::now_v7(),
            username: "bob".into(),
            email: "bob@example.com".into(),
        }
    }

    #[test]
    fn anonymous_is_unauthenticated_when_lacking_a_permission() {
        let anonymous = Principal::anonymous(["content.view"]);
        assert!(!anonymous.is_authenticated());
        assert_eq!(anonymous.user_id(), None);
        assert!(anonymous.has_role(ANONYMOUS_ROLE));
        assert!(anonymous.can("content.view"));
        assert!(anonymous.require("content.view").is_ok());
        assert!(!anonymous.can("content.edit"));
        assert!(matches!(
            anonymous.require("content.edit"),
            Err(Error::Unauthenticated)
        ));
        assert_eq!(Principal::default().permissions.len(), 0);
    }

    #[test]
    fn users_lacking_a_permission_are_denied() {
        let bob = user();
        let principal = Principal {
            user: Some(bob.clone()),
            roles: BTreeSet::from([AUTHENTICATED_ROLE.to_owned()]),
            permissions: BTreeSet::from(["a.b".to_owned()]),
            is_admin: false,
        };
        assert!(principal.is_authenticated());
        assert_eq!(principal.user_id(), Some(bob.id));
        assert!(principal.can_any(["x.y", "a.b"]));
        assert!(!principal.can_any(["x.y"]));
        assert!(!principal.can_any([]));
        assert!(
            matches!(principal.require("x.y"), Err(Error::AccessDenied(m)) if m.contains("x.y"))
        );
    }

    #[test]
    fn admin_implies_every_permission() {
        let admin = Principal {
            user: Some(user()),
            roles: BTreeSet::new(),
            permissions: BTreeSet::new(),
            is_admin: true,
        };
        assert!(admin.can("anything.at.all"));
        assert!(admin.can_any(["whatever"]));
        assert!(admin.require("plugin.install").is_ok());
    }

    #[test]
    fn serializes_only_public_data() {
        let principal = Principal::anonymous(["content.view"]);
        let json = serde_json::to_value(&principal).expect("serializes");
        assert_eq!(
            json,
            serde_json::json!({
                "user": null,
                "roles": ["anonymous"],
                "permissions": ["content.view"],
                "is_admin": false
            })
        );
        let back: Principal = serde_json::from_value(json).expect("deserializes");
        assert_eq!(back, principal);
    }
}
