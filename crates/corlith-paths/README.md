# corlith-paths

Human-friendly URLs and navigation for Corlith: path aliases, redirects, menus, page
metadata, `sitemap.xml` and `robots.txt`. The pieces are small and checked on their own; the
kernel (`corlith_kernel::paths`) wires them into requests, the cache, the authority gate and
the admin. *Written, awaiting independent verification.*

| Module | What it does |
|---|---|
| `slug` | Unicode-aware slug cleaning (letters and digits of any script, NFC, lower case, `-` between words), optional transliteration (Latin diacritics, Greek, Cyrillic), bounded alias paths (`MAX_SEGMENTS`, `MAX_PATH_CHARS`), `-2`/`-3` suffixes |
| `canonical` | the one canonical form of a request path: percent-decoded once, NFC, lower case, no `.`/`..`/empty segments, no encoded `/` or `\`, no control, whitespace or invisible characters; and its one encoded spelling |
| `pattern` | `{token}` patterns (`{title}`, `{type}`, `{type_label}`, `{id}`, `{created}`, `{created_year}`, `{created_month}`, `{created_day}`, `{site}`); unknown tokens refused when parsed; values are copied, never parsed again |
| `reserved` | the first path segments the site's routes own, derived from the routes themselves |
| `target` | redirect and menu targets: one-slash local paths or `http(s)` URLs without user information (menus also `mailto:`/`tel:`); every open-redirect and header-injection shape refused |
| `redirect` | statuses (301, 302, 307, 308) and the loop and chain walk (`MAX_HOPS`) |
| `menu` | menu documents (bounded depth and size, checked targets, cleaned titles) and the active trail |
| `sitemap`, `robots` | the sitemaps protocol with escaping (50 000 URLs a page); `robots.txt` checks and a safe default |
| `config` | what is configuration (`paths.settings`, `paths.pattern.<type>.<subtype>`, `menu.<name>`: exported and imported) and what is content (aliases, redirects, per-item metadata: never exported) |
| `schema`, `store` | the `path_aliases`, `path_redirects` and `page_metadata` tables (schema DSL, all four databases) and the rules every write keeps: one alias per item and language slot (`und` until translations exist), suffixes on collision, a redirect left behind when an alias changes (to the item, so no chains), no redirect on an alias's path, loops and long chains refused |

Writes take the caller's transaction, so the kernel records the cache invalidation (and,
for admin changes, the audit record) in the same transaction.

Tests: unit tests beside the code; `tests/properties.rs` (proptest: the slug cleaner, the
canonicaliser, the token replacer, targets, reserved prefixes); `tests/store.rs` (every
storage rule, on the backend `TEST_DATABASE_URL` selects). End-to-end behaviour is tested in
`crates/corlith-admin/tests/paths.rs`.
