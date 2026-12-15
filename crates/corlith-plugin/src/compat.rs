//! The adapter between the previous interface version (`corlith:plugin@0.1.0`) and the
//! current one.
//!
//! Host imports of the previous version delegate to the current implementation in
//! [`crate::broker`] after converting their arguments, so the capability broker remains the
//! one gate in front of the host. Exports are called through [`crate::runtime`], which uses
//! the conversions here to present a current-version request to a 0.1 guest and to read
//! its answer back. When a version is dropped, its module here and its `bindgen!` world go
//! with it; nothing else changes.

use crate::bindings::current::corlith::plugin::{host as host_now, types as now};
use crate::bindings::v0_1::corlith::plugin::{host as host_v0_1, types as v0_1};
use crate::runtime::CallState;

type Trappable<T, E> = wasmtime::Result<Result<T, E>>;

/// A current-version request as a 0.1 guest sees it (0.1 has no `route`/`params`).
pub(crate) fn request_to_v0_1(request: now::Request) -> v0_1::Request {
    v0_1::Request {
        method: request.method,
        path: request.path,
        query: request.query,
        headers: request.headers,
        body: request.body,
        principal: request.principal,
    }
}

pub(crate) fn response_from_v0_1(response: v0_1::Response) -> now::Response {
    now::Response {
        status: response.status,
        headers: response.headers,
        body: response.body,
    }
}

pub(crate) fn error_from_v0_1(error: v0_1::PluginError) -> now::PluginError {
    now::PluginError {
        code: error.code,
        message: error.message,
    }
}

fn error_to_v0_1(error: now::PluginError) -> v0_1::PluginError {
    v0_1::PluginError {
        code: error.code,
        message: error.message,
    }
}

fn level_from_v0_1(level: v0_1::LogLevel) -> now::LogLevel {
    match level {
        v0_1::LogLevel::Trace => now::LogLevel::Trace,
        v0_1::LogLevel::Debug => now::LogLevel::Debug,
        v0_1::LogLevel::Info => now::LogLevel::Info,
        v0_1::LogLevel::Warn => now::LogLevel::Warn,
        v0_1::LogLevel::Error => now::LogLevel::Error,
    }
}

/// Map the result of a current-version import to the 0.1 types. Traps pass through.
fn back<T, U>(
    result: Trappable<T, now::PluginError>,
    value: impl FnOnce(T) -> U,
) -> Trappable<U, v0_1::PluginError> {
    result.map(|outcome| outcome.map(value).map_err(error_to_v0_1))
}

impl v0_1::Host for CallState {}

impl host_v0_1::Host for CallState {
    async fn log(
        &mut self,
        level: v0_1::LogLevel,
        message: String,
    ) -> Trappable<(), v0_1::PluginError> {
        back(
            host_now::Host::log(self, level_from_v0_1(level), message).await,
            |v| v,
        )
    }

    async fn kv_get(&mut self, key: String) -> Trappable<Option<String>, v0_1::PluginError> {
        back(host_now::Host::kv_get(self, key).await, |v| v)
    }

    async fn kv_set(&mut self, key: String, value: String) -> Trappable<(), v0_1::PluginError> {
        back(host_now::Host::kv_set(self, key, value).await, |v| v)
    }

    async fn kv_delete(&mut self, key: String) -> Trappable<(), v0_1::PluginError> {
        back(host_now::Host::kv_delete(self, key).await, |v| v)
    }

    async fn kv_list(&mut self, prefix: String) -> Trappable<Vec<String>, v0_1::PluginError> {
        back(host_now::Host::kv_list(self, prefix).await, |v| v)
    }

    async fn entity_get(
        &mut self,
        entity_type: String,
        id: String,
    ) -> Trappable<Option<String>, v0_1::PluginError> {
        back(
            host_now::Host::entity_get(self, entity_type, id).await,
            |v| v,
        )
    }

    async fn entity_query(
        &mut self,
        entity_type: String,
        query: String,
    ) -> Trappable<String, v0_1::PluginError> {
        back(
            host_now::Host::entity_query(self, entity_type, query).await,
            |v| v,
        )
    }

    async fn entity_save(
        &mut self,
        entity_type: String,
        entity: String,
    ) -> Trappable<String, v0_1::PluginError> {
        back(
            host_now::Host::entity_save(self, entity_type, entity).await,
            |v| v,
        )
    }

    async fn entity_delete(
        &mut self,
        entity_type: String,
        id: String,
    ) -> Trappable<(), v0_1::PluginError> {
        back(
            host_now::Host::entity_delete(self, entity_type, id).await,
            |v| v,
        )
    }

    async fn config_get(&mut self, key: String) -> Trappable<Option<String>, v0_1::PluginError> {
        back(host_now::Host::config_get(self, key).await, |v| v)
    }

    async fn http_fetch(
        &mut self,
        request: v0_1::HttpRequest,
    ) -> Trappable<v0_1::HttpResponse, v0_1::PluginError> {
        let request = now::HttpRequest {
            method: request.method,
            url: request.url,
            headers: request.headers,
            body: request.body,
        };
        back(
            host_now::Host::http_fetch(self, request).await,
            |response| v0_1::HttpResponse {
                status: response.status,
                headers: response.headers,
                body: response.body,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_keep_every_field() {
        let request = now::Request {
            method: "GET".into(),
            path: "items/7".into(),
            route: "items/{id}".into(),
            params: vec![("id".into(), "7".into())],
            query: "a=1".into(),
            headers: vec![("accept".into(), "text/plain".into())],
            body: b"x".to_vec(),
            principal: "{}".into(),
        };
        let old = request_to_v0_1(request);
        assert_eq!(
            (old.method.as_str(), old.path.as_str(), old.query.as_str()),
            ("GET", "items/7", "a=1")
        );
        assert_eq!(
            (old.body.as_slice(), old.principal.as_str()),
            (&b"x"[..], "{}")
        );
        assert_eq!(old.headers.len(), 1);
        let response = response_from_v0_1(v0_1::Response {
            status: 201,
            headers: vec![("etag".into(), "1".into())],
            body: b"y".to_vec(),
        });
        assert_eq!(
            (response.status, response.body.as_slice()),
            (201, &b"y"[..])
        );
        let error = error_from_v0_1(v0_1::PluginError {
            code: "invalid".into(),
            message: "m".into(),
        });
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("invalid", "m")
        );
        let back_again = error_to_v0_1(error);
        assert_eq!(back_again.code, "invalid");
        for (old, new) in [
            (v0_1::LogLevel::Trace, now::LogLevel::Trace),
            (v0_1::LogLevel::Debug, now::LogLevel::Debug),
            (v0_1::LogLevel::Info, now::LogLevel::Info),
            (v0_1::LogLevel::Warn, now::LogLevel::Warn),
            (v0_1::LogLevel::Error, now::LogLevel::Error),
        ] {
            assert_eq!(level_from_v0_1(old), new);
        }
    }
}
