# The draft build path: what the checker allows and what it relies on

This file is for a human reviewer who knows serde_derive's and rustc's expansion surface. It
lists precisely what a model-written plugin draft may contain, what is checked after the
build, what the container provides regardless, and the risks that remain. The code is the
authority; every list below is a constant in the named file, and tests fail when the code and
the vendored sources disagree.

## The invariant

**No token the compiler will treat as code is exempt from the checker, wherever it is
written** — in items, in macro inputs, in attribute arguments, and in string literals that a
derive macro parses as Rust (fourth security review, F3).

## 1. Build inputs are constructed, not checked and passed on

`src/policy.rs`:

- A draft is source files at allowed paths (`src/paths.rs::classify`: `plugin.toml`,
  `README.md`, `src/**.rs`, `tests/**.rs`, `assets/**`) plus a list of declared
  dependencies. `Cargo.toml`, `Cargo.lock`, `build.rs` (any case, any directory), toolchain
  and Cargo configuration files are refused.
- `Cargo.toml` is generated: `build = false`, no auto-discovered targets, no `[patch]`,
  `[replace]`, `[build-dependencies]`, `links`, git or registry sources; its own empty
  workspace; `unsafe_code = "forbid"`.
- Dependencies: the SDK plus `ALLOWED_DEPENDENCIES` (base64, hex, percent-encoding,
  form_urlencoded, itoa — exact versions, default features off, no build script, no
  procedural macro, none exports a macro).
- `Cargo.lock` is generated from the image's vendored snapshot (`plugin-build/Cargo.lock`).
- `#![forbid(unsafe_code)]` is injected at the top of `src/lib.rs`.

## 2. The source checker (`src/source.rs`)

Every `src/**.rs` and `tests/**.rs` file must parse with `syn::parse_file` and must not start
with `#!`. Its token trees are then walked — including every macro input and attribute body,
where a syntax tree would stop — with these rules:

### 2.1 Words and identifiers

- `FORBIDDEN_WORDS` appear nowhere as identifiers (raw identifiers are unwrapped first):
  `asm`, `concat_idents`, `env`, `extern`, `global_asm`, `macro_rules`, `naked_asm`,
  `option_env`, `proc_macro`, `unsafe`.
- Identifiers are ASCII.

### 2.2 Macros

- A call `name!(…)`/`name![…]`/`name!{…}` must name a macro on the allow-list (the last
  path segment is compared):
  - `STANDARD_MACROS`: `assert`, `assert_eq`, `assert_ne`, `cfg`, `column`, `compile_error`,
    `concat`, `dbg`, `debug_assert`, `debug_assert_eq`, `debug_assert_ne`, `eprint`,
    `eprintln`, `file`, `format`, `format_args`, `include`, `include_bytes`, `include_str`,
    `line`, `matches`, `module_path`, `panic`, `print`, `println`, `stringify`,
    `thread_local`, `todo`, `unimplemented`, `unreachable`, `vec`, `write`, `writeln`;
  - `SDK_MACROS`: `json`, `register_plugin`;
  - the declared dependencies' macros (none today).
