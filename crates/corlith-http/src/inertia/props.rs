//! Page props: eager values and lazily evaluated closures, with the Inertia evaluation
//! model (regular, always, optional, deferred, once, scroll) and merge behaviour (append,
//! prepend, deep merge, match-on) applied per request.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::{SystemTime, UNIX_EPOCH};

use corlith_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

type LazyFuture = Pin<Box<dyn Future<Output = Result<Value>> + Send>>;
type LazyFn = Box<dyn FnOnce() -> LazyFuture + Send>;

enum Source {
    Value(Value),
    Lazy(LazyFn),
    /// A value that failed to serialize; reported when the page is rendered.
    Invalid(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    /// Included on full visits; on partial reloads only when selected.
    Regular,
    /// Included on every response, ignoring partial reload filters.
    Always,
    /// Never on full visits; on partial reloads only when selected.
    Optional,
    /// Announced in `deferredProps` (under the group) on full visits and loaded by the
    /// client in a follow-up partial reload.
    Deferred(String),
    /// Resolved once and then kept by the client: a non-partial visit whose
    /// `X-Inertia-Except-Once-Props` names it skips it (still announcing it).
    Once { expires_at: Option<u64> },
    /// A page of an infinitely scrolled list (`scrollProps`); its `data` is merged.
    Scroll(ScrollMeta),
}

/// How the client combines a prop from a partial reload with the value it already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// Arrays are appended, objects shallow-merged (`mergeProps`).
    Append,
    /// Arrays are prepended (`prependProps`).
    Prepend,
    /// Objects are merged recursively, arrays appended (`deepMergeProps`).
    Deep,
}

/// Pagination state of a scroll prop, as the client's infinite-scroll component reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrollMeta {
    /// Query parameter carrying the page (`page` by default).
    pub page_name: String,
    pub previous_page: Option<u64>,
    pub next_page: Option<u64>,
    pub current_page: u64,
    /// Set by the adapter when the client asked to reset the list.
    #[serde(default)]
    pub reset: bool,
}

impl ScrollMeta {
    pub fn new(current_page: u64, previous_page: Option<u64>, next_page: Option<u64>) -> Self {
        Self {
            page_name: "page".to_owned(),
            previous_page,
            next_page,
            current_page,
            reset: false,
        }
    }

    pub fn with_page_name(mut self, page_name: impl Into<String>) -> Self {
        self.page_name = page_name.into();
        self
    }
}

/// The key inside a scroll prop whose array is merged.
pub const SCROLL_DATA: &str = "data";

/// `onceProps` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnceProp {
    /// Path of the prop the entry stands for.
    pub prop: String,
    /// When the client must fetch it again (milliseconds since the epoch), if ever.
    pub expires_at: Option<u64>,
}

struct Prop {
    source: Source,
    kind: Kind,
    merge: Option<Merge>,
    match_on: Vec<String>,
}

/// The props of one page.
///
/// ```ignore
/// Props::new()
///     .value("title", "Articles")
///     .lazy("articles", move || async move { load_articles(&pool).await })
///     .deferred("stats", "sidebar", || async { compute_stats().await })
/// ```
#[derive(Default)]
pub struct Props {
    entries: BTreeMap<String, Prop>,
}

impl fmt::Debug for Props {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.entries.iter().map(|(key, prop)| (key, &prop.kind)))
            .finish()
    }
}

fn serialize(value: impl Serialize) -> Source {
    match serde_json::to_value(value) {
        Ok(value) => Source::Value(value),
        Err(error) => Source::Invalid(error.to_string()),
    }
}

fn lazy<F, Fut, T>(f: F) -> Source
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = Result<T>> + Send + 'static,
    T: Serialize,
{
    Source::Lazy(Box::new(move || {
        Box::pin(async move {
            let value = f().await?;
            serde_json::to_value(value).map_err(|error| Error::internal(format!("prop: {error}")))
        })
    }))
}

impl Props {
    pub fn new() -> Self {
        Self::default()
    }

    fn with(mut self, key: impl Into<String>, source: Source, kind: Kind) -> Self {
        self.entries.insert(
            key.into(),
            Prop {
                source,
                kind,
                merge: None,
                match_on: Vec::new(),
            },
        );
        self
    }

    /// An eager value.
    pub fn value(self, key: impl Into<String>, value: impl Serialize) -> Self {
        self.with(key, serialize(value), Kind::Regular)
    }

