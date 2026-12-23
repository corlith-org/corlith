//! The imports of `corlith:plugin/packages`: one package asking another. What the callee
//! declares decides who may ask and what goes over in either direction; both sides are checked
//! here, so neither has to trust the other.

use std::sync::Arc;

use super::{GuestResult, Service, ServiceCheck, codes};
use crate::bindings::corlith::plugin::packages;
use crate::packages::{ActionCall, CallFrom, FilterSpec, MAX_CALL_DEPTH};
use crate::runtime::CallState;
use crate::scope::{NestedCall, RequestScope};
use crate::services::ServiceError;
use corlith_core::Identifier;
use serde_json::Value;

fn package_id(id: &str) -> ServiceCheck<Identifier> {
    Identifier::new(id).map_err(|_| ServiceError::invalid("not a package id"))
}

/// What a callee did wrong is its own fault, not the caller's: nothing of it is passed on but
/// that there is no answer.
fn unusable(callee: &Identifier, error: &ServiceError) -> ServiceError {
    ServiceError::unavailable(format!(
        "`{callee}` answered against its own rules: {error}"
    ))
}

impl Service {
    /// The call as the callee gets it, unless it goes too deep or in a circle.
    fn nested(
        &self,
        callee: Identifier,
        name: String,
        from: CallFrom,
        payload: Value,
    ) -> ServiceCheck<NestedCall> {
        if self.origin.deciding {
            return Err(ServiceError::denied(
                "a restriction decision may not depend on another package",
            ));
        }
        let mut chain = self.origin.chain.clone();
        chain.push(self.plugin.clone());
        if chain.contains(&callee) {
            return Err(ServiceError::denied(
                "a package may not be called in a circle",
            ));
        }
        if chain.len() >= MAX_CALL_DEPTH {
            return Err(ServiceError::denied(format!(
                "calls go at most {MAX_CALL_DEPTH} packages deep"
            )));
        }
        // The visitor stays who they are; that they may use this package's administration
        // says nothing about the other's.
        let scope = self.origin.scope.as_ref().map(|scope| {
            Arc::new(RequestScope {
                admin: false,
                ..RequestScope::clone(scope)
            })
        });
        Ok(NestedCall {
            callee,
            name,
            call: ActionCall { from, payload },
            chain,
            scope,
            entity_hook: self.origin.entity_hook,
            class: self.origin.class,
            deadline: self.deadline,
        })
    }

    async fn package_call(&self, id: &str, action: &str, payload: &str) -> ServiceCheck<String> {
        let callee = package_id(id)?;
        let payload: Value = self.read("the payload", payload)?;
        let Some(range) = self.declared.packages.get(&callee) else {
            return Err(ServiceError::denied(
                "the manifest names no such dependency",
            ));
        };
        let from = CallFrom::Package {
            id: self.plugin.to_string(),
        };
        let call = self.nested(callee.clone(), action.to_owned(), from, payload)?;
        let offered = self.services.packages.callee(&callee).await?;
        let Some(offered) = offered.filter(|offered| range.matches(&offered.version)) else {
            return Err(ServiceError::unavailable(format!(
                "`{callee}` does not run in a version the caller works with"
            )));
        };
        // One answer for an action that is not there and one that is not for this caller.
        let spec = offered
            .actions
            .into_iter()
            .find(|spec| spec.name == action && spec.callers.include(self.plugin.as_str()))
            .ok_or_else(|| ServiceError::denied("the package offers no such action to this one"))?;
        spec.input.check("the payload", call.payload())?;
        let answer = self.services.packages.call(call).await?;
        spec.output
            .check("the answer", &answer)
            .map_err(|error| unusable(&callee, &error))?;
        self.write(&answer)
    }

    fn filter(&self, name: &str) -> ServiceCheck<&FilterSpec> {
        let mut filters = self.declared.filters.iter();
        filters
            .find(|filter| filter.name == name)
            .ok_or_else(|| ServiceError::invalid("the manifest declares no such `[[filters]]`"))
    }

    async fn filter_call(&self, name: &str, id: &str, payload: &str) -> ServiceCheck<String> {
        let spec = self.filter(name)?;
        let callee = package_id(id)?;
        let payload: Value = self.read("the payload", payload)?;
        spec.input.check("the payload", &payload)?;
        let from = CallFrom::Filter {
            id: self.plugin.to_string(),
        };
        let call = self.nested(callee.clone(), name.to_owned(), from, payload)?;
        let packages = &self.services.packages;
        let handlers = packages.filter_handlers(&self.plugin, name).await?;
        if !handlers.iter().any(|handler| handler.package == id) {
            return Err(ServiceError::not_found(
                "the package does not answer this filter",
            ));
        }
        let answer = packages.call(call).await?;
        spec.output
            .check("the answer", &answer)
            .map_err(|error| unusable(&callee, &error))?;
        self.write(&answer)
    }
}

impl packages::Host for CallState {
    async fn package_call(
        &mut self,
        id: String,
        action: String,
        payload: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        let required = match Identifier::new(id.as_str()) {
            Ok(id) => crate::Capability::PackageCall(id),
            Err(_) => return Ok(Err(super::guest_error(codes::INVALID, "not a package id"))),
        };
        self.broker
            .service("package-call", required, move |service| async move {
                service.package_call(&id, &action, &payload).await
            })
            .await
    }

    async fn filter_handlers(&mut self, filter: String) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("filter-handlers", None, move |service| async move {
                service.filter(&filter)?;
                let packages = &service.services.packages;
                let handlers = packages.filter_handlers(&service.plugin, &filter).await?;
                service.write(&handlers)
            })
            .await
    }

    async fn filter_call(
        &mut self,
        filter: String,
        id: String,
        payload: String,
    ) -> wasmtime::Result<GuestResult<String>> {
        self.broker
            .service("filter-call", None, move |service| async move {
                service.filter_call(&filter, &id, &payload).await
            })
            .await
    }
}
