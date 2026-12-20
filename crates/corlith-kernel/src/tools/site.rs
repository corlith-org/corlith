//! What a tool's body is handed in place of the site (thirty-eighth review AE3, AE4): a view
//! that reads only, for its plan ([`Reads`]), and a handle whose writes act as its bound invoker
//! through the authority gate, for its commit ([`Writes`]). Neither gives the body the site's
//! context, its database pool, the gate's transaction or a service that can write, and
//! neither takes an actor from the body: each acts as the invoker the executor bound.

use std::collections::BTreeMap;

use corlith_auth::{NewRole, Role, User, UserStatus};
use corlith_core::Result;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Invoker, SiteFacts};
use crate::config_transfer::Documents;
use crate::context::AppContext;
use crate::governance::{self, Actor, CACHE_CLEAR, Source, UserChange};
use crate::jobs::{JobCount, JobFilter, JobInfo};

impl corlith_tools::Site<Invoker> for AppContext {
    type Reads<'a> = Reads<'a>;
    type Writes<'a> = Writes<'a>;

    fn reads<'a>(&'a self, invoker: &'a Invoker) -> Reads<'a> {
        Reads { ctx: self, invoker }
    }

    fn writes<'a>(&'a self, invoker: &'a Invoker) -> Writes<'a> {
        Writes { ctx: self, invoker }
    }
}

/// A plan's view of the site: reads only, as the plan's invoker (bound to reading: the gate
/// records nothing for it). It has no method that writes, so a write from a plan does not
/// compile.
pub struct Reads<'a> {
    ctx: &'a AppContext,
    invoker: &'a Invoker,
}

impl std::fmt::Debug for Reads<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reads")
            .field("invoker", self.invoker)
            .finish_non_exhaustive()
    }
}

/// The actor of an import: recorded as one (as the admin's import is), with the front it came
/// through kept beside it.
fn importer(invoker: &Invoker) -> Actor {
    invoker.actor().clone().via(Source::Import)
}

impl Reads<'_> {
    /// Refused unless the invoker holds `permission` now, as the gate reads it (narrowed to
    /// its scope).
    pub async fn require(&self, permission: &str) -> Result<()> {
        governance::require_now(self.ctx, self.invoker.actor(), permission).await
    }

    /// Role `name` (not found if there is none).
    pub async fn role(&self, name: &str) -> Result<Role> {
        self.ctx.roles.get(name).await
    }

    /// Every role.
    pub async fn roles(&self) -> Result<Vec<Role>> {
        self.ctx.roles.list().await
    }

    /// What role `name` is granted.
    pub async fn role_permissions(&self, name: &str) -> Result<Vec<String>> {
        self.ctx.roles.permissions_of(name).await
    }

    /// Whether the site declares `permission`.
    pub fn declares(&self, permission: &str) -> bool {
        self.ctx.permissions.contains(permission)
    }

    /// The account named `username`, if there is one.
    pub async fn user_named(&self, username: &str) -> Result<Option<User>> {
        self.ctx.users.find_by_username(username).await
    }

    /// Every configuration document the invoker administers, as the gate reads its authority
    /// now (never past its scope): secrets redacted but for the command-line operator.
    pub async fn exported_configuration(&self) -> Result<BTreeMap<String, Value>> {
        let actor = self.invoker.actor();
        let authority = governance::authority_now(self.ctx, actor).await?;
        crate::config_transfer::export_documents_within(self.ctx, &authority, actor.is_operator())
            .await
    }

    /// What importing `documents` would change, as an import by the invoker: the gate's
    /// preview, which writes nothing ([`governance::preview_import`]).
    pub async fn preview_import(
        &self,
        documents: Documents,
    ) -> Result<corlith_entity::ImportSummary> {
        governance::preview_import(self.ctx, &importer(self.invoker), documents).await
    }

    /// The search index's status.
    pub async fn search_status(&self) -> Result<Value> {
        crate::search::status(self.ctx).await
    }

    /// The background jobs `filter` selects, newest first.
    pub async fn jobs(&self, filter: &JobFilter) -> Result<Vec<JobInfo>> {
        self.ctx.jobs.jobs().list(filter).await
    }

    /// How many jobs there are, by queue and state.
    pub async fn job_counts(&self) -> Result<Vec<JobCount>> {
        self.ctx.jobs.jobs().counts().await
    }

    /// The migration steps recorded as applied: provider, name and step.
    pub async fn applied_steps(&self) -> Result<Vec<(String, String, i32)>> {
        self.ctx.db.applied_steps().await
    }

    /// What the application was built from.
    pub fn facts(&self) -> &SiteFacts {
        &self.ctx.facts
    }

    /// The database backend's name.
    pub fn database_backend(&self) -> &'static str {
        self.ctx.db.backend().name()
    }

    /// Where public and private files are stored.
    pub fn storage(&self) -> (String, String) {
        let media = self.ctx.media.settings();
        (media.public_backend.clone(), media.private_backend.clone())
    }

    /// The mail transport and whether it is configured.
    pub fn mail(&self) -> (&'static str, bool) {
        (
            self.ctx.mail.transport_kind(),
            self.ctx.mail.is_configured(),
        )
    }

    /// The cache backend's setting, as JSON.
    pub fn cache_backend(&self) -> Result<Value> {
        serde_json::to_value(self.ctx.settings.cache.backend).map_err(corlith_core::Error::internal)
    }
}

/// A commit's handle on the site: every write acts as the commit's bound invoker through the
/// authority gate, which checks it again under its lock and records it. A tool declared `read`
/// is handed one too, and every write of it is refused by the gate (its invoker is bound to
/// reading).
pub struct Writes<'a> {
    ctx: &'a AppContext,
    invoker: &'a Invoker,
}

impl std::fmt::Debug for Writes<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Writes")
            .field("invoker", self.invoker)
            .finish_non_exhaustive()
    }
}

impl Writes<'_> {
    /// Clear every cache on every instance, recorded as `cache.clear` with `summary`.
    pub async fn clear_caches(&self, summary: Value) -> Result<()> {
        let ctx = self.ctx;
        governance::run_cache_action(
            ctx,
            self.invoker.actor(),
            CACHE_CLEAR,
            "all",
            summary,
            || crate::pages::clear_all(&ctx.cache),
            |()| json!({}),
        )
        .await
    }

    /// Create an account (the gate's `create_user`).
    pub async fn create_user(&self, change: UserChange) -> Result<User> {
        governance::create_user(self.ctx, self.invoker.actor(), change).await
    }

    /// Set account `id`'s status (the gate's `set_user_status`: the last active administrator
    /// is not blocked).
    pub async fn set_user_status(&self, id: Uuid, status: UserStatus) -> Result<User> {
        governance::set_user_status(self.ctx, self.invoker.actor(), id, status).await
    }

    /// Create a role (not an administrator role) with `grants`, atomically.
    pub async fn create_role(&self, new: NewRole, grants: Vec<String>) -> Result<Role> {
        governance::create_role_with_grants(self.ctx, self.invoker.actor(), new, grants, false)
            .await
    }

    /// Import `documents` as the invoker (the gate's `import_config`, recorded as an import
    /// with the front it came through).
    pub async fn import_configuration(
        &self,
        documents: Documents,
    ) -> Result<corlith_entity::ImportSummary> {
        governance::import_config(self.ctx, &importer(self.invoker), documents, false).await
    }
}