    /// An eager value included even in partial reloads that did not ask for it.
    pub fn always(self, key: impl Into<String>, value: impl Serialize) -> Self {
        self.with(key, serialize(value), Kind::Always)
    }

    /// Evaluated only when the response includes it (skipped by partial reloads that do
    /// not select it).
    pub fn lazy<F, Fut, T>(self, key: impl Into<String>, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        self.with(key, lazy(f), Kind::Regular)
    }

    /// Like [`Props::lazy`] but never part of a full visit: only a partial reload that
    /// selects it evaluates it.
    pub fn optional<F, Fut, T>(self, key: impl Into<String>, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        self.with(key, lazy(f), Kind::Optional)
    }

    /// Announced on full visits under `group` in `deferredProps`; the client fetches it
    /// right after the page renders with a partial reload.
    pub fn deferred<F, Fut, T>(self, key: impl Into<String>, group: impl Into<String>, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        self.with(key, lazy(f), Kind::Deferred(group.into()))
    }

    /// Evaluated once per client: later visits whose client still holds the value (it
    /// lists the key in `X-Inertia-Except-Once-Props`) skip the evaluation. A partial
    /// reload that selects it always evaluates it.
    pub fn once<F, Fut, T>(self, key: impl Into<String>, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        self.with(key, lazy(f), Kind::Once { expires_at: None })
    }

    /// [`Props::once`] whose client copy expires at `expires_at`.
    pub fn once_until<F, Fut, T>(self, key: impl Into<String>, expires_at: SystemTime, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        let millis = expires_at.duration_since(UNIX_EPOCH).map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
        self.with(
            key,
            lazy(f),
            Kind::Once {
                expires_at: Some(millis),
            },
        )
    }

    /// One page of an infinitely scrolled list. `f` returns an object whose `data` array
    /// holds the page's items; the client appends (or, when loading earlier pages,
    /// prepends) it to what it has, and reads the pagination state from `meta`.
    pub fn scroll<F, Fut, T>(self, key: impl Into<String>, meta: ScrollMeta, f: F) -> Self
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T>> + Send + 'static,
        T: Serialize,
    {
        self.with(key, lazy(f), Kind::Scroll(meta))
    }

    /// An eager value the client appends to (arrays) or merges into (objects) on partial
    /// reloads.
    pub fn merge(self, key: impl Into<String>, value: impl Serialize) -> Self {
        let key = key.into();
        self.value(key.clone(), value).merged(&key, Merge::Append)
    }

    /// An eager array the client prepends to its current value on partial reloads.
    pub fn prepend(self, key: impl Into<String>, value: impl Serialize) -> Self {
        let key = key.into();
        self.value(key.clone(), value).merged(&key, Merge::Prepend)
    }

    /// An eager value the client merges recursively on partial reloads.
    pub fn deep_merge(self, key: impl Into<String>, value: impl Serialize) -> Self {
        let key = key.into();
        self.value(key.clone(), value).merged(&key, Merge::Deep)
    }

    /// Set how the client merges the existing prop `key` (of any kind). No effect when
    /// `key` is not defined.
    pub fn merged(mut self, key: &str, merge: Merge) -> Self {
        if let Some(prop) = self.entries.get_mut(key) {
            prop.merge = Some(merge);
        }
        self
    }

    /// When merging prop `key`, replace existing items whose `field` equals an incoming
    /// item's instead of adding duplicates (`field` may be a dot path below the prop, e.g.
    /// `data.id`).
    pub fn match_on(mut self, key: &str, field: impl Into<String>) -> Self {
        if let Some(prop) = self.entries.get_mut(key) {
            prop.match_on.push(field.into());
        }
        self
    }

    /// The value of prop `key`, when it was given as one (not computed when asked for).
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.entries.get(key).map(|prop| &prop.source) {
            Some(Source::Value(value)) => Some(value),
            _ => None,
        }
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    /// Remove prop `key`; whether it was defined.
    pub(crate) fn remove(&mut self, key: &str) -> bool {
        self.entries.remove(key).is_some()
    }

    /// Add shared props as regular props; keys the page already defines win. Returns the
    /// keys taken from `shared` (announced in `sharedProps`).
    pub(crate) fn merge_shared(&mut self, shared: Map<String, Value>) -> Vec<String> {
        let mut taken = Vec::new();
        for (key, value) in shared {
            if let std::collections::btree_map::Entry::Vacant(entry) = self.entries.entry(key) {
                taken.push(entry.key().clone());
                entry.insert(Prop {
                    source: Source::Value(value),
                    kind: Kind::Regular,
                    merge: None,
                    match_on: Vec::new(),
                });
            }
        }
        taken
    }

