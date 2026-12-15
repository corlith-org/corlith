//! The witness every raw authority mutator requires ([`Authorized`]).
//!
//! The mutators of this crate that change who may do what — accounts (`UserService::create`,
//! `update`, `delete`, `set_password`, `assign_roles`, `end_sessions`), roles and grants
//! (`RoleService::create`, `update`, `delete`, `grant`, `revoke`, `set_permissions`,
//! `prune_unknown`) and the token flows (`verify_email`, `reset_password`) — take an
//! `&Authorized` argument, and a witness comes only from a [`GateMint`].
//!
//! There is no process-wide mint to claim (and so nothing to claim first): the application
//! makes one mint when it is built, binds its user and role services to it
//! ([`UserService::bound_to`](crate::UserService::bound_to),
//! [`RoleService::bound_to`](crate::RoleService::bound_to)) and moves the mint into its
//! authority gate (`corlith_kernel::governance`), which never hands it out. A bound service
//! refuses a witness from any other mint, so code holding the application's services
//! cannot use them with a mint of its own; a binding cannot be changed. An unbound service
//! (a standalone tool's) accepts any witness.
//!
//! This is defence in depth for compiled-in code, not a sandbox: native modules are trusted
//! (see `docs/ARCHITECTURE.md`, "Trust"). Tests get witnesses from
//! [`crate::testing::authorized`] (feature `testing`, never enabled in a production build).

use std::sync::Arc;

use corlith_core::{Error, Result};

/// Proof that a raw authority change is made by the authority gate. Cannot be built
/// outside this crate except through [`GateMint::witness`] (and the `testing` feature).
#[derive(Debug)]
pub struct Authorized(Origin);

#[derive(Debug)]
enum Origin {
    Mint(Arc<()>),
    /// From the `testing` fixtures: admitted by every service.
    #[cfg(any(test, feature = "testing"))]
    Testing,
}

/// The identity of the mint a service is bound to.
#[derive(Debug, Clone)]
pub(crate) struct MintId(Arc<()>);

impl Authorized {
    /// For the `testing` fixtures.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) const fn internal() -> Self {
        Self(Origin::Testing)
    }

    /// Refuse this witness unless it comes from the mint `bound` names (a service bound to
    /// no mint admits every witness).
    pub(crate) fn admitted_by(&self, bound: Option<&MintId>) -> Result<()> {
        let Some(MintId(bound)) = bound else {
            return Ok(());
        };
        match &self.0 {
            Origin::Mint(mint) if Arc::ptr_eq(mint, bound) => Ok(()),
            #[cfg(any(test, feature = "testing"))]
            Origin::Testing => Ok(()),
            Origin::Mint(_) => Err(Error::access_denied(
                "this witness comes from another authority gate than the service's own",
            )),
        }
    }
}

/// A source of [`Authorized`] witnesses (see the module documentation).
#[derive(Debug, Default)]
pub struct GateMint(Arc<()>);

impl GateMint {
    pub fn new() -> Self {
        Self(Arc::new(()))
    }

    /// A witness for one gated change.
    pub fn witness(&self) -> Authorized {
        Authorized(Origin::Mint(Arc::clone(&self.0)))
    }

    pub(crate) fn id(&self) -> MintId {
        MintId(Arc::clone(&self.0))
    }
}

/// Bind a service's mint, once.
pub(crate) fn bind(current: &mut Option<MintId>, mint: &GateMint) -> Result<()> {
    if current.is_some() {
        return Err(Error::access_denied(
            "this service is already bound to an authority gate",
        ));
    }
    *current = Some(mint.id());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn witnesses_are_admitted_only_by_their_own_mint() {
        let mint = GateMint::new();
        let other = GateMint::default();
        let bound = Some(mint.id());
        assert!(mint.witness().admitted_by(bound.as_ref()).is_ok());
        assert!(matches!(
            other.witness().admitted_by(bound.as_ref()),
            Err(Error::AccessDenied(_))
        ));
        assert!(other.witness().admitted_by(None).is_ok(), "unbound");
        assert!(Authorized::internal().admitted_by(bound.as_ref()).is_ok());
        let mut binding = None;
        bind(&mut binding, &mint).expect("first binding");
        assert!(
            bind(&mut binding, &other).is_err(),
            "a binding never changes"
        );
    }
}
