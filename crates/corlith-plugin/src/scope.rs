//! Whose request a call into a plugin answers, and through which packages it came.
//!
//! The host writes both; a guest neither sees nor names them. A hook, job or schedule answers
//! nobody and has no [`RequestScope`]: what a visitor's own request allows (acting as them,
//! their guest id, what they may view) is refused there.

use std::sync::Arc;
use std::time::Instant;

use corlith_core::Identifier;
use serde_json::Value;

use crate::admission::PrincipalClass;
use crate::packages::ActionCall;

/// The visitor's request a call answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestScope {
    /// The account signed in; `None` for an anonymous visitor.
    pub account: Option<String>,
    /// Whether it is an administration route, whose permission the visitor holds.
    pub admin: bool,
    /// Whether the request may change something: not a `GET`, so its CSRF token was checked.
    /// Without it nothing is written in the visitor's name and no cookie is set.
    pub changes: bool,
    /// The host's own handle on the request (its cookies, its address, the answer's cookies),
    /// for the services that need them. Never shown to a guest.
    pub handle: Option<String>,
}

/// One package asking another for something, everything the broker can check checked.
#[derive(Debug, Clone)]
pub struct NestedCall {
    pub callee: Identifier,
    /// The action, or the filter.
    pub name: String,
    pub call: ActionCall,
    /// The packages the call came through, the first caller first.
    pub chain: Vec<Identifier>,
    /// The visitor of the outermost call. An administration route's authority is not passed
    /// on: `admin` is always `false` here.
    pub scope: Option<Arc<RequestScope>>,
    /// Whether the outermost caller is a hook on entities ([`Origin::entity_hook`]).
    pub entity_hook: bool,
    /// Whose share the outermost call is charged to ([`Origin::class`]). `None`: the host's own.
    pub class: Option<PrincipalClass>,
    /// When the caller itself runs out of time.
    pub deadline: Instant,
}

impl NestedCall {
    /// Whose share it is charged to: the visitor's it answers, else that of the outermost call.
    pub fn charged_to(&self) -> PrincipalClass {
        match &self.scope {
            Some(scope) if scope.account.is_some() => PrincipalClass::Authenticated,
            Some(_) => PrincipalClass::Anonymous,
            None => self.class.unwrap_or(PrincipalClass::System),
        }
    }

    pub fn payload(&self) -> &Value {
        &self.call.payload
    }
}

/// Where a call into a plugin comes from.
#[derive(Debug, Clone, Default)]
pub struct Origin {
    /// `None`: a hook, job or schedule, which answers nobody.
    pub scope: Option<Arc<RequestScope>>,
    /// The packages the call came through, the first caller first (without this one).
    pub chain: Vec<Identifier>,
    /// Whether the call makes a restriction decision that is cached. It may then ask no other
    /// package: nothing would forget the decision when that package's data change.
    pub deciding: bool,
    /// Whether it is a job or a schedule.
    pub job: bool,
    /// Whether it is a hook on entities, or was called by one through other packages. What a visitor may see is decided and prepared by
    /// those hooks, so one of them that asked for it would wait for itself.
    pub entity_hook: bool,
    /// Whose share it is charged to: also what it asks of other packages when it answers nobody,
    /// as a piece that is drawn to be kept (review 51, BB15).
    pub class: Option<PrincipalClass>,
}

/// In whose name a service works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acting {
    /// The package's own: its grant decides.
    Package,
    /// The signed-in person whose request this is: their rights decide, within the package's
    /// grant. For this call only.
    Person {
        account: String,
        scope: Arc<RequestScope>,
    },
    /// Whoever asks, for `content:visible`: only what is published, and of that what this
    /// person, or an anonymous visitor, may see. Never for a change.
    Visitor {
        /// `None`, an account that is blocked or gone, and nobody signed in are one: anonymous.
        account: Option<String>,
    },
}
