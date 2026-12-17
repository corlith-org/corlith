//! Roles and role ↔ permission grants.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_core::{
    Error, Identifier, Permission, PermissionRegistry, Result, ValidationErrors, msg,
};
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query, SelectStatement};
use corlith_db::{Db, insert_ignore};
use serde::{Deserialize, Serialize};

use crate::db::{UniqueField, built, map_unique};

/// Columns selected into a [`Role`].
const ROLE_COLUMNS: [&str; 5] = ["name", "label", "position", "is_admin", "locked"];

fn select_roles() -> SelectStatement {
    Query::select()
        .columns(ROLE_COLUMNS)
        .from("roles")
        .to_owned()
}

const LABEL_MAX_LEN: usize = 128;

/// A role. Admin roles hold every permission implicitly and never have grant rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Role {
    pub name: String,
    pub label: String,
    pub position: i32,
    pub is_admin: bool,
    /// Built-in: cannot be deleted and `is_admin` cannot change.
    pub locked: bool,
}

/// Input for [`RoleService::create`].
#[derive(Debug, Clone, Default)]
pub struct NewRole {
    /// An [`Identifier`].
    pub name: String,
    pub label: String,
    pub position: i32,
    pub is_admin: bool,
}

/// Input for [`RoleService::update`]; `None` leaves a field unchanged.
#[derive(Debug, Clone, Default)]
pub struct RoleUpdate {
    pub label: Option<String>,
    pub position: Option<i32>,
    pub is_admin: Option<bool>,
}

/// Everything the admin permissions screen needs.
#[derive(Debug, Clone, Serialize)]
pub struct PermissionMatrix {
    /// Ordered by position, then name.
    pub roles: Vec<Role>,
    /// Every declared permission, ordered by id.
    pub permissions: Vec<Permission>,
    /// Explicit grants per role name; every role has an entry. Admin roles' sets are empty
    /// because they hold everything implicitly — use [`PermissionMatrix::has`].
    pub grants: BTreeMap<String, BTreeSet<String>>,
}

impl PermissionMatrix {
    /// Whether `role` holds `permission`, counting admin roles' implicit grants.
    pub fn has(&self, role: &str, permission: &str) -> bool {
        self.roles.iter().any(|r| r.name == role && r.is_admin)
            || self
                .grants
                .get(role)
                .is_some_and(|granted| granted.contains(permission))
    }
}

/// Roles and their permission grants. Grants are validated against the registry.
#[derive(Debug, Clone)]
pub struct RoleService {
    pub(crate) db: Db,
    registry: Arc<PermissionRegistry>,
    pub(crate) mint: Option<crate::gate::MintId>,
}

impl RoleService {
    /// A service over `db`.
    pub fn new(db: Db, registry: Arc<PermissionRegistry>) -> Self {
        Self {
            db,
            registry,
            mint: None,
        }
    }

    /// This service on another handle of the database, e.g. a [`corlith_db::Scope`]'s, so
    /// its reads and writes join that transaction.
    pub fn on(&self, db: Db) -> Self {
        Self {
            db,
            registry: Arc::clone(&self.registry),
            mint: self.mint.clone(),
        }
    }

    /// This service admitting witnesses of `mint` only (see [`crate::GateMint`]); refused
    /// if it is bound already.
    pub fn bound_to(mut self, mint: &crate::GateMint) -> Result<Self> {
        crate::gate::bind(&mut self.mint, mint)?;
        Ok(self)
    }

    /// All roles, ordered by position then name.
    pub async fn list(&self) -> Result<Vec<Role>> {
        self.db
            .fetch_all(
                &select_roles()
                    .order_by("position", Order::Asc)
                    .order_by("name", Order::Asc)
                    .to_owned(),
            )
            .await
    }

    pub async fn get(&self, name: &str) -> Result<Role> {
        self.db
            .fetch_optional(
                &select_roles()
                    .and_where(Expr::col("name").eq(name))
                    .to_owned(),
            )
            .await?
            .ok_or_else(|| Error::not_found("role"))
    }

