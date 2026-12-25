//! Renaming a subtype together with its permissions and every role's grants of them.
//!
//! The subtype (its document, its entities and the reference settings naming it) and the
//! grants live in different crates' tables, but they move in **one transaction**: under the
//! entity-access lock and the [`governance`](crate::governance) lock, the lock's
//! transaction (a [`corlith_db::Scope`]) grants every role holding `<type>.<old>.<action>`
//! the matching `<type>.<new>.<action>`, renames the subtype (the entity crate's own
//! transaction becomes a savepoint in it) and revokes the old grants. It commits as a
//! whole: every other reader sees either the old subtype with the old grants or the new
//! subtype with the new grants, and a failure or crash changes nothing — so no journal or
//! startup recovery is needed. The permission registry (in memory) is re-declared from
//! the stored subtypes afterwards, whether the rename committed or not.
//!
//! As with any grant change, a request that resolved its principal before the commit
//! and checks access after it is judged by the grants it resolved.

use corlith_core::{Error, Identifier, Result, msg};
use corlith_entity::Subtype;

use crate::access::{SUBTYPE_ACTIONS, subtype_permission, subtype_permissions};
use crate::context::AppContext;
use crate::governance::Actor;

/// Rename subtype `name` of `entity_type` to `new_name`, moving its permissions and every
/// role's grants of them (see the module documentation).
pub async fn rename_subtype(
    ctx: &AppContext,
    actor: &Actor,
    entity_type: &Identifier,
    name: &Identifier,
    new_name: Identifier,
) -> Result<Subtype> {
    let access = &ctx.entity_access;
    let _sync = access.sync_guard().await;
    let outcome = rename_locked(ctx, actor, entity_type, name, new_name).await;
    // Declares the renamed subtype's permissions and drops the old ones after a commit, and
    // drops the ones registered for the attempt after a failure.
    let declared = access.declare_all().await;
    let renamed = outcome?;
    declared?;
    Ok(renamed)
}

async fn rename_locked(
    ctx: &AppContext,
    actor: &Actor,
    entity_type: &Identifier,
    name: &Identifier,
    new_name: Identifier,
) -> Result<Subtype> {
    let access = &ctx.entity_access;
    // Under the lock with the plugin state this process holds being the stored one: the
    // plugins bound to the subtype by name are read as they are now (fifth review V2).
    let lock = ctx.plugins.lock_gate(&ctx.governance).await?;
    lock.require(actor, crate::governance::STRUCTURE_ADMINISTER)
        .await?;
    let subtypes = ctx.subtypes.on(lock.db());
    // Fail early (and change nothing) on an unknown subtype or a taken name.
    let current = subtypes.get(entity_type, name).await?;
    if name == &new_name {
        return Err(Error::invalid("name", msg!("kernel-subtype-rename-same")));
    }
    if subtypes.get(entity_type, &new_name).await.is_ok() {
        return Err(Error::invalid(
            "name",
            msg!("kernel-subtype-rename-taken", name = new_name.as_str()),
        ));
    }
    // Plugin hooks bind to the literal subtype name: renaming it would silently lift every
    // restriction a plugin applies to it. Refused (a conflict naming the plugins).
    let warnings = ctx
        .plugins
        .refuse_while_bound(entity_type, name, "renaming")
        .await?;
    // Plugins installed but not running that would restrict it: recorded, so enabling or
    // approving them afterwards needs the rename acknowledged (sixth review W7).
    let noted = ctx
        .plugins
        .note_while_dormant(
            lock.db(),
            &[(
                entity_type.clone(),
                name.clone(),
                format!("the subtype `{entity_type}.{name}` was renamed to `{new_name}`"),
            )],
        )
        .await?;
    let mut target = current.clone();
    target.name = new_name.clone();
    // The new permissions must be declared before they can be granted.
    for permission in subtype_permissions(&target) {
        access.registry().register(permission)?;
    }
    let moves: Vec<(String, String)> = SUBTYPE_ACTIONS
        .iter()
        .map(|action| {
            (
                subtype_permission(entity_type.as_str(), name.as_str(), action),
                subtype_permission(entity_type.as_str(), new_name.as_str(), action),
            )
        })
        .collect();
    lock.move_grants(
        actor,
        &moves,
        &format!("subtype {entity_type}.{name} renamed to {new_name}"),
    )
    .await?;
    let renamed = subtypes.rename(entity_type, name, new_name).await?;
    // Its items' keys are unique within the type: they move with it, as the documents below that
    // name an item by its type and key do.
    let freed_keys =
        crate::keys::rename_subtype(&lock.db(), entity_type, name, &renamed.name).await?;
    // Every configuration document that names it moves with it, through the same store and
    // transaction: whatever decides by the name (review stages above all) keeps deciding the
    // same way (sixteenth review G1). Each registered schema says what its documents name.
    let rename = corlith_entity::SubtypeRename {
        entity_type: entity_type.clone(),
        from: name.clone(),
        to: renamed.name.clone(),
    };
    let documents = subtypes.config().rename_subtype(&rename).await?;
    // The search index's documents follow the rows they index.
    corlith_search::index::rename_subtype(
        &lock.db(),
        entity_type.as_str(),
        name.as_str(),
        renamed.name.as_str(),
    )
    .await?;
    drop(subtypes);
    lock.record(
        actor,
        crate::governance::actions::SUBTYPE_RENAME,
        crate::governance::Target::subtype(entity_type.as_str(), name.as_str()),
        serde_json::json!({
            "to": renamed.name,
            "warnings": warnings,
            "documents": documents,
            // Retired keys of a former type of the new name, now of other items (eightieth review BU6).
            "freed_keys": freed_keys,
        }),
    )
    .await?;
    lock.release().await?;
    drop(noted);
    Ok(renamed)
}
