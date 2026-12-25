//! The effective restriction set of a plugin version, and what a version change removes
//! from it.
//!
//! **Invariant.** For a plugin that is meant to be enabled, any change that removes or
//! weakens a restriction it currently supplies is a review reason in every install-gate
//! mode and is never activated automatically. A restriction is a hook whose class fails
//! closed when the plugin is absent, delivered with the authority to influence it
//! ([`crate::hook_policy::HookPolicy::restrictions`]): its hook (and with it its scope:
//! entity type and subtype) and its delivery strength given the granted capabilities. So a
//! version change *removes* a restriction when the new set has no restriction covering it:
//!
//! * the hook is gone;
//! * its scope narrowed (`entity.content.access` became `entity.content.article.access`);
//! * it became observe-only because the write capability that gives it force is gone.
//!
//! A restriction is covered by the same hook, or by the type-wide hook of the same event
//! (`entity.content.access` covers `entity.content.article.access`). Dropping a manifest's
//! `security_critical` declaration is a review reason too, and a change is
//! security-critical if the old *or* the new version is. The same rule applies to
//! installs, rollbacks, activations, approvals of staged candidates and recoveries
//! ([`crate::PluginManager`]).
//!
//! **What the invariant does not cover.** It compares what manifests and grants show; it
//! cannot see what a handler does. Not covered, and reviewed by no rule here:
//!
//! * a hook that is kept but whose handler now always allows (or allows more): the new
//!   version restricts exactly as much *by its manifest*, so the change is not a removal;
//! * the plugin's own settings or key/value data switching enforcement off (a setting such
//!   as `enforce = false`, a KV flag the plugin consults): no version changes at all;
//! * site structure outside the plugin, such as renaming the subtype a subtype-scoped hook
//!   names (`entity.content.secret.access` then never fires), or the subtype name a
//!   type-level hook branches on: the kernel must refuse or confirm such changes
//!   ([`crate::PluginManager::subtype_subscribers`],
//!   [`crate::PluginManager::type_restrictors`], [`crate::PluginManager::subtype_bindings`]).
//!
//! This is why upgrades of security-critical packages are staged for a human's approval
//! (the default `stage_security_critical` install gate) rather than activated because the
//! restriction diff is empty, and why changing a security-critical plugin's settings
//! deserves the same care as changing who may do what.

use std::collections::BTreeSet;

use crate::capability::Capability;
use crate::hook_policy::{OnFailure, RestrictionHook};
use crate::manifest::Manifest;

/// What stands for the gate among restrictions: no hook, but closing parts of the site.
const SITE_GATE: &str = "site:gate";

/// Whether `new` in the place of `old` opens what `old` closed of the site: the host lets go of the
/// rules of a package that runs without asking for `site:gate`. For an administrator to decide,
/// like every restriction that goes.
pub fn opens_site(old: &Manifest, new: &Manifest) -> bool {
    let gate = &Capability::SiteGate;
    old.capabilities.contains(gate) && !new.capabilities.contains(gate)
}

/// The restriction that goes with it, for a review to show.
pub fn site_gate() -> RestrictionHook {
    RestrictionHook {
        hook: SITE_GATE.to_owned(),
        priority: 0,
        entity_type: None,
        on_failure: OnFailure::Deny,
    }
}

/// Whether `new` restricts at least what `old` does.
pub fn covers(new: &RestrictionHook, old: &RestrictionHook) -> bool {
    if !new.on_failure.fails_closed() {
        return false;
    }
    if new.hook == old.hook {
        return true;
    }
    // `entity.<type>.<event>` covers `entity.<type>.<subtype>.<event>`.
    let wide: Vec<&str> = new.hook.split('.').collect();
    let narrow: Vec<&str> = old.hook.split('.').collect();
    matches!(
        (wide.as_slice(), narrow.as_slice()),
        (["entity", wide_type, wide_event], ["entity", narrow_type, _, narrow_event])
            if wide_type == narrow_type && wide_event == narrow_event
    )
}

