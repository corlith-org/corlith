//! The adapters between the previous interface versions (`corlith:plugin@0.2.0`, `@0.1.0`)
//! and the current one.
//!
//! Host imports of a previous version delegate to the current implementation in
//! [`crate::broker`] after converting their arguments, so the capability broker remains the
//! one gate in front of the host. Exports are called through [`crate::runtime`], which uses
//! the conversions here to present a current-version request to an older guest and to read
//! its answer back. When a version is dropped, its `adapter!` here and its `bindgen!` world
//! go with it; nothing else changes.

use crate::bindings::current::corlith::plugin::{host as host_now, types as now};
use crate::runtime::CallState;

type Trappable<T, E> = wasmtime::Result<Result<T, E>>;

/// Defines `$module`: the conversions of one previous version (`$request` maps a
/// current-version request to its own) and its host imports, which are the same functions
/// in 0.1 and 0.2.
macro_rules! adapter {
    ($module:ident, $request:item) => {
        pub(crate) mod $module {
            use super::{CallState, Trappable, host_now, now};
            use crate::bindings::$module::corlith::plugin::{host, types};

            $request

            pub(crate) fn response_from(response: types::Response) -> now::Response {
                now::Response {
                    status: response.status,
                    headers: response.headers,
                    body: response.body,
                }
            }

            pub(crate) fn error_from(error: types::PluginError) -> now::PluginError {
                now::PluginError {
                    code: error.code,
                    message: error.message,
                }
            }

            pub(super) fn error_to(error: now::PluginError) -> types::PluginError {
                types::PluginError {
                    code: error.code,
                    message: error.message,
                }
            }

            pub(super) fn level_from(level: types::LogLevel) -> now::LogLevel {
                match level {
                    types::LogLevel::Trace => now::LogLevel::Trace,
                    types::LogLevel::Debug => now::LogLevel::Debug,
                    types::LogLevel::Info => now::LogLevel::Info,
                    types::LogLevel::Warn => now::LogLevel::Warn,
                    types::LogLevel::Error => now::LogLevel::Error,
                }
            }

            /// Map a current-version import's result to this version's types. Traps pass
            /// through.
            fn back<T>(result: Trappable<T, now::PluginError>) -> Trappable<T, types::PluginError> {
                result.map(|outcome| outcome.map_err(error_to))
            }

            impl types::Host for CallState {}

            impl host::Host for CallState {
                async fn log(
                    &mut self,
                    level: types::LogLevel,
                    message: String,
                ) -> Trappable<(), types::PluginError> {
                    back(host_now::Host::log(self, level_from(level), message).await)
                }

                async fn kv_get(&mut self, key: String) -> Trappable<Option<String>, types::PluginError> {
                    back(host_now::Host::kv_get(self, key).await)
                }

                async fn kv_set(&mut self, key: String, value: String) -> Trappable<(), types::PluginError> {
                    back(host_now::Host::kv_set(self, key, value).await)
                }

                async fn kv_delete(&mut self, key: String) -> Trappable<(), types::PluginError> {
                    back(host_now::Host::kv_delete(self, key).await)
                }

                async fn kv_list(&mut self, prefix: String) -> Trappable<Vec<String>, types::PluginError> {
                    back(host_now::Host::kv_list(self, prefix).await)
                }

                async fn entity_get(&mut self, entity_type: String, id: String) -> Trappable<Option<String>, types::PluginError> {
                    back(host_now::Host::entity_get(self, entity_type, id).await)
                }

                async fn entity_query(&mut self, entity_type: String, query: String) -> Trappable<String, types::PluginError> {
                    back(host_now::Host::entity_query(self, entity_type, query).await)
                }

                async fn entity_save(&mut self, entity_type: String, entity: String) -> Trappable<String, types::PluginError> {
                    back(host_now::Host::entity_save(self, entity_type, entity).await)
                }

                async fn entity_delete(&mut self, entity_type: String, id: String) -> Trappable<(), types::PluginError> {
                    back(host_now::Host::entity_delete(self, entity_type, id).await)
                }

                async fn config_get(&mut self, key: String) -> Trappable<Option<String>, types::PluginError> {
                    back(host_now::Host::config_get(self, key).await)
                }

                async fn http_fetch(
                    &mut self,
                    request: types::HttpRequest,
                ) -> Trappable<types::HttpResponse, types::PluginError> {
                    let request = now::HttpRequest {
                        method: request.method,
                        url: request.url,
                        headers: request.headers,
                        body: request.body,
                    };
                    let response = back(host_now::Host::http_fetch(self, request).await)?;
                    Ok(response.map(|response| types::HttpResponse {
                        status: response.status,
                        headers: response.headers,
                        body: response.body,
                    }))
                }
            }
        }
    };
}