- `include!`, `include_str!`, `include_bytes!` take exactly one plain string literal naming
  a file of the draft (relative to the calling file, never absolute, no `\`, `:` or NUL,
  never leaving the draft; `include!` only `src/**.rs`, the others `src/**` or `assets/**`).
  Their names appear nowhere except as such a call (so they cannot be passed to or renamed
  by anything).
- `use … as <name>` where `<name>` is an allowed macro name or an `include*` name is
  refused, so no other macro can be renamed onto the allow-list.
- `macro_rules!` is refused (it is a forbidden word). Decision: a declarative macro lets a
  draft assemble a forbidden call from fragments (`$m!($e)`) that the walker only sees
  separately, and recursive expansion is a compile-time denial of service bounded only by
  `recursion_limit`; plugins do not need it.
- Macro inputs are walked by the same rules as any other tokens (a forbidden word, an
  attribute or a macro call inside `vec![…]`, `json!(…)`, `register_plugin!(…)` is found).
- Name collisions: `SNAPSHOT_EXPORTED_MACROS` lists every `#[macro_export]` macro of the
  vendored snapshot and the SDK; only `json` and `register_plugin` share a name with the
  allow-list (unit test `the_snapshot_macros_are_classified`). The container test
  `every_macro_and_serde_key_of_the_snapshot_is_classified` fails when the snapshot gains or
  loses an exported macro, a procedural macro or a serde key.

### 2.3 Attributes

Every `#[…]` and `#![…]` — on items, fields, variants, statements, expressions, inside macro
inputs and inside `cfg_attr` — must be on `ATTRIBUTE_POLICY` and take the listed form.
Values are always *plain literals or plain paths*: never a macro call (`#[doc =
include_str!(…)]`, `concat!`, `stringify!`), never two tokens.

| Attribute | Allowed keys / arguments | Value grammar |
|---|---|---|
| `allow`, `warn`, `deny`, `forbid`, `expect` | lint paths; `reason` | lint: plain path (`dead_code`, `clippy::x`); `reason`: string literal |
| `automatically_derived`, `cold`, `default`, `non_exhaustive`, `test`, `track_caller`, `rustfmt::skip` | none | word only |
| `cfg` | one predicate | `name`, `name = "literal"`, `all(…)`, `any(…)`, `not(one)` — nothing else (`accessible`, `version` refused) |
| `cfg_attr` | predicate, then attributes | predicate as `cfg`; each attribute checked by this table |
| `derive` | derive paths | plain path whose last segment is on `ALLOWED_DERIVES` (`Clone`, `Copy`, `Debug`, `Default`, `Deserialize`, `Eq`, `Hash`, `Ord`, `PartialEq`, `PartialOrd`, `Serialize`) |
| `doc` | `= "…"`; `hidden`, `inline`, `no_inline`, `alias` | string literal (doc comments become this); `alias`: string literal |
| `ignore`, `must_use` | word or `= "…"` | string literal |
| `inline` | word; `always`, `never` | word |
| `repr` | `C`, `Rust`, `transparent`, `packed`, integer types; `packed(N)`, `align(N)` | unsuffixed integer literal |
| `deprecated` | word; `= "…"`; `since`, `note` | string literals |
| `should_panic` | word; `expected` | string literal |
| `serde` | see 2.4 | see 2.4 |

Everything else is refused, including `path`, `debugger_visualizer`, `link`, `link_name`,
`link_section`, `export_name`, `no_mangle`, `used`, `no_std`, `no_main`, `feature`,
`crate_type`, `crate_name`, `recursion_limit`, `type_length_limit`, `macro_use`,
`macro_export`, `proc_macro*`, `diagnostic::*`, `unsafe(…)`, every `clippy::` tool attribute
(lint levels with `clippy::` paths are fine) and any attribute added to the language later.

### 2.4 `#[serde(…)]` (`SERDE_KEYS`)

serde_derive parses some string values as Rust and the compiler expands what it parses. Each
key is classified; a key not listed is refused; the classification is compared with the
vendored serde_derive's `internals/symbol.rs` by the container test.

| Key | Grammar | Why |
|---|---|---|
| `deny_unknown_fields`, `field_identifier`, `flatten`, `other`, `skip`, `skip_deserializing`, `skip_serializing`, `transparent`, `untagged`, `variant_identifier` | word only | flags |
| `alias`, `content`, `expecting`, `tag` | string literal | data, never parsed as code |
| `rename`, `rename_all`, `rename_all_fields` | string literal, or `(serialize = "…", deserialize = "…")` with literals | data |
| `crate`, `with`, `serialize_with`, `deserialize_with`, `skip_serializing_if`, `getter` | string literal holding a **plain path** (`a::b::c`, optional leading `::`, no generics, no turbofish, no expressions); parsed with `syn::Path` and walked by 2.1/2.2 | serde parses these as paths/expression paths; a turbofish could carry a `{ block }` |
| `default` | word, or plain path as above | |
| `from`, `into`, `try_from` | string literal holding a **restricted type**: paths without `qself` whose arguments are types of the same grammar or lifetimes; references; tuples; slices; parentheses; `!`. No arrays (their length is an expression), no const arguments, no associated-type bindings, no `Fn(…)` sugar, no `fn` pointers, no `impl`/`dyn`, no macros. Parsed with `syn::Type` and walked | serde parses these with `syn::Type`; the reviewer's exploit was an array length block |
| `bound` | refused | where-clauses can hold const-generic expressions |
| `remote` | refused | derives for another crate's type; not needed |
| `borrow` | refused (word and value) | not needed; the value is parsed as lifetimes |

## 3. Checked after every build (`corlith-kernel/src/assistant.rs`)

The build runs `cargo build --message-format=json` and the build script then prints rustc's
dep-info for the draft crate. The host parses both (`BuildReport`) and refuses the build —
discarding the component *and every compiler message* — when:

- a procedural macro other than `ALLOWED_PROC_MACROS` (`serde_derive`,
  `wit_bindgen_rust_macro`) ran;
- a build script of the draft package was built or ran;
- the compiler read any file outside the draft's `src/` and `assets/` (dep-info inputs);
- the draft crate read an environment variable at compile time (`# env-dep:`).

A successful build without dep-info, or whose dep-info does not name the draft's `src/lib.rs`, is
an internal error, not a success. The build script knows the two places Cargo writes dep-info to
(`deps/` until 1.99, `build/<package>/<hash>/out/` from 1.100); with a Cargo that has a third,
nothing is built until the script knows it too.

## 4. Compiler output is untrusted

Nothing the compiler prints is shown as it is (`compiler_messages`). From cargo's JSON only
these are kept, re-rendered as `file:line:column: error[code]: message`:

- errors of the draft package only (no warnings, notes, help, children, `rendered` text or
  source snippets), at most 20, deduplicated, one line each, at most 400 characters;
- the file only when it is a draft `src/**.rs` path (otherwise the draft call site of the
  macro expansion, otherwise nothing);
- the message, **except** when it can carry text a draft chose or the build read — then a
  fixed "withheld" text replaces it: E0080 (constant evaluation: the panic payload), and any
  error without a code that comes from a macro expansion or from a line that calls a macro
  (`compile_error!` direct or generated).

The raw tail of standard error is never used for compiler output (only for Docker's own
start-up failures and the image inspection).

## 5. What the container provides regardless (`docker/dev.Dockerfile`, `Sandbox::args_for`)

- A plain `docker run` from the **verified image id** (`sha256:…`), never the tag and never
  the developer workspace's compose service, which mounts the repository: no `--mount`,
  `--volume`, `--volumes-from`, `--env-file`, device, pid/ipc/userns sharing or added
  capability (unit test `the_sandbox_has_no_network_no_host_files_and_hard_limits`). An image
  that declares volumes is refused.
- `--network none`, `--read-only`, uid 10001, `--cap-drop ALL`, `no-new-privileges`, CPU,
  memory (no swap), process, file-size and wall-clock limits, a size-limited tmpfs for
  `/build` and `/tmp`, `--pull never`, no log driver; the draft arrives as a tar on standard
  input; `env -i` for cargo; the toolchain called directly.
- **No secrets in the image.** It contains the Rust toolchain, Node.js, the SDK, the
  snapshot and its vendored sources — nothing from the operator. Container test
  `the_build_image_holds_no_secrets` checks for key, credential and environment files and
  secret-looking environment variables. World-readable system files (`/etc/passwd`) exist,
  which is why sections 3 and 4 exist.
- **Image pinning (F10h).** Before the first build of an image id, the check self-tests it
  (the image's snapshot lockfile and SDK match this build of Corlith; a known-good plugin
  builds) and pins the id; `corlith ai build` records verified ids per user
  (`%LOCALAPPDATA%`/`$XDG_CACHE_HOME`/`~/.cache` `corlith/sandbox-verified/`). A tag that
  later resolves to another id is refused for the rest of that check's life; an id other
  than a configured `Sandbox::digest` is refused before anything runs.

## 6. Residual risks

1. **Compile-time computation inside the draft is allowed.** Constant evaluation, generics and
   trait resolution are Turing-complete; they are bounded only by the wall-clock, memory and
   process limits.
2. **Numeric side channel if the checker is bypassed.** A value computed at compile time from a
   file (e.g. a byte of `include_bytes!` used as an array length) can appear in a type name in
   a coded error such as E0308. Section 4 does not remove type names. With the checker
   intact no such file can be read (2.2), and section 3 then refuses the build anyway when
   dep-info is written; the residual is a few bytes per failed build if both the checker and
   dep-info are defeated.
3. **The checker compares macro names, not resolved paths.** It relies on no reachable crate
   exporting a different macro under an allowed name (enforced against the snapshot by the
   tests in 2.2) and on renames being refused.
4. **Messages with codes are passed on.** They can quote identifiers and literals the draft
   itself wrote; that is not exfiltration of anything the draft did not already contain.
5. **serde_derive itself is trusted** (pinned version 1.0.230 in the vendored snapshot), as are
   rustc and the SDK's own procedural macro (wit-bindgen, reached only through the SDK).
6. **The verification cache is trusted per user.** A forged record in the user's own cache
   directory only skips the functional self-test for that id; the id is still pinned and the
   post-build checks of section 3 still run.
