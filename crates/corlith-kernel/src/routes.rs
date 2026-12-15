//! [`Routes`]: the routes a module declares, and their assembly into one router.
//!
//! Modules declare each route with its method instead of handing over a finished axum
//! router, so the kernel can check every module's routes against every other's before
//! anything is built: two modules claiming the same method and path, or paths the router
//! cannot hold side by side (`/a/{id}` next to `/a/{name}`), are a startup [`Error`]
//! naming both modules and the route, never a panic inside the router.

use std::collections::BTreeMap;
use std::fmt;

use axum::Router;
use axum::handler::Handler;
use axum::routing::{self, MethodRouter};
use corlith_core::{Error, Result};

use crate::context::AppContext;

/// The HTTP method a route answers; [`RouteMethod::Any`] answers every method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RouteMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
    Any,
}

impl RouteMethod {
    fn overlaps(self, other: Self) -> bool {
        self == other || self == Self::Any || other == Self::Any
    }
}

impl fmt::Display for RouteMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
            Self::Any => "ANY",
        })
    }
}

struct Entry {
    method: RouteMethod,
    path: String,
    handler: MethodRouter<AppContext>,
    /// Declared with [`Routes::page`]: rendered on the server when SSR is enabled.
    server_rendered: bool,
}

/// Path prefix of the administration interface; never rendered on the server.
pub const ADMIN_PREFIX: &str = "/admin";

/// Whether `path` is, or could match, the administration interface or a path below it (a
/// capture in the first segment matches `/admin` too).
fn may_match_admin(path: &str) -> bool {
    path.strip_prefix(ADMIN_PREFIX)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        || path.trim_start_matches('/').starts_with('{')
}

/// The routes of one module, built with [`get`](Self::get), [`post`](Self::post) and
/// friends.
#[derive(Default)]
pub struct Routes {
    entries: Vec<Entry>,
}

impl fmt::Debug for Routes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(
                self.entries
                    .iter()
                    .map(|entry| format!("{} {}", entry.method, entry.path)),
            )
            .finish()
    }
}

