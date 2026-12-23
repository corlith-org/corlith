# Plugin interface stability

Plugins are third-party code, increasingly written and updated by agents on a schedule, and
sites cannot all upgrade at once. This document is the promise the host makes to plugin
authors about the plugin interface (`wit/plugin.wit`) and how it is kept. The promise is
enforced in code; the tests named below fail if it is broken.

## What the interface is

The interface is everything a plugin component and the host exchange:

- the WIT package `corlith:plugin` in `wit/plugin.wit`: the `types`, `host`, `packages`,
  `content`, `visitors` and `outside` interfaces and the `plugin` world (`handle-hook`, `handle-request`, `handle-job`,
  `handle-action`);
- the meaning of its values: the stable error `code`s (`capability_denied`, `invalid`,
  `not_found`, `too_large`, `limit`, `conflict`, `unavailable`, `plugin`), the JSON shape of
  `principal`, and how the host treats a guest's answer (status, headers, content types, UI
  documents);
- the WASI 0.2 imports the host links (with filesystem, sockets, environment and precise
  clocks removed or coarsened; see `docs/ARCHITECTURE.md`);
- the manifest keys the host reads (`plugin.toml`), including `api_version`.

**Core hook names and payload keys: not yet covered.** Today nothing versions the names of
the hooks the kernel fires or the keys of their payloads: they changed (`bundle` →
`subtype`, `langcode` → `language`, `presave` → `before_save`, `predelete` →
`before_delete`) while `api_version` `0.2` and `0.1` were still accepted, so a plugin built
against the old names is installed and reads nothing where it read a key. Whether such a
change will bump `api_version`, or core hook names and payloads will be frozen per
`api_version`, has not been decided; it is an open item in `docs/ROADMAP.md` ("Twentieth
review L11"), to be settled before plugin authors are invited. Until then, do not rely on
a core hook's name or payload staying the same between host versions.

## Versioning

The WIT package carries a semantic version: `package corlith:plugin@MAJOR.MINOR.PATCH;`.
While MAJOR is 0, MINOR plays the role of the major version (`0.1` and `0.2` are
incompatible; `0.2.0` and `0.2.3` are compatible), exactly as wasmtime matches imports.
A manifest's `api_version` is `MAJOR.MINOR` (`"0.3"`) and must name the version the
component was built against; `InterfaceVersion` (`crates/corlith-plugin/src/interface.rs`)
lists the versions this host runs.

The current version is **`corlith:plugin@0.3.0`** (`api_version = "0.3"`). It is **not frozen
yet**: until a release declares it, it may still change without a new version. `0.2.0` and `0.1.0`
are frozen in `wit/frozen/` and are **deprecated**; both still run.

### What is a breaking change (needs a new major)

Anything that could make a component built against the previous version fail to link,
fail at run time or behave differently:

- removing or renaming an interface, function, type, record field, enum case or variant
  case; changing a parameter or result type; reordering record fields or cases;
- adding a field to a record or a case to an enum/variant that the *guest* receives or
  returns (records and enums are closed in the component model), or adding a function to
  the world's **exports** (old guests do not export it);
- changing the meaning of an existing value: an error code, a JSON shape, a limit becoming
  stricter, a header or content type no longer allowed;
- requiring a manifest key, or giving an existing key a new meaning.

Example: 0.2.0 added `route` and `params` to `request`. A 0.1 guest would fail to lift the
larger record, so this was a new major version, and the host adapts requests for 0.1
guests (see below). 0.3.0 added `mount` and `language` to `request` and the exports
`handle-job` and `handle-action`.

### What is not breaking (minor or patch)

- adding a new function to the `host` interface (old guests do not import it), or a new
  interface the world imports;
- adding a new optional manifest key with a default that preserves old behaviour;
- relaxing a limit, accepting more content types, improving error *messages* (not codes);
- documentation and comments.

Adding a host import is still gated by a capability like every other; a new capability is
a manifest change administrators review.

## How the host supports several versions side by side

- **One `bindgen!` world per supported version** (`crates/corlith-plugin/src/bindings.rs`):
  `current` from `wit/plugin.wit`, `v0_2` and `v0_1` from the frozen files. All are linked into the
  same linker; their imports have different versioned names, so they never collide.
- **One broker.** The previous versions' host imports are implemented by converting their
  arguments and delegating to the current implementation (`src/compat.rs`), so the
  capability checks, limits and logging are the same code for every version.
- **One adapter per call** (`WorldPre` in `src/runtime/mod.rs`). A component is matched to
  exactly one world when it is compiled; a component that exports one version but imports
  another is refused. Calls go through the matched world, translating current-version
  requests and responses for older guests (a 0.2 guest gets the request without `mount` and
  `language`, a 0.1 guest also without `route` and `params`; neither is ever given a job).
- **The gate.** `Manifest::parse` refuses an `api_version` the host does not run, with an
  error that says whether the plugin is too new ("upgrade Corlith") or too old ("rebuild
  against 0.3"). Install and every start refuse a component whose actual interface differs
  from its manifest's `api_version`.

Tests: `tests/worlds.rs` (components of every version, made from the WIT files alone),
`tests/versions.rs` (`the_previous_interface_runs_beside_the_current_one`,
`api_version_must_match_the_component`), `tests/interface.rs` (frozen files are pinned by
hash, the SDK's copy is identical to `wit/plugin.wit`, the version lists agree),
`examples/plugins/previous` and `examples/plugins/legacy` (guests built directly against the
frozen 0.2 and 0.1 files).

## Releasing a new major version

1. Copy the current `wit/plugin.wit` unchanged to `wit/frozen/plugin@<current>.wit` and add
   its SHA-256 to `FROZEN` in `tests/interface.rs`. Frozen files are never edited again.
2. Make the change in `wit/plugin.wit`, bump its package version and copy it to
   `sdk/corlith-plugin-sdk/wit/plugin.wit` (a test fails until the copies match).
3. Add the version to `InterfaceVersion` (new current, old one deprecated), a world for the
   old one in `bindings.rs`, its conversions in `compat.rs` and a `WorldPre` variant.
4. Drop the version that is now two majors old (its world, conversions, variant and
   frozen file), following the deprecation policy below.
5. Keep a guest built against the now-previous version in `examples/plugins` and test it.

## Deprecation policy

- The host runs the **current and the previous** major version at least. When a new major is
  released, the previous one becomes deprecated and the one before it is removed once the
  promise below allows it: 0.1 runs beside 0.3 for that reason.
- A deprecated version keeps working for **at least six months and at least two host
  minor releases** after the release that deprecated it, whichever is longer. Its removal is
  announced in the release notes of the release before the one that removes it.
- Deprecation is signalled to package authors and administrators: `Manifest::deprecations()`
  returns a notice naming the replacement and the host logs it whenever such a package is
  installed or enabled. The admin and the CLI are to show the same notice beside the
  package (listed in the roadmap's open items until they do), and the
  continuous-improvement pipeline is to treat it as an objective for the package's next run.
- Security fixes may restrict a deprecated version earlier (for example, refuse a host
  import whose semantics turned out unsafe); such a change is called out in the release
  notes and the error code `capability_denied` or `unavailable` is used, never a trap.