    /// Evaluate the props the request needs, with the metadata the client uses to merge
    /// and track them.
    pub(crate) async fn resolve(self, selection: &Selection) -> Result<Resolved> {
        let mut resolved = Resolved::default();
        for (key, prop) in self.entries {
            let filter = match (&selection.partial, &prop.kind) {
                (_, Kind::Always) => Filter::default(),
                (None, Kind::Regular | Kind::Scroll(_)) => Filter::default(),
                (None, Kind::Optional) => continue,
                (None, Kind::Deferred(group)) => {
                    resolved
                        .deferred
                        .entry(group.clone())
                        .or_default()
                        .push(key);
                    continue;
                }
                (None, Kind::Once { expires_at }) => {
                    if selection.except_once.contains(&key) {
                        resolved.once.insert(
                            key.clone(),
                            OnceProp {
                                prop: key,
                                expires_at: *expires_at,
                            },
                        );
                        continue;
                    }
                    Filter::default()
                }
                (Some(partial), _) => match partial.select(&key) {
                    Some(filter) => filter,
                    None => continue,
                },
            };
            let value = match prop.source {
                Source::Value(value) => value,
                Source::Lazy(f) => f().await?,
                Source::Invalid(error) => {
                    return Err(Error::internal(format!("prop `{key}`: {error}")));
                }
            };
            let reset = selection.reset.contains(&key);
            match &prop.kind {
                Kind::Once { expires_at } => {
                    resolved.once.insert(
                        key.clone(),
                        OnceProp {
                            prop: key.clone(),
                            expires_at: *expires_at,
                        },
                    );
                }
                Kind::Scroll(meta) => {
                    let mut meta = meta.clone();
                    meta.reset = reset;
                    resolved.scroll.insert(key.clone(), meta);
                    if !reset {
                        let path = format!("{key}.{SCROLL_DATA}");
                        if selection.prepend_scroll {
                            resolved.prepend.push(path);
                        } else {
                            resolved.append.push(path);
                        }
                    }
                }
                _ => {}
            }
            if !reset {
                match prop.merge {
                    Some(Merge::Append) => resolved.append.push(key.clone()),
                    Some(Merge::Prepend) => resolved.prepend.push(key.clone()),
                    Some(Merge::Deep) => resolved.deep.push(key.clone()),
                    None => {}
                }
                if prop.merge.is_some() || matches!(prop.kind, Kind::Scroll(_)) {
                    resolved
                        .match_on
                        .extend(prop.match_on.iter().map(|field| format!("{key}.{field}")));
                }
            }
            resolved.props.insert(key, filter.apply(value));
        }
        Ok(resolved)
    }
}

/// Everything [`Props::resolve`] produced.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Resolved {
    pub props: Map<String, Value>,
    pub deferred: BTreeMap<String, Vec<String>>,
    pub append: Vec<String>,
    pub prepend: Vec<String>,
    pub deep: Vec<String>,
    pub match_on: Vec<String>,
    pub once: BTreeMap<String, OnceProp>,
    pub scroll: BTreeMap<String, ScrollMeta>,
}

impl From<Map<String, Value>> for Props {
    fn from(map: Map<String, Value>) -> Self {
        map.into_iter()
            .fold(Props::new(), |props, (key, value)| props.value(key, value))
    }
}

/// `json!({ ... })` as props. A non-object value is a programming error reported when
/// the page renders.
impl From<Value> for Props {
    fn from(value: Value) -> Self {
        match value {
            Value::Object(map) => map.into(),
            other => Props::new().with(
                "props",
                Source::Invalid(format!("page props must be a JSON object, got {other}")),
                Kind::Always,
            ),
        }
    }
}

/// Which props a request asks for, and how it wants them merged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Selection {
    /// `Some` for a partial reload of the rendered component.
    pub partial: Option<Partial>,
    /// `X-Inertia-Reset`: props to send without merge instructions.
    pub reset: HashSet<String>,
    /// `X-Inertia-Except-Once-Props`: once props the client already holds.
    pub except_once: HashSet<String>,
    /// `X-Inertia-Infinite-Scroll-Merge-Intent: prepend`.
    pub prepend_scroll: bool,
}

/// The `only` / `except` lists of a partial reload; entries are dot paths.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Partial {
    pub only: Option<Vec<String>>,
    pub except: Vec<String>,
}