adapter!(
    v0_1,
    /// A current-version request as a 0.1 guest sees it.
    pub(crate) fn request_to(request: now::Request) -> types::Request {
        types::Request {
            method: request.method,
            path: request.path,
            query: request.query,
            headers: request.headers,
            body: request.body,
            principal: request.principal,
        }
    }
);

adapter!(
    v0_2,
    /// A current-version request as a 0.2 guest sees it.
    pub(crate) fn request_to(request: now::Request) -> types::Request {
        types::Request {
            method: request.method,
            path: request.path,
            route: request.route,
            params: request.params,
            query: request.query,
            headers: request.headers,
            body: request.body,
            principal: request.principal,
        }
    }
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{v0_1 as old_1, v0_2 as old_2};

    fn request() -> now::Request {
        now::Request {
            method: "GET".into(),
            path: "items/7".into(),
            route: "items/{id}".into(),
            params: vec![("id".into(), "7".into())],
            query: "a=1".into(),
            headers: vec![("accept".into(), "text/plain".into())],
            body: b"x".to_vec(),
            principal: "{}".into(),
            mount: "/plugins/p/".into(),
            language: "en".into(),
        }
    }

    #[test]
    fn requests_keep_every_field_the_version_has() {
        let new = request();
        let old = v0_1::request_to(request());
        assert_eq!(
            (&old.method, &old.path, &old.query, &old.headers),
            (&new.method, &new.path, &new.query, &new.headers)
        );
        assert_eq!((&old.body, &old.principal), (&new.body, &new.principal));
        let old = v0_2::request_to(request());
        assert_eq!(
            (&old.method, &old.path, &old.query, &old.headers),
            (&new.method, &new.path, &new.query, &new.headers)
        );
        assert_eq!((&old.body, &old.principal), (&new.body, &new.principal));
        assert_eq!((&old.route, &old.params), (&new.route, &new.params));
    }

    /// The conversions that are the same for every version.
    macro_rules! conversions_keep_every_field {
        ($test:ident, $module:ident, $old:ident) => {
            #[test]
            fn $test() {
                use $old::corlith::plugin::types;
                let response = $module::response_from(types::Response {
                    status: 201,
                    headers: vec![("etag".into(), "1".into())],
                    body: b"y".to_vec(),
                });
                assert_eq!(
                    (response.status, response.body.as_slice()),
                    (201, &b"y"[..])
                );
                assert_eq!(response.headers.len(), 1);
                let error = $module::error_from(types::PluginError {
                    code: "invalid".into(),
                    message: "m".into(),
                });
                assert_eq!(
                    (error.code.as_str(), error.message.as_str()),
                    ("invalid", "m")
                );
                let again = $module::error_to(error);
                assert_eq!(
                    (again.code.as_str(), again.message.as_str()),
                    ("invalid", "m")
                );
                for (old, new) in [
                    (types::LogLevel::Trace, now::LogLevel::Trace),
                    (types::LogLevel::Debug, now::LogLevel::Debug),
                    (types::LogLevel::Info, now::LogLevel::Info),
                    (types::LogLevel::Warn, now::LogLevel::Warn),
                    (types::LogLevel::Error, now::LogLevel::Error),
                ] {
                    assert_eq!($module::level_from(old), new);
                }
            }
        };
    }

    conversions_keep_every_field!(conversions_of_0_1, v0_1, old_1);
    conversions_keep_every_field!(conversions_of_0_2, v0_2, old_2);
}