/// The restrictions of `old` that nothing in `new` covers, in `old`'s order.
pub fn removed(old: &[RestrictionHook], new: &[RestrictionHook]) -> Vec<RestrictionHook> {
    let mut seen = BTreeSet::new();
    old.iter()
        .filter(|restriction| !new.iter().any(|kept| covers(kept, restriction)))
        .filter(|restriction| seen.insert(restriction.hook.clone()))
        .cloned()
        .collect()
}

/// The union of several restriction sets (first occurrence of each hook kept), in order.
pub fn union<'a>(sets: impl IntoIterator<Item = &'a [RestrictionHook]>) -> Vec<RestrictionHook> {
    let mut seen = BTreeSet::new();
    sets.into_iter()
        .flatten()
        .filter(|restriction| seen.insert(restriction.hook.clone()))
        .cloned()
        .collect()
}

/// The hook names of `restrictions`, in order.
pub fn names(restrictions: &[RestrictionHook]) -> Vec<String> {
    restrictions
        .iter()
        .map(|restriction| restriction.hook.clone())
        .collect()
}

/// One review reason per removed restriction, and one for a dropped declaration.
pub fn reasons(removed: &[RestrictionHook], drops_security_critical: bool) -> Vec<String> {
    let mut reasons: Vec<String> = removed
        .iter()
        .map(|restriction| {
            if restriction.hook == SITE_GATE {
                return format!(
                    "no longer asks for `{SITE_GATE}`: what the running version closed of the site \
                     would be open to everyone"
                );
            }
            format!(
                "removes the restriction `{}` the running version supplies (its hook is \
                 gone, narrower, or no longer has the authority to {})",
                restriction.hook,
                match restriction.on_failure {
                    OnFailure::Veto => "veto",
                    _ => "deny",
                }
            )
        })
        .collect();
    if drops_security_critical {
        reasons.push(
            "no longer declares itself security-critical (the running version does)".to_owned(),
        );
    }
    reasons
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_policy::OnFailure;

    fn restriction(hook: &str, on_failure: OnFailure) -> RestrictionHook {
        RestrictionHook {
            hook: hook.to_owned(),
            priority: 0,
            entity_type: None,
            on_failure,
        }
    }

    #[test]
    fn coverage_follows_hook_and_scope() {
        let wide = restriction("entity.content.access", OnFailure::Deny);
        let narrow = restriction("entity.content.article.access", OnFailure::Deny);
        let other = restriction("entity.user.access", OnFailure::Deny);
        let veto = restriction("entity.content.before_delete", OnFailure::Veto);
        assert!(covers(&wide, &wide) && covers(&wide, &narrow));
        assert!(!covers(&narrow, &wide), "a narrower scope covers less");
        assert!(!covers(&other, &wide) && !covers(&veto, &wide));
        assert!(!covers(
            &restriction("entity.content.access", OnFailure::Skip),
            &wide
        ));
        assert!(!covers(
            &restriction("entity.content.article.access", OnFailure::Deny),
            &restriction("entity.content.page.access", OnFailure::Deny)
        ));
        assert_eq!(
            removed(&[wide.clone(), veto.clone()], std::slice::from_ref(&narrow)),
            [wide.clone(), veto.clone()]
        );
        assert!(removed(std::slice::from_ref(&narrow), std::slice::from_ref(&wide)).is_empty());
        assert_eq!(
            removed(&[wide.clone(), wide.clone()], &[]),
            std::slice::from_ref(&wide),
            "deduplicated"
        );
        let both = union([
            std::slice::from_ref(&wide),
            &[wide.clone(), veto.clone()][..],
        ]);
        assert_eq!(
            names(&both),
            ["entity.content.access", "entity.content.before_delete"]
        );
        let reasons = reasons(&[wide, veto], true);
        assert_eq!(reasons.len(), 3);
        assert!(reasons[0].contains("deny") && reasons[1].contains("veto"));
        assert!(reasons[2].contains("security-critical"));
    }
}