/// Paths below one top-level prop to keep (`only`) and drop (`except`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    only: Option<Vec<String>>,
    except: Vec<String>,
}

/// The remainders of the entries in `paths` that lie below `key` (`key.rest` → `rest`).
fn below<'a>(paths: &'a [String], key: &'a str) -> impl Iterator<Item = String> + 'a {
    paths.iter().filter_map(move |path| {
        path.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix('.'))
            .filter(|rest| !rest.is_empty())
            .map(str::to_owned)
    })
}

impl Partial {
    /// Whether top-level prop `key` is part of the response and, if so, which of its
    /// nested paths. `only` narrows first, then `except` removes.
    pub(crate) fn select(&self, key: &str) -> Option<Filter> {
        if self.except.iter().any(|path| path == key) {
            return None;
        }
        let only = match &self.only {
            None => None,
            Some(only) if only.iter().any(|path| path == key) => None,
            Some(only) => {
                let nested: Vec<String> = below(only, key).collect();
                if nested.is_empty() {
                    return None;
                }
                Some(nested)
            }
        };
        Some(Filter {
            only,
            except: below(&self.except, key).collect(),
        })
    }
}

impl Filter {
    /// Keep only the `only` paths (when set), then remove the `except` paths. Values that
    /// are not objects cannot be narrowed and are kept whole.
    fn apply(&self, value: Value) -> Value {
        let mut value = match &self.only {
            Some(only) => keep(value, only),
            None => value,
        };
        for path in &self.except {
            remove(&mut value, path);
        }
        value
    }
}

fn keep(value: Value, paths: &[String]) -> Value {
    let Value::Object(mut object) = value else {
        return value;
    };
    let mut kept = Map::new();
    let mut heads: Vec<&str> = paths
        .iter()
        .map(|path| path.split('.').next().unwrap_or(path))
        .collect();
    heads.dedup();
    for head in heads {
        let Some(child) = object.remove(head) else {
            continue;
        };
        let whole = paths.iter().any(|path| path == head);
        let child = if whole {
            child
        } else {
            keep(child, &below(paths, head).collect::<Vec<_>>())
        };
        kept.insert(head.to_owned(), child);
    }
    Value::Object(kept)
}

fn remove(value: &mut Value, path: &str) {
    let Value::Object(object) = value else {
        return;
    };
    match path.split_once('.') {
        None => {
            object.remove(path);
        }
        Some((head, rest)) => {
            if let Some(child) = object.get_mut(head) {
                remove(child, rest);
            }
        }
    }
}