    pub async fn create(&self, gate: &crate::Authorized, new: NewRole) -> Result<Role> {
        gate.admitted_by(self.mint.as_ref())?;
        let label = new.label.trim();
        let mut errors = ValidationErrors::new();
        if Identifier::new(new.name.as_str()).is_err() {
            errors.add("name", msg!("auth-role-name-invalid"));
        }
        check_label(&mut errors, label);
        errors.into_result()?;

        self.db
            .execute(
                &Query::insert()
                    .into_table("roles")
                    .columns(["name", "label", "position", "is_admin"])
                    .values([
                        new.name.as_str().into(),
                        label.into(),
                        new.position.into(),
                        new.is_admin.into(),
                    ])
                    .map_err(built)?
                    .to_owned(),
            )
            .await
            .map_err(|error| {
                map_unique(
                    error,
                    &[UniqueField {
                        constraint: "roles_name_key",
                        field: "name",
                        message: msg!("auth-already-in-use"),
                    }],
                )
            })?;
        self.get(&new.name).await
    }

    /// Change label, position or the admin flag. Making a role admin drops its explicit
    /// grants (they become implicit). Built-in roles keep their admin flag.
    pub async fn update(
        &self,
        gate: &crate::Authorized,
        name: &str,
        update: RoleUpdate,
    ) -> Result<Role> {
        gate.admitted_by(self.mint.as_ref())?;
        let role = self.get(name).await?;
        let label = update.label.as_deref().map(str::trim);
        let mut errors = ValidationErrors::new();
        if let Some(label) = label {
            check_label(&mut errors, label);
        }
        if role.locked
            && update
                .is_admin
                .is_some_and(|is_admin| is_admin != role.is_admin)
        {
            errors.add("is_admin", msg!("auth-role-builtin-admin"));
        }
        errors.into_result()?;

        let mut statement = Query::update();
        statement
            .table("roles")
            .and_where(Expr::col("name").eq(name));
        if let Some(label) = label {
            statement.value("label", label);
        }
        if let Some(position) = update.position {
            statement.value("position", position);
        }
        if let Some(is_admin) = update.is_admin {
            statement.value("is_admin", is_admin);
        }
        let mut tx = self.db.begin_write().await?;
        if label.is_some() || update.position.is_some() || update.is_admin.is_some() {
            tx.execute(&statement).await?;
        }
        let updated: Role = tx
            .fetch_optional(
                &select_roles()
                    .and_where(Expr::col("name").eq(name))
                    .to_owned(),
            )
            .await?
            .ok_or_else(|| Error::not_found("role"))?;
        if updated.is_admin {
            tx.execute(
                &Query::delete()
                    .from_table("role_permissions")
                    .and_where(Expr::col("role").eq(name))
                    .to_owned(),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(updated)
    }

    /// Delete a role, its grants and its assignments. Built-in roles cannot be deleted.
    pub async fn delete(&self, gate: &crate::Authorized, name: &str) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        let role = self.get(name).await?;
        if role.locked {
            return Err(Error::conflict(format!(
                "role `{name}` is built in and cannot be deleted"
            )));
        }
        self.db
            .execute(
                &Query::delete()
                    .from_table("roles")
                    .and_where(Expr::col("name").eq(name))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    /// Grant one declared permission. Granting twice is a no-op.
    pub async fn grant(
        &self,
        gate: &crate::Authorized,
        role: &str,
        permission: &str,
    ) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        self.check_declared([permission])?;
        self.grantable(role).await?;
        // The affected-row count of an ignored insert differs between backends; nothing
        // here depends on it.
        self.db
            .execute(
                &Query::insert()
                    .into_table("role_permissions")
                    .columns(["role", "permission"])
                    .values([role.into(), permission.into()])
                    .map_err(built)?
                    .on_conflict(insert_ignore(&["role", "permission"]))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    /// Revoke one permission (declared or not). Revoking a missing grant is a no-op.
    pub async fn revoke(
        &self,
        gate: &crate::Authorized,
        role: &str,
        permission: &str,
    ) -> Result<()> {
        gate.admitted_by(self.mint.as_ref())?;
        self.get(role).await?;
        self.db
            .execute(
                &Query::delete()
                    .from_table("role_permissions")
                    .and_where(Expr::col("role").eq(role))
                    .and_where(Expr::col("permission").eq(permission))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    /// Replace the role's grants with exactly `permissions`.
    pub async fn set_permissions<I, S>(
        &self,
        gate: &crate::Authorized,
        role: &str,
        permissions: I,
    ) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        gate.admitted_by(self.mint.as_ref())?;
        let permissions: Vec<String> = permissions
            .into_iter()
            .map(Into::into)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        self.check_declared(permissions.iter().map(String::as_str))?;
        self.grantable(role).await?;

        let mut tx = self.db.begin_write().await?;
        tx.execute(
            &Query::delete()
                .from_table("role_permissions")
                .and_where(Expr::col("role").eq(role))
                .to_owned(),
        )
        .await?;
        if !permissions.is_empty() {
            let mut insert = Query::insert();
            insert
                .into_table("role_permissions")
                .columns(["role", "permission"]);
            for permission in &permissions {
                insert
                    .values([role.into(), permission.as_str().into()])
                    .map_err(built)?;
            }
            tx.execute(&insert).await?;
        }
        tx.commit().await
    }

    /// Explicitly granted permissions, ordered. Empty for admin roles (implicit grants).
    pub async fn permissions_of(&self, role: &str) -> Result<Vec<String>> {
        self.get(role).await?;
        let rows: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .column("permission")
                    .from("role_permissions")
                    .and_where(Expr::col("role").eq(role))
                    .order_by("permission", Order::Asc)
                    .to_owned(),
            )
            .await?;
        Ok(rows.into_iter().map(|(permission,)| permission).collect())
    }

    pub async fn matrix(&self) -> Result<PermissionMatrix> {
        let roles = self.list().await?;
        let rows: Vec<(String, String)> = self
            .db
            .fetch_all(
                &Query::select()
                    .columns(["role", "permission"])
                    .from("role_permissions")
                    .to_owned(),
            )
            .await?;
        let mut grants: BTreeMap<String, BTreeSet<String>> = roles
            .iter()
            .map(|role| (role.name.clone(), BTreeSet::new()))
            .collect();
        for (role, permission) in rows {
            grants.entry(role).or_default().insert(permission);
        }
        Ok(PermissionMatrix {
            roles,
            permissions: self.registry.all(),
            grants,
        })
    }

    /// Delete grants of permissions no longer declared (e.g. after a plugin was removed).
    /// Returns the number of grants deleted.
    pub async fn prune_unknown(&self, gate: &crate::Authorized) -> Result<u64> {
        gate.admitted_by(self.mint.as_ref())?;
        let granted: Vec<(String,)> = self
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("permission")
                    .from("role_permissions")
                    .to_owned(),
            )
            .await?;
        let unknown: Vec<String> = granted
            .into_iter()
            .map(|(permission,)| permission)
            .filter(|permission| !self.registry.contains(permission))
            .collect();
        if unknown.is_empty() {
            return Ok(0);
        }
        self.db
            .execute(
                &Query::delete()
                    .from_table("role_permissions")
                    .and_where(Expr::col("permission").is_in(unknown.iter().map(String::as_str)))
                    .to_owned(),
            )
            .await
    }

    fn check_declared<'a>(&self, permissions: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let mut errors = ValidationErrors::new();
        for permission in permissions {
            if !self.registry.contains(permission) {
                errors.add(
                    "permissions",
                    msg!("auth-role-unknown-permission", permission = permission),
                );
            }
        }
        errors.into_result()
    }

    /// The role, provided it can carry explicit grants.
    async fn grantable(&self, name: &str) -> Result<Role> {
        let role = self.get(name).await?;
        if role.is_admin {
            return Err(Error::invalid(
                "permissions",
                msg!("auth-role-admin-implicit"),
            ));
        }
        Ok(role)
    }
}

fn check_label(errors: &mut ValidationErrors, label: &str) {
    if label.is_empty() || label.chars().count() > LABEL_MAX_LEN {
        errors.add("label", msg!("auth-role-label-length", max = LABEL_MAX_LEN));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str, is_admin: bool) -> Role {
        Role {
            name: name.into(),
            label: name.into(),
            position: 0,
            is_admin,
            locked: false,
        }
    }

    #[test]
    fn matrix_counts_implicit_admin_grants() {
        let matrix = PermissionMatrix {
            roles: vec![role("admin", true), role("editor", false)],
            permissions: Vec::new(),
            grants: BTreeMap::from([
                ("admin".to_owned(), BTreeSet::new()),
                ("editor".to_owned(), BTreeSet::from(["a.b".to_owned()])),
            ]),
        };
        assert!(matrix.has("admin", "anything"));
        assert!(matrix.has("editor", "a.b"));
        assert!(!matrix.has("editor", "c.d"));
        assert!(!matrix.has("ghost", "a.b"));
    }

    #[test]
    fn labels() {
        let mut errors = ValidationErrors::new();
        check_label(&mut errors, "Editor");
        assert!(errors.is_empty());
        check_label(&mut errors, "");
        check_label(&mut errors, &"x".repeat(LABEL_MAX_LEN + 1));
        assert_eq!(errors.get("label").len(), 2);
    }
}