macro_rules! method {
    ($(#[$doc:meta])* $name:ident, $method:ident) => {
        $(#[$doc])*
        #[must_use]
        pub fn $name<H, T>(self, path: &str, handler: H) -> Self
        where
            H: Handler<T, AppContext>,
            T: 'static,
        {
            self.add(RouteMethod::$method, path, routing::$name(handler))
        }
    };
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    method!(get, Get);
    method!(post, Post);
    method!(put, Put);
    method!(patch, Patch);
    method!(delete, Delete);
    method!(
        /// Every method (the handler dispatches itself).
        any,
        Any
    );

    /// A public page (`GET`) that is rendered on the server on full visits when server-side
    /// rendering is enabled (`ssr` settings), so visitors without JavaScript and search
    /// engines get its content; the browser hydrates it. Any rendering failure falls back to
    /// rendering in the browser. Administration paths (`/admin…`) are refused at startup:
    /// the admin is never rendered on the server.
    #[must_use]
    pub fn page<H, T>(mut self, path: &str, handler: H) -> Self
    where
        H: Handler<T, AppContext>,
        T: 'static,
    {
        self.entries.push(Entry {
            method: RouteMethod::Get,
            path: path.to_owned(),
            handler: routing::get(handler)
                .layer(axum::middleware::from_fn(corlith_http::inertia::enable_ssr)),
            server_rendered: true,
        });
        self
    }

    /// Every response of the routes declared so far for `path` (pages, redirects and errors
    /// alike) is sent with `Cache-Control: no-store` ([`corlith_http::security::no_store`]):
    /// for pages that carry a session's sign-in, sign-up or reset forms.
    #[must_use]
    pub fn no_store(mut self, path: &str) -> Self {
        for entry in self.entries.iter_mut().filter(|entry| entry.path == path) {
            let handler = std::mem::take(&mut entry.handler);
            entry.handler =
                handler.layer(axum::middleware::from_fn(corlith_http::security::no_store));
        }
        self
    }

    fn add(mut self, method: RouteMethod, path: &str, handler: MethodRouter<AppContext>) -> Self {
        self.entries.push(Entry {
            method,
            path: path.to_owned(),
            handler,
            server_rendered: false,
        });
        self
    }

    /// Paths declared with [`page`](Self::page), in declaration order.
    pub fn server_rendered(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.server_rendered)
            .map(|entry| entry.path.clone())
            .collect()
    }

    /// `METHOD path` of every declared route, in declaration order.
    pub fn declared(&self) -> Vec<(RouteMethod, String)> {
        self.entries
            .iter()
            .map(|entry| (entry.method, entry.path.clone()))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Why a path cannot be routed at all, the way the router itself would refuse it.
fn path_problem(path: &str) -> Option<&'static str> {
    if !path.starts_with('/') {
        return Some("must start with `/`");
    }
    if path
        .split('/')
        .any(|segment| segment.starts_with(':') || segment.starts_with('*'))
    {
        return Some("captures are written `{name}` or `{*name}`");
    }
    None
}

/// Check the routes of every module against each other and build one router from them.
/// `modules` pairs each module's name with its routes, in module order.
pub fn assemble(modules: Vec<(&'static str, Routes)>) -> Result<Router<AppContext>> {
    // path → (owner of the first declaration, methods with their owners)
    let mut paths: BTreeMap<String, Vec<(RouteMethod, &'static str)>> = BTreeMap::new();
    // The matcher the router uses, holding each distinct path once.
    let mut matcher: matchit::Router<&'static str> = matchit::Router::new();
    let mut owners: BTreeMap<String, &'static str> = BTreeMap::new();
    for (module, routes) in &modules {
        for entry in &routes.entries {
            if let Some(problem) = path_problem(&entry.path) {
                return Err(Error::config(format!(
                    "module `{module}` declares route `{} {}`, which is invalid: the path {problem}",
                    entry.method, entry.path
                )));
            }
            if entry.server_rendered && may_match_admin(&entry.path) {
                return Err(Error::config(format!(
                    "module `{module}` declares `{}` as a server-rendered page, but \
                     administration pages are never rendered on the server",
                    entry.path
                )));
            }
            match paths.get_mut(&entry.path) {
                Some(methods) => {
                    if let Some((method, owner)) = methods
                        .iter()
                        .find(|(method, _)| method.overlaps(entry.method))
                    {
                        return Err(conflict(
                            owner,
                            &format!("{method} {}", entry.path),
                            module,
                            &format!("{} {}", entry.method, entry.path),
                        ));
                    }
                    methods.push((entry.method, module));
                }
                None => {
                    if let Err(error) = matcher.insert(entry.path.as_str(), *module) {
                        let other = match &error {
                            matchit::InsertError::Conflict { with } => with.clone(),
                            _ => String::new(),
                        };
                        return Err(match owners.get(&other) {
                            Some(owner) => conflict(
                                owner,
                                &other,
                                module,
                                &format!("{} {}", entry.method, entry.path),
                            ),
                            None => Error::config(format!(
                                "module `{module}` declares route `{} {}`, which cannot be routed: {error}",
                                entry.method, entry.path
                            )),
                        });
                    }
                    owners.insert(entry.path.clone(), module);
                    paths.insert(entry.path.clone(), vec![(entry.method, module)]);
                }
            }
        }
    }
    // Every conflict the router could panic on has been refused above.
    let mut router = Router::new();
    for (_, routes) in modules {
        for entry in routes.entries {
            router = router.route(&entry.path, entry.handler);
        }
    }
    Ok(router)
}

fn conflict(first: &str, first_route: &str, second: &str, second_route: &str) -> Error {
    if first == second {
        Error::config(format!(
            "module `{first}` declares conflicting routes `{first_route}` and `{second_route}`"
        ))
    } else {
        Error::config(format!(
            "route conflict: module `{second}` declares `{second_route}`, which conflicts with \
             `{first_route}` declared by module `{first}`"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ok() -> &'static str {
        "ok"
    }

    fn message(modules: Vec<(&'static str, Routes)>) -> String {
        assemble(modules).expect_err("conflict").to_string()
    }

    #[test]
    fn same_method_and_path_in_two_modules_names_both() {
        let error = message(vec![
            ("blog", Routes::new().get("/news", ok)),
            ("shop", Routes::new().post("/news", ok).get("/news", ok)),
        ]);
        assert!(error.contains("module `shop`"), "{error}");
        assert!(error.contains("module `blog`"), "{error}");
        assert!(error.contains("`GET /news`"), "{error}");
    }

    #[test]
    fn any_overlaps_every_method() {
        let error = message(vec![
            ("a", Routes::new().delete("/x/{id}", ok)),
            ("b", Routes::new().any("/x/{id}", ok)),
        ]);
        assert!(
            error.contains("`ANY /x/{id}`") && error.contains("`DELETE /x/{id}`"),
            "{error}"
        );
    }

    #[test]
    fn differently_named_captures_conflict() {
        let error = message(vec![
            ("a", Routes::new().get("/item/{id}", ok)),
            ("b", Routes::new().put("/item/{name}", ok)),
        ]);
        assert!(error.contains("/item/{name}") && error.contains("/item/{id}"));
        assert!(error.contains("module `a`") && error.contains("module `b`"));
    }

    #[test]
    fn conflicts_inside_one_module_and_invalid_paths() {
        let error = message(vec![("a", Routes::new().get("/x", ok).get("/x", ok))]);
        assert!(
            error.contains("module `a` declares conflicting routes"),
            "{error}"
        );
        for path in ["x", "/old/:style", "/old/*style"] {
            let error = message(vec![("a", Routes::new().get(path, ok))]);
            assert!(error.contains("is invalid"), "{path}: {error}");
        }
        let error = message(vec![("a", Routes::new().get("/{*a}/b", ok))]);
        assert!(error.contains("cannot be routed"), "{error}");
    }

    #[test]
    fn server_rendered_pages_never_cover_the_admin() {
        let routes = Routes::new()
            .page("/", ok)
            .page("/content/{id}", ok)
            .get("/x", ok);
        assert_eq!(routes.server_rendered(), ["/", "/content/{id}"]);
        assert!(assemble(vec![("site", routes)]).is_ok());
        for path in ["/admin", "/admin/", "/admin/content", "/{slug}", "/{*rest}"] {
            let error = message(vec![("site", Routes::new().page(path, ok))]);
            assert!(
                error.contains("never rendered on the server") && error.contains(path),
                "{path}: {error}"
            );
        }
        // Only the `/admin` segment is reserved, not every path starting with those letters.
        assert!(assemble(vec![("site", Routes::new().page("/administrivia", ok))]).is_ok());
    }

    #[test]
    fn distinct_routes_assemble() {
        let routes = Routes::new()
            .get("/a", ok)
            .post("/a", ok)
            .put("/a/{id}", ok)
            .patch("/a/{id}", ok)
            .delete("/a/{id}", ok)
            .get("/a/static", ok);
        assert_eq!(routes.declared().len(), 6);
        assert!(!routes.is_empty() && Routes::new().is_empty());
        assert!(format!("{routes:?}").contains("PATCH /a/{id}"));
        let _router = assemble(vec![("a", routes), ("b", Routes::new().any("/b", ok))])
            .expect("no conflicts");
    }
}