/// Parse a comma-separated header list.
pub(crate) fn list(value: Option<&str>) -> Option<Vec<String>> {
    value.map(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    fn counted(
        counter: &Arc<AtomicUsize>,
        value: &'static str,
    ) -> impl FnOnce() -> LazyFuture + Send + 'static {
        let counter = Arc::clone(counter);
        move || {
            Box::pin(async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(json!(value))
            })
        }
    }

    fn sample(counter: &Arc<AtomicUsize>) -> Props {
        Props::new()
            .value("a", 1)
            .always("b", 2)
            .lazy("c", counted(counter, "c"))
            .optional("d", counted(counter, "d"))
            .deferred("e", "side", counted(counter, "e"))
    }

    fn partial(only: Option<&str>, except: Option<&str>) -> Selection {
        Selection {
            partial: Some(Partial {
                only: list(only),
                except: list(except).unwrap_or_default(),
            }),
            ..Selection::default()
        }
    }

    fn full() -> Selection {
        Selection::default()
    }

    #[tokio::test]
    async fn full_visit_resolves_regular_and_announces_deferred() {
        let counter = Arc::new(AtomicUsize::new(0));
        let resolved = sample(&counter).resolve(&full()).await.expect("ok");
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "a": 1, "b": 2, "c": "c" })
        );
        assert_eq!(
            resolved.deferred,
            BTreeMap::from([("side".to_owned(), vec!["e".to_owned()])])
        );
        assert_eq!(counter.load(Ordering::SeqCst), 1, "only `c` was evaluated");
    }

    #[tokio::test]
    async fn partial_reload_filters_and_skips_evaluation() {
        let counter = Arc::new(AtomicUsize::new(0));
        let resolved = sample(&counter)
            .resolve(&partial(Some("d, e,a"), Some("a")))
            .await
            .expect("ok");
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "b": 2, "d": "d", "e": "e" })
        );
        assert!(resolved.deferred.is_empty());
        assert_eq!(counter.load(Ordering::SeqCst), 2);

        let counter = Arc::new(AtomicUsize::new(0));
        let resolved = sample(&counter)
            .resolve(&partial(None, Some("c,b")))
            .await
            .expect("ok");
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "a": 1, "b": 2, "d": "d", "e": "e" }),
            "except alone keeps everything else; always ignores except"
        );
    }

    #[tokio::test]
    async fn nested_paths_narrow_and_remove_inside_a_prop() {
        let user = json!({
            "name": "Ada",
            "permissions": { "edit": true, "delete": false },
            "teams": [1, 2],
            "profile": { "bio": "b", "links": { "web": "w", "mail": "m" } }
        });
        let props = || Props::new().value("user", user.clone()).value("other", 1);
        let resolve = |only: Option<&'static str>, except: Option<&'static str>| {
            let props = props();
            async move {
                Value::Object(
                    props
                        .resolve(&partial(only, except))
                        .await
                        .expect("ok")
                        .props,
                )
            }
        };
        assert_eq!(
            resolve(Some("user.permissions"), None).await,
            json!({ "user": { "permissions": { "edit": true, "delete": false } } })
        );
        assert_eq!(
            resolve(
                Some("user.permissions.edit,user.name,user.profile.links.web,user.missing"),
                None
            )
            .await,
            json!({ "user": {
                "name": "Ada",
                "permissions": { "edit": true },
                "profile": { "links": { "web": "w" } }
            } })
        );
        assert_eq!(
            resolve(
                Some("user"),
                Some("user.profile,user.permissions.delete,user.teams.x")
            )
            .await,
            json!({ "user": { "name": "Ada", "permissions": { "edit": true }, "teams": [1, 2] } })
        );
        assert_eq!(
            resolve(Some("user.teams.first"), None).await,
            json!({ "user": { "teams": [1, 2] } }),
            "arrays cannot be narrowed and are kept whole"
        );
        assert_eq!(
            resolve(Some("other.x"), None).await,
            json!({ "other": 1 }),
            "scalars cannot be narrowed"
        );
        assert_eq!(
            resolve(Some("user."), None).await,
            json!({}),
            "empty remainder"
        );
        assert_eq!(
            resolve(None, Some("user.name")).await["user"]["name"],
            Value::Null
        );
    }

    #[tokio::test]
    async fn merge_metadata_follows_selection_and_reset() {
        let props = || {
            Props::new()
                .merge("posts", json!([1]))
                .prepend("messages", json!([2]))
                .deep_merge("stats", json!({ "a": { "b": 1 } }))
                .match_on("posts", "id")
                .match_on("stats", "a.id")
                .lazy("comments", || async { Ok(json!([3])) })
                .merged("comments", Merge::Append)
                .merged("missing", Merge::Deep)
                .match_on("missing", "id")
                .value("plain", 1)
                .match_on("plain", "id")
        };
        let resolved = props().resolve(&full()).await.expect("ok");
        assert_eq!(resolved.append, ["comments", "posts"]);
        assert_eq!(resolved.prepend, ["messages"]);
        assert_eq!(resolved.deep, ["stats"]);
        assert_eq!(resolved.match_on, ["posts.id", "stats.a.id"]);

        let mut selection = partial(Some("posts,stats"), None);
        selection.reset.insert("posts".into());
        let resolved = props().resolve(&selection).await.expect("ok");
        assert!(
            resolved.append.is_empty(),
            "reset props carry no merge label"
        );
        assert_eq!(resolved.deep, ["stats"]);
        assert_eq!(resolved.match_on, ["stats.a.id"]);
        assert!(
            resolved.prepend.is_empty(),
            "unselected props carry no merge label"
        );
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "posts": [1], "stats": { "a": { "b": 1 } } })
        );
    }

    #[tokio::test]
    async fn once_props_are_skipped_when_the_client_has_them() {
        let counter = Arc::new(AtomicUsize::new(0));
        let expiry = UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);
        let props = |counter: &Arc<AtomicUsize>| {
            Props::new()
                .once("plans", counted(counter, "plans"))
                .once_until("rates", expiry, counted(counter, "rates"))
        };
        let resolved = props(&counter).resolve(&full()).await.expect("ok");
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "plans": "plans", "rates": "rates" })
        );
        assert_eq!(
            resolved.once["rates"],
            OnceProp {
                prop: "rates".into(),
                expires_at: Some(1_700_000_000_123)
            }
        );
        assert_eq!(resolved.once["plans"].expires_at, None);
        assert_eq!(counter.load(Ordering::SeqCst), 2);

        let mut selection = full();
        selection.except_once.insert("plans".into());
        let resolved = props(&counter).resolve(&selection).await.expect("ok");
        assert_eq!(Value::Object(resolved.props), json!({ "rates": "rates" }));
        assert!(resolved.once.contains_key("plans"), "still announced");
        assert_eq!(counter.load(Ordering::SeqCst), 3, "plans not evaluated");

        // A partial reload that asks for it ignores the header.
        let mut selection = partial(Some("plans"), None);
        selection.except_once.insert("plans".into());
        let resolved = props(&counter).resolve(&selection).await.expect("ok");
        assert_eq!(Value::Object(resolved.props), json!({ "plans": "plans" }));
        assert_eq!(resolved.once.len(), 1);

        let before = UNIX_EPOCH - Duration::from_secs(1);
        let early = Props::new()
            .once_until("x", before, || async { Ok(1) })
            .resolve(&full())
            .await
            .expect("ok");
        assert_eq!(early.once["x"].expires_at, Some(0));
    }

    #[tokio::test]
    async fn scroll_props_carry_pagination_and_merge_intent() {
        let props = || {
            Props::new()
                .scroll(
                    "posts",
                    ScrollMeta::new(2, Some(1), Some(3)).with_page_name("posts_page"),
                    || async { Ok(json!({ "data": [3, 4] })) },
                )
                .match_on("posts", "data.id")
        };
        let resolved = props().resolve(&full()).await.expect("ok");
        assert_eq!(resolved.append, ["posts.data"]);
        assert_eq!(resolved.match_on, ["posts.data.id"]);
        let meta = &resolved.scroll["posts"];
        assert_eq!(meta.page_name, "posts_page");
        assert_eq!(
            (meta.previous_page, meta.current_page, meta.next_page),
            (Some(1), 2, Some(3))
        );
        assert!(!meta.reset);
        assert_eq!(
            serde_json::to_value(meta).expect("json"),
            json!({ "pageName": "posts_page", "previousPage": 1, "nextPage": 3, "currentPage": 2, "reset": false })
        );

        let mut selection = partial(Some("posts"), None);
        selection.prepend_scroll = true;
        let resolved = props().resolve(&selection).await.expect("ok");
        assert_eq!(resolved.prepend, ["posts.data"]);
        assert!(resolved.append.is_empty());

        selection.reset.insert("posts".into());
        let resolved = props().resolve(&selection).await.expect("ok");
        assert!(resolved.prepend.is_empty() && resolved.match_on.is_empty());
        assert!(resolved.scroll["posts"].reset);
    }

    #[tokio::test]
    async fn shared_props_do_not_override_page_props() {
        let mut props = Props::new().value("title", "page");
        let Value::Object(shared) = json!({ "title": "shared", "site": "x" }) else {
            unreachable!()
        };
        assert_eq!(props.merge_shared(shared), ["site"]);
        assert!(props.contains("site"));
        let resolved = props.resolve(&full()).await.expect("ok");
        assert_eq!(
            Value::Object(resolved.props),
            json!({ "title": "page", "site": "x" })
        );
    }

    #[tokio::test]
    async fn failures_surface_at_render() {
        let failing = Props::new().lazy("x", || async { Err::<(), _>(Error::not_found("thing")) });
        assert!(matches!(
            failing.resolve(&full()).await,
            Err(Error::NotFound(_))
        ));

        let bad_shape = Props::from(json!([1, 2]));
        assert!(format!("{bad_shape:?}").contains("props"));
        assert!(matches!(
            bad_shape.resolve(&full()).await,
            Err(Error::Internal(_))
        ));

        let unserializable = Props::new().value("map", BTreeMap::from([((1, 2), 3)]));
        assert!(matches!(
            unserializable.resolve(&full()).await,
            Err(Error::Internal(_))
        ));

        let lazy_unserializable =
            Props::new().lazy("map", || async { Ok(BTreeMap::from([((1, 2), 3)])) });
        assert!(matches!(
            lazy_unserializable.resolve(&full()).await,
            Err(Error::Internal(_))
        ));
    }

    #[tokio::test]
    async fn from_json_object() {
        let props = Props::from(json!({ "a": 1 }));
        let resolved = props.resolve(&full()).await.expect("ok");
        assert_eq!(Value::Object(resolved.props), json!({ "a": 1 }));
        assert_eq!(list(None), None);
        assert_eq!(
            list(Some(" a, ,b ")),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
    }
}
