//! Source-level checks of a draft's Rust files (security reviews T3 and F3), by parsing, not
//! by searching text. `crates/corlith-ai/SECURITY.md` lists precisely what is allowed.
//!
//! The invariant: **no token the compiler will treat as code is exempt from the checker,
//! wherever it is written** — in items, in macro inputs, in attribute arguments, and in the
//! string literals that a derive macro parses as Rust.
//!
//! A file must parse as Rust ([`syn::parse_file`]). Its token trees (which include the
//! bodies of macro calls and attributes, where a syntax tree would stop) are then walked
//! against allow-lists:
//!
//! * every attribute (`#[…]` or `#![…]`, anywhere: on items, statements, expressions, inside
//!   macro inputs, inside `cfg_attr`) must be on [`ATTRIBUTE_POLICY`], and its arguments must
//!   match that attribute's grammar: allowed keys only, values that are plain literals, plain
//!   paths or (for serde's `from`/`into`/`try_from`) a restricted type, never a macro call or
//!   any other expression. A string that serde parses as Rust is parsed here as exactly the
//!   node serde expects and walked by the same rules; `bound` and `remote` are refused. So
//!   `#[path]`, `#![feature]`, `#[link]`, `#[export_name]`, `#[doc = include_str!(…)]` and
//!   any attribute added to the language later are refused;
//! * every macro call names an allowed macro (the standard ones in [`STANDARD_MACROS`], the
//!   SDK's and the declared dependencies'), and no `use … as <macro name>` can rename another
//!   macro to an allowed name; there is no `macro_rules!` (refused: it would let a draft
//!   assemble a forbidden call from fragments the walker sees only separately, and recursive
//!   expansion is a compile-time denial of service);
//! * `include!`, `include_str!` and `include_bytes!` take exactly one string literal naming
//!   a file of the draft itself (resolved relative to the calling file, never absolute, never
//!   outside the draft), and their names appear nowhere else;
//! * the words in [`FORBIDDEN_WORDS`] (`unsafe`, `extern`, `env`, …) appear nowhere;
//! * identifiers are ASCII, so no look-alike can stand in for a name on a list.

use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;

use proc_macro2::{Delimiter, Spacing, TokenStream, TokenTree};

/// How an attribute may be written. Every form not listed is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeForm {
    /// `#[name]` only.
    Word,
    /// `#[name]` or `#[name = "literal"]`.
    WordOrLiteral,
    /// `#[cfg(predicate)]`: identifiers, `name = "literal"`, `all(…)`, `any(…)`, `not(…)`.
    Cfg,
    /// `#[cfg_attr(predicate, attribute, …)]`: each attribute checked by this policy.
    CfgAttr,
    /// `#[derive(Name, …)]`: plain paths whose last segment is on [`ALLOWED_DERIVES`].
    Derive,
    /// `#[doc = "literal"]` (doc comments) or `#[doc(hidden | inline | no_inline | alias =
    /// "literal")]`.
    Doc,
    /// `#[allow(lint, tool::lint, reason = "literal")]` and the other lint levels.
    Lint,
    /// `#[inline]`, `#[inline(always)]`, `#[inline(never)]`.
    Inline,
    /// `#[repr(C | Rust | transparent | <integer type> | packed | packed(N) | align(N))]`.
    Repr,
    /// `#[deprecated]`, `#[deprecated = "literal"]`, `#[deprecated(since = "…", note = "…")]`.
    Deprecated,
    /// `#[should_panic]` or `#[should_panic(expected = "literal")]`.
    ShouldPanic,
    /// `#[serde(…)]`: the keys of [`SERDE_KEYS`], each with its value grammar.
    Serde,
}

/// The attributes a draft may use, each with the only form it may take. Anything else —
/// including every attribute that names a file (`path`, `debugger_visualizer`), links code
/// (`link`, `export_name`, `no_mangle`, `link_section`), changes the crate (`no_std`,
/// `feature`, `crate_type`) or takes text a macro parses as code — is refused.
pub const ATTRIBUTE_POLICY: &[(&str, AttributeForm)] = &[
    ("allow", AttributeForm::Lint),
    ("automatically_derived", AttributeForm::Word),
    ("cfg", AttributeForm::Cfg),
    ("cfg_attr", AttributeForm::CfgAttr),
    ("cold", AttributeForm::Word),
    ("default", AttributeForm::Word),
    ("deny", AttributeForm::Lint),
    ("deprecated", AttributeForm::Deprecated),
    ("derive", AttributeForm::Derive),
    ("doc", AttributeForm::Doc),
    ("expect", AttributeForm::Lint),
    ("forbid", AttributeForm::Lint),
    ("ignore", AttributeForm::WordOrLiteral),
    ("inline", AttributeForm::Inline),
    ("must_use", AttributeForm::WordOrLiteral),
    ("non_exhaustive", AttributeForm::Word),
    ("repr", AttributeForm::Repr),
    ("rustfmt::skip", AttributeForm::Word),
    ("serde", AttributeForm::Serde),
    ("should_panic", AttributeForm::ShouldPanic),
    ("test", AttributeForm::Word),
    ("track_caller", AttributeForm::Word),
    ("warn", AttributeForm::Lint),
];

/// Derives a draft may use: the standard library's and serde's (through the SDK). The
/// snapshot has no other derive macro a draft can reach (checked against the vendored
/// sources by the build image's tests).
pub const ALLOWED_DERIVES: &[&str] = &[
    "Clone",
    "Copy",
    "Debug",
    "Default",
    "Deserialize",
    "Eq",
    "Hash",
    "Ord",
    "PartialEq",
    "PartialOrd",
    "Serialize",
];

/// The value grammar of one `#[serde(…)]` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SerdeValue {
    /// The bare key (`deny_unknown_fields`, `skip`, …).
    Flag,
    /// A string literal that serde treats as data (a field name, a tag), never as code.
    Literal,
    /// A string literal, or `(serialize = "…", deserialize = "…")` with string literals.
    LiteralOrPair,
    /// A string literal holding a plain path `a::b::c` (no generics, no expressions), which
    /// serde parses as a path; it is parsed and walked here as one.
    Path,
    /// The bare key, or a string literal holding a plain path.
    FlagOrPath,
    /// A string literal holding a type serde parses with `syn::Type`: only paths (with type
    /// and lifetime arguments of the same grammar), references, tuples, slices and `!` — no
    /// arrays (their length is an expression), no macros, no `impl`/`dyn`, no
    /// qualified paths, no const arguments.
    Type,
    /// Refused, with the reason.
    Refused(&'static str),
}

/// Every key serde_derive accepts in `#[serde(…)]`, classified. A key not listed is refused;
/// the build image's tests fail when the vendored serde_derive gains a key not listed here.
pub const SERDE_KEYS: &[(&str, SerdeValue)] = &[
    ("alias", SerdeValue::Literal),
    (
        "borrow",
        SerdeValue::Refused(
            "`borrow` is not needed by plugins (and `borrow = \"…\"` is parsed as lifetimes)",
        ),
    ),
    (
        "bound",
        SerdeValue::Refused("`bound` is parsed as Rust where-clauses, which can hold expressions"),
    ),
    ("content", SerdeValue::Literal),
    ("crate", SerdeValue::Path),
    ("default", SerdeValue::FlagOrPath),
    ("deny_unknown_fields", SerdeValue::Flag),
    ("deserialize_with", SerdeValue::Path),
    ("expecting", SerdeValue::Literal),
    ("field_identifier", SerdeValue::Flag),
    ("flatten", SerdeValue::Flag),
    ("from", SerdeValue::Type),
    ("getter", SerdeValue::Path),
    ("into", SerdeValue::Type),
    ("other", SerdeValue::Flag),
    (
        "remote",
        SerdeValue::Refused("`remote` derives for another crate's type; plugins do not need it"),
    ),
    ("rename", SerdeValue::LiteralOrPair),
    ("rename_all", SerdeValue::LiteralOrPair),
    ("rename_all_fields", SerdeValue::LiteralOrPair),
    ("serialize_with", SerdeValue::Path),
    ("skip", SerdeValue::Flag),
    ("skip_deserializing", SerdeValue::Flag),
    ("skip_serializing", SerdeValue::Flag),
    ("skip_serializing_if", SerdeValue::Path),
    ("tag", SerdeValue::Literal),
    ("transparent", SerdeValue::Flag),
    ("try_from", SerdeValue::Type),
    ("untagged", SerdeValue::Flag),
    ("variant_identifier", SerdeValue::Flag),
    ("with", SerdeValue::Path),
];

/// Words serde_derive knows that are not keys of `#[serde(…)]` (the attribute's own name,
/// the sub-keys of `rename(…)`, and the standard attributes it reads).
pub const SERDE_NON_KEYS: &[&str] = &[
    "deserialize",
    "non_exhaustive",
    "repr",
    "serde",
    "serialize",
];

/// Standard-library macros a draft may call. `include*` are on it but restricted (see the
/// module documentation); `env!`, `option_env!`, `asm!`, `global_asm!` and
/// `concat_idents!` are not.
pub const STANDARD_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "include",
    "include_bytes",
    "include_str",
    "line",
    "matches",
    "module_path",
    "panic",
    "print",
    "println",
    "stringify",
    "thread_local",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// Macros the plugin SDK exports (and re-exports).
pub const SDK_MACROS: &[&str] = &["json", "register_plugin"];

/// Every `#[macro_export]` macro of the build image's vendored snapshot and of the SDK, by
/// name, as enumerated from their sources (`docker/dev.Dockerfile`'s `/opt/corlith/vendor`
/// and `/opt/corlith/sdk`). A draft calls a macro only by a name on its allow-list, so of
/// these only `json` (serde_json, re-exported by the SDK) and `register_plugin` (the SDK)
/// are callable; the rest are classified "not callable". The build image's tests fail when
/// the snapshot gains or loses a name here, and this crate's tests fail when an allowed name
/// collides with any other entry.
pub const SNAPSHOT_EXPORTED_MACROS: &[&str] = &[
    "Token",
    "__anyhow",
    "__bitflags_expr_safe_attrs",
    "__bitflags_flag",
    "__bitflags_flag_name",
    "__bitflags_item_safe_attrs",
    "__bitflags_match",
    "__declare_internal_bitflags",
    "__declare_public_bitflags",
    "__extern_wasm",
    "__fallback_ensure",
    "__fancy_ensure",
    "__impl_bitflags",
    "__impl_external_bitflags",
    "__impl_external_bitflags_arbitrary",
    "__impl_external_bitflags_bytemuck",
    "__impl_external_bitflags_my_library",
    "__impl_external_bitflags_serde",
    "__impl_internal_bitflags",
    "__impl_public_bitflags",
    "__impl_public_bitflags_consts",
    "__impl_public_bitflags_forward",
    "__impl_public_bitflags_iter",
    "__impl_public_bitflags_ops",
    "__log",
    "__log_enabled",
    "__log_key",
    "__log_logger",
    "__log_value",
    "__log_value_error",
    "__log_value_serde",
    "__log_value_sval",
    "__parse_ensure",
    "__private_serialize",
    "__require_serde_not_serde_core",
    "__serialize_unimplemented",
    "__serialize_unimplemented_helper",
    "__serialize_unimplemented_method",
    "_for_each_operator_impl",
    "_for_each_visit_operator_impl",
    "_for_each_visit_simd_operator_impl",
    "anyhow",
    "as_debug",
    "as_display",
    "as_error",
    "as_serde",
    "as_sval",
    "bail",
    "bitflags",
    "bitflags_match",
    "braced",
    "bracketed",
    "cfg_select",
    "custom_keyword",
    "custom_punctuation",
    "custom_punctuation_len",
    "custom_punctuation_repr",
    "custom_punctuation_unexpected",
    "debug",
    "decode_sint_arr",
    "decode_uint_arr",
    "define_memchr_quickcheck",
    "define_substring_forward_quickcheck",
    "define_substring_reverse_quickcheck",
    "encode_fixed_sint_arr",
    "encode_fixed_uint_arr",
    "encode_sint_arr",
    "encode_uint_arr",
    "ensure",
    "error",
    "format_ident",
    "format_ident_impl",
    "forward_to_deserialize_any",
    "forward_to_deserialize_any_helper",
    "forward_to_deserialize_any_method",
    "impl_clone_for_custom_keyword",
    "impl_clone_for_custom_punctuation",
    "impl_extra_traits_for_custom_keyword",
    "impl_extra_traits_for_custom_punctuation",
    "impl_parse_for_custom_keyword",
    "impl_parse_for_custom_punctuation",
    "impl_to_tokens_for_custom_keyword",
    "impl_to_tokens_for_custom_punctuation",
    "indexmap_with_default",
    "indexset_with_default",
    "info",
    "json",
    "json_expect_expr_comma",
    "json_internal",
    "json_internal_vec",
    "json_unexpected",
    "log",
    "log_enabled",
    "parenthesized",
    "parse_macro_input",
    "parse_quote",
    "parse_quote_spanned",
    "pounded_var_names",
    "pounded_var_names_with_context",
    "pounded_var_with_context",
    "quote",
    "quote_bind_into_iter",
    "quote_bind_next_or_break",
    "quote_each_token",
    "quote_each_token_spanned",
    "quote_spanned",
    "quote_spanned_with_expanded_span",
    "quote_token",
    "quote_token_spanned",
    "quote_token_with_context",
    "quote_token_with_context_spanned",
    "quote_tokens_with_context",
    "quote_tokens_with_context_spanned",
    "register_plugin",
    "stringify_punct",
    "trace",
    "uwrite",
    "uwriteln",
    "warn",
];

/// Every procedural macro of the vendored snapshot, as `kind name` (only `serde_derive` and
/// `wit-bindgen-rust-macro` are procedural-macro crates). `derive Serialize` and `derive
/// Deserialize` are on [`ALLOWED_DERIVES`] (their helper attribute `serde` is governed by
/// [`SERDE_KEYS`]); `function generate` (wit-bindgen's) is not callable: its name is on no
/// allow-list and its crate is not a dependency a draft can name.
pub const SNAPSHOT_PROC_MACROS: &[&str] = &[
    "derive Deserialize attributes(serde)",
    "derive Serialize attributes(serde)",
    "function generate",
];

/// Words a draft may not use anywhere: they reach outside the sandbox at build time or at
/// run time, or define macros that could assemble forbidden calls.
pub const FORBIDDEN_WORDS: &[&str] = &[
    "asm",
    "concat_idents",
    "env",
    "extern",
    "global_asm",
    "macro_rules",
    "naked_asm",
    "option_env",
    "proc_macro",
    "unsafe",
];

/// The macros that read files at build time.
const INCLUDE_MACROS: &[&str] = &["include", "include_bytes", "include_str"];

/// Rust keywords: a keyword followed by `!(…)` (as in `if !(a && b)`) is not a macro call.
const KEYWORDS: &[&str] = &[
    "Self", "abstract", "as", "async", "await", "become", "box", "break", "const", "continue",
    "crate", "do", "dyn", "else", "enum", "false", "final", "fn", "for", "gen", "if", "impl", "in",
    "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsized", "use", "virtual", "where", "while", "yield",
];

/// `#[repr(…)]` words.
const REPR_WORDS: &[&str] = &[
    "C",
    "Rust",
    "transparent",
    "packed",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
];

/// The policy entry for the attribute `path`, if any.
pub fn attribute_form(path: &str) -> Option<AttributeForm> {
    ATTRIBUTE_POLICY
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, form)| *form)
}

/// The classification of the serde key `key`, if any.
pub fn serde_key(key: &str) -> Option<SerdeValue> {
    SERDE_KEYS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| *value)
}

/// Every problem with the Rust file at `path` (a draft path), given the draft's `files`
/// (for `include*` targets) and the macros it may call.
pub(crate) fn source_problems(
    path: &str,
    source: &str,
    files: &BTreeMap<String, String>,
    macros: &BTreeSet<&str>,
) -> Vec<String> {
    match syn::parse_file(source) {
        Ok(file) if file.shebang.is_some() => {
            return vec!["must not start with a `#!` line".to_owned()];
        }
        Ok(_) => {}
        Err(error) => return vec![format!("is not valid Rust: {error}")],
    }
    let tokens = match TokenStream::from_str(source) {
        Ok(tokens) => tokens,
        Err(error) => return vec![format!("is not valid Rust: {error}")],
    };
    let mut walker = Walker {
        path,
        files,
        macros,
        problems: BTreeSet::new(),
    };
    walker.walk(tokens);
    walker.problems.into_iter().collect()
}

struct Walker<'a> {
    path: &'a str,
    files: &'a BTreeMap<String, String>,
    macros: &'a BTreeSet<&'a str>,
    problems: BTreeSet<String>,
}

fn ident_name(token: &TokenTree) -> Option<String> {
    match token {
        TokenTree::Ident(ident) => {
            let text = ident.to_string();
            Some(text.strip_prefix("r#").map(str::to_owned).unwrap_or(text))
        }
        _ => None,
    }
}

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == c)
}

/// Split a token stream at top-level commas.
fn split_commas(stream: TokenStream) -> Vec<Vec<TokenTree>> {
    let mut pieces = vec![Vec::new()];
    for token in stream {
        if is_punct(Some(&token), ',') {
            pieces.push(Vec::new());
        } else if let Some(last) = pieces.last_mut() {
            last.push(token);
        }
    }
    pieces.retain(|piece| !piece.is_empty());
    pieces
}

/// Whether `tokens[index..]` starts with `::`.
fn path_separator(tokens: &[TokenTree], index: usize) -> bool {
    matches!(tokens.get(index), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == Spacing::Joint)
        && is_punct(tokens.get(index + 1), ':')
}

/// The leading `a::b::c` path of an attribute or derive, and the tokens after it.
fn leading_path(tokens: &[TokenTree]) -> (String, &[TokenTree]) {
    let mut path = String::new();
    let mut index = 0;
    while let Some(name) = tokens.get(index).and_then(ident_name) {
        path.push_str(&name);
        index += 1;
        if path_separator(tokens, index) {
            path.push_str("::");
            index += 2;
        } else {
            break;
        }
    }
    (path, &tokens[index..])
}

/// Whether `tokens` are exactly a plain path: an optional leading `::`, then identifiers
/// separated by `::` (no generics, no literals, nothing else).
fn is_plain_path(tokens: &[TokenTree]) -> bool {
    let start = if path_separator(tokens, 0) { 2 } else { 0 };
    let (path, rest) = leading_path(&tokens[start..]);
    !path.is_empty() && !path.ends_with("::") && rest.is_empty()
}

/// One argument of an attribute: `path`, `path(…)` or `path = value`.
enum Meta<'a> {
    Word(String),
    List(String, TokenStream),
    NameValue(String, &'a [TokenTree]),
    Other,
}

fn meta(tokens: &[TokenTree]) -> Meta<'_> {
    let (path, rest) = leading_path(tokens);
    if path.is_empty() || path.ends_with("::") {
        return Meta::Other;
    }
    match rest {
        [] => Meta::Word(path),
        [TokenTree::Group(group)] if group.delimiter() == Delimiter::Parenthesis => {
            Meta::List(path, group.stream())
        }
        [TokenTree::Punct(punct), value @ ..] if punct.as_char() == '=' && !value.is_empty() => {
            Meta::NameValue(path, value)
        }
        _ => Meta::Other,
    }
}

/// The value of a single plain string literal (`"…"` or `r"…"`; not a byte or C string,
/// not a macro call, not a concatenation).
fn string_literal(value: &[TokenTree]) -> Option<String> {
    match value {
        [TokenTree::Literal(literal)] => syn::parse_str::<syn::LitStr>(&literal.to_string())
            .ok()
            .filter(|literal| literal.suffix().is_empty())
            .map(|literal| literal.value()),
        _ => None,
    }
}

/// Whether `value` is a single unsuffixed integer literal.
fn integer_literal(value: &[TokenTree]) -> bool {
    match value {
        [TokenTree::Literal(literal)] => syn::parse_str::<syn::LitInt>(&literal.to_string())
            .is_ok_and(|literal| literal.suffix().is_empty()),
        _ => false,
    }
}

/// Whether `ty` is in the restricted type grammar of [`SerdeValue::Type`].
fn plain_type(ty: &syn::Type) -> bool {
    match ty {
        syn::Type::Path(path) => path.qself.is_none() && plain_path_arguments(&path.path),
        syn::Type::Reference(reference) => plain_type(&reference.elem),
        syn::Type::Tuple(tuple) => tuple.elems.iter().all(plain_type),
        syn::Type::Slice(slice) => plain_type(&slice.elem),
        syn::Type::Paren(paren) => plain_type(&paren.elem),
        syn::Type::Never(_) => true,
        _ => false,
    }
}

fn plain_path_arguments(path: &syn::Path) -> bool {
    path.segments
        .iter()
        .all(|segment| match &segment.arguments {
            syn::PathArguments::None => true,
            syn::PathArguments::AngleBracketed(arguments) => {
                arguments.args.iter().all(|argument| match argument {
                    syn::GenericArgument::Type(ty) => plain_type(ty),
                    syn::GenericArgument::Lifetime(_) => true,
                    _ => false,
                })
            }
            syn::PathArguments::Parenthesized(_) => false,
        })
}

impl Walker<'_> {
    fn refuse(&mut self, problem: String) {
        self.problems.insert(problem);
    }

    fn walk(&mut self, stream: TokenStream) {
        let tokens: Vec<TokenTree> = stream.into_iter().collect();
        let mut index = 0;
        while index < tokens.len() {
            match &tokens[index] {
                TokenTree::Punct(punct) if punct.as_char() == '#' => {
                    // `#[...]` or `#![...]`, wherever it is written.
                    let mut next = index + 1;
                    if is_punct(tokens.get(next), '!') {
                        next += 1;
                    }
                    if let Some(TokenTree::Group(group)) = tokens.get(next)
                        && group.delimiter() == Delimiter::Bracket
                    {
                        let body: Vec<TokenTree> = group.stream().into_iter().collect();
                        self.attribute(&body);
                    }
                }
                TokenTree::Ident(ident) => {
                    let name = ident_name(&tokens[index]).unwrap_or_default();
                    if !ident.to_string().is_ascii() {
                        self.refuse(format!(
                            "uses the non-ASCII identifier `{ident}`; identifiers must be ASCII"
                        ));
                    }
                    if FORBIDDEN_WORDS.contains(&name.as_str()) {
                        self.refuse(format!(
                            "uses `{name}`, which drafts may not use (it reaches outside the \
                             sandbox or defines macros)"
                        ));
                    }
                    if name == "as"
                        && let Some(target) = tokens.get(index + 1).and_then(ident_name)
                        && (self.macros.contains(target.as_str())
                            || INCLUDE_MACROS.contains(&target.as_str())
                            || ALLOWED_DERIVES.contains(&target.as_str()))
                    {
                        self.refuse(format!(
                            "renames something to `{target}`, the name of an allowed macro or \
                             derive (a renamed macro would escape the allow-list)"
                        ));
                    }
                    let call = is_punct(tokens.get(index + 1), '!')
                        && matches!(tokens.get(index + 2), Some(TokenTree::Group(_)))
                        && !KEYWORDS.contains(&name.as_str());
                    if call {
                        if let Some(TokenTree::Group(group)) = tokens.get(index + 2) {
                            self.macro_call(&name, group.stream());
                        }
                    } else if INCLUDE_MACROS.contains(&name.as_str()) {
                        self.refuse(format!(
                            "mentions `{name}` other than as a call `{name}!(\"file\")`"
                        ));
                    }
                }
                // Macro inputs, attribute bodies and every other group are walked by the
                // same rules.
                TokenTree::Group(group) => self.walk(group.stream()),
                _ => {}
            }
            index += 1;
        }
    }

    fn refuse_form(&mut self, path: &str, expected: &str) {
        self.refuse(format!(
            "uses `#[{path}]` in a form drafts may not use (allowed: {expected})"
        ));
    }

    /// Check one attribute body (`path`, `path(...)` or `path = value`) against
    /// [`ATTRIBUTE_POLICY`].
    fn attribute(&mut self, body: &[TokenTree]) {
        let (path, _) = leading_path(body);
        let Some(form) = attribute_form(&path) else {
            let allowed: Vec<&str> = ATTRIBUTE_POLICY.iter().map(|(name, _)| *name).collect();
            self.refuse(format!(
                "uses the `#[{path}]` attribute, which drafts may not use (allowed: {})",
                allowed.join(", ")
            ));
            return;
        };
        let parsed = meta(body);
        match form {
            AttributeForm::Word => {
                if !matches!(parsed, Meta::Word(_)) {
                    self.refuse_form(&path, &format!("`#[{path}]` alone"));
                }
            }
            AttributeForm::WordOrLiteral => match parsed {
                Meta::Word(_) => {}
                Meta::NameValue(_, value) if string_literal(value).is_some() => {}
                _ => self.refuse_form(&path, &format!("`#[{path}]` or `#[{path} = \"text\"]`")),
            },
            AttributeForm::Cfg => match parsed {
                Meta::List(_, stream) if split_commas(stream.clone()).len() == 1 => {
                    let pieces = split_commas(stream);
                    self.cfg_predicate(&pieces[0]);
                }
                _ => self.refuse_form(&path, "`#[cfg(predicate)]`"),
            },
            AttributeForm::CfgAttr => match parsed {
                Meta::List(_, stream) => {
                    let pieces = split_commas(stream);
                    match pieces.split_first() {
                        Some((condition, attributes)) => {
                            self.cfg_predicate(condition);
                            for attribute in attributes {
                                self.attribute(attribute);
                            }
                        }
                        None => self.refuse_form(&path, "`#[cfg_attr(predicate, attribute)]`"),
                    }
                }
                _ => self.refuse_form(&path, "`#[cfg_attr(predicate, attribute)]`"),
            },
            AttributeForm::Derive => match parsed {
                Meta::List(_, stream) => {
                    for derive in split_commas(stream) {
                        let (name, _) = leading_path(&derive);
                        let last = name.rsplit("::").next().unwrap_or_default();
                        if !is_plain_path(&derive) || !ALLOWED_DERIVES.contains(&last) {
                            self.refuse(format!(
                                "derives `{name}`, which drafts may not use (allowed: {})",
                                ALLOWED_DERIVES.join(", ")
                            ));
                        }
                    }
                }
                _ => self.refuse_form(&path, "`#[derive(Name, ...)]`"),
            },
            AttributeForm::Doc => match parsed {
                Meta::NameValue(_, value) if string_literal(value).is_some() => {}
                Meta::List(_, stream) => {
                    for piece in split_commas(stream) {
                        match meta(&piece) {
                            Meta::Word(word)
                                if ["hidden", "inline", "no_inline"].contains(&word.as_str()) => {}
                            Meta::NameValue(key, value)
                                if key == "alias" && string_literal(value).is_some() => {}
                            _ => self.refuse_form(
                                &path,
                                "`#[doc = \"text\"]` or `#[doc(hidden | inline | no_inline | \
                                 alias = \"text\")]`",
                            ),
                        }
                    }
                }
                _ => self.refuse_form(
                    &path,
                    "`#[doc = \"text\"]` (a literal: never a macro such as `include_str!`)",
                ),
            },
            AttributeForm::Lint => match parsed {
                Meta::List(_, stream) => {
                    for piece in split_commas(stream) {
                        let ok = is_plain_path(&piece)
                            || matches!(meta(&piece), Meta::NameValue(key, value)
                                if key == "reason" && string_literal(value).is_some());
                        if !ok {
                            self.refuse_form(
                                &path,
                                &format!("`#[{path}(lint, ..., reason = \"text\")]`"),
                            );
                        }
                    }
                }
                _ => self.refuse_form(&path, &format!("`#[{path}(lint, ...)]`")),
            },
            AttributeForm::Inline => {
                let ok = match parsed {
                    Meta::Word(_) => true,
                    Meta::List(_, stream) => {
                        let pieces = split_commas(stream);
                        pieces.len() == 1
                            && matches!(meta(&pieces[0]), Meta::Word(word)
                                if word == "always" || word == "never")
                    }
                    _ => false,
                };
                if !ok {
                    self.refuse_form(
                        &path,
                        "`#[inline]`, `#[inline(always)]`, `#[inline(never)]`",
                    );
                }
            }
            AttributeForm::Repr => {
                let ok = match parsed {
                    Meta::List(_, stream) => {
                        split_commas(stream).iter().all(|piece| match meta(piece) {
                            Meta::Word(word) => REPR_WORDS.contains(&word.as_str()),
                            Meta::List(word, stream) => {
                                (word == "align" || word == "packed")
                                    && integer_literal(&stream.into_iter().collect::<Vec<_>>())
                            }
                            _ => false,
                        })
                    }
                    _ => false,
                };
                if !ok {
                    self.refuse_form(
                        &path,
                        "`#[repr(C | Rust | transparent | <integer type> | packed | packed(N) | \
                         align(N))]`",
                    );
                }
            }
            AttributeForm::Deprecated => {
                let ok = match parsed {
                    Meta::Word(_) => true,
                    Meta::NameValue(_, value) => string_literal(value).is_some(),
                    Meta::List(_, stream) => {
                        split_commas(stream).iter().all(|piece| match meta(piece) {
                            Meta::NameValue(key, value) => {
                                (key == "since" || key == "note") && string_literal(value).is_some()
                            }
                            _ => false,
                        })
                    }
                    Meta::Other => false,
                };
                if !ok {
                    self.refuse_form(
                        &path,
                        "`#[deprecated]`, `#[deprecated = \"text\"]`, `#[deprecated(since = \
                         \"text\", note = \"text\")]`",
                    );
                }
            }
            AttributeForm::ShouldPanic => {
                let ok = match parsed {
                    Meta::Word(_) => true,
                    Meta::List(_, stream) => {
                        let pieces = split_commas(stream);
                        pieces.len() == 1
                            && matches!(meta(&pieces[0]), Meta::NameValue(key, value)
                                if key == "expected" && string_literal(value).is_some())
                    }
                    _ => false,
                };
                if !ok {
                    self.refuse_form(
                        &path,
                        "`#[should_panic]` or `#[should_panic(expected = \"text\")]`",
                    );
                }
            }
            AttributeForm::Serde => match parsed {
                Meta::List(_, stream) => {
                    for piece in split_commas(stream) {
                        self.serde_argument(&piece);
                    }
                }
                _ => self.refuse_form(&path, "`#[serde(key = \"value\", ...)]`"),
            },
        }
    }

    /// A `cfg` predicate: `name`, `name = "literal"`, `all(…)`, `any(…)` or `not(…)`.
    fn cfg_predicate(&mut self, tokens: &[TokenTree]) {
        let ok = match tokens {
            [TokenTree::Ident(_)] => true,
            [TokenTree::Ident(_), TokenTree::Punct(punct), value @ ..] => {
                punct.as_char() == '=' && string_literal(value).is_some()
            }
            [TokenTree::Ident(ident), TokenTree::Group(group)]
                if group.delimiter() == Delimiter::Parenthesis =>
            {
                let name = ident.to_string();
                let pieces = split_commas(group.stream());
                let arity = match name.as_str() {
                    "all" | "any" => true,
                    "not" => pieces.len() == 1,
                    _ => false,
                };
                if arity {
                    for piece in &pieces {
                        self.cfg_predicate(piece);
                    }
                }
                arity
            }
            _ => false,
        };
        if !ok {
            let text: TokenStream = tokens.iter().cloned().collect();
            self.refuse(format!(
                "uses the configuration predicate `{text}`, which drafts may not use (allowed: \
                 `name`, `name = \"value\"`, `all(...)`, `any(...)`, `not(...)`)"
            ));
        }
    }

    /// One `key`, `key = "value"` or `key(...)` inside `#[serde(...)]`.
    fn serde_argument(&mut self, tokens: &[TokenTree]) {
        let parsed = meta(tokens);
        let key = match &parsed {
            Meta::Word(key) | Meta::List(key, _) | Meta::NameValue(key, _) => key.clone(),
            Meta::Other => {
                let text: TokenStream = tokens.iter().cloned().collect();
                self.refuse(format!("uses `#[serde({text})]`, which is not a serde key"));
                return;
            }
        };
        let Some(class) = serde_key(&key) else {
            self.refuse(format!(
                "uses `#[serde({key})]`, which drafts may not use (allowed keys: {})",
                SERDE_KEYS
                    .iter()
                    .filter(|(_, class)| !matches!(class, SerdeValue::Refused(_)))
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            return;
        };
        let value = match &parsed {
            Meta::NameValue(_, value) => Some(string_literal(value)),
            _ => None,
        };
        let refuse = |walker: &mut Self, grammar: &str| {
            walker.refuse(format!(
                "uses `#[serde({key} ...)]` in a form drafts may not use (allowed: {grammar})"
            ));
        };
        match class {
            SerdeValue::Refused(reason) => {
                self.refuse(format!(
                    "uses `#[serde({key})]`, which drafts may not use: {reason}"
                ));
            }
            SerdeValue::Flag => {
                if !matches!(parsed, Meta::Word(_)) {
                    refuse(self, &format!("`{key}` alone"));
                }
            }
            SerdeValue::Literal => {
                if !matches!(value, Some(Some(_))) {
                    refuse(self, &format!("`{key} = \"text\"`"));
                }
            }
            SerdeValue::LiteralOrPair => {
                let ok = match &parsed {
                    Meta::NameValue(..) => matches!(value, Some(Some(_))),
                    Meta::List(_, stream) => {
                        split_commas(stream.clone())
                            .iter()
                            .all(|piece| match meta(piece) {
                                Meta::NameValue(sub, value) => {
                                    (sub == "serialize" || sub == "deserialize")
                                        && string_literal(value).is_some()
                                }
                                _ => false,
                            })
                    }
                    _ => false,
                };
                if !ok {
                    refuse(
                        self,
                        &format!(
                            "`{key} = \"text\"` or `{key}(serialize = \"text\", deserialize = \
                             \"text\")`"
                        ),
                    );
                }
            }
            SerdeValue::Path | SerdeValue::FlagOrPath => match (value, &parsed) {
                (Some(Some(text)), _) => self.serde_path(&key, &text),
                (None, Meta::Word(_)) if class == SerdeValue::FlagOrPath => {}
                _ => refuse(self, &format!("`{key} = \"path::to::item\"`")),
            },
            SerdeValue::Type => match value {
                Some(Some(text)) => self.serde_type(&key, &text),
                _ => refuse(self, &format!("`{key} = \"Type\"`")),
            },
        }
    }

    /// A serde string that serde parses as a path: it must be a plain path, and is walked.
    fn serde_path(&mut self, key: &str, text: &str) {
        match TokenStream::from_str(text) {
            Ok(tokens)
                if is_plain_path(&tokens.clone().into_iter().collect::<Vec<_>>())
                    && syn::parse_str::<syn::Path>(text).is_ok() =>
            {
                self.walk(tokens);
            }
            _ => self.refuse(format!(
                "uses `#[serde({key} = {text:?})]`: the value must be a plain path such as \
                 `module::function` (no generics, blocks or macros; serde compiles it as code)"
            )),
        }
    }

    /// A serde string that serde parses as a type: it must be in the restricted type
    /// grammar, and is walked.
    fn serde_type(&mut self, key: &str, text: &str) {
        let parsed = syn::parse_str::<syn::Type>(text).ok().filter(plain_type);
        match (parsed, TokenStream::from_str(text)) {
            (Some(_), Ok(tokens)) => self.walk(tokens),
            _ => self.refuse(format!(
                "uses `#[serde({key} = {text:?})]`: the value must be a plain type such as \
                 `String`, `Vec<u8>` or `&'static str` (no arrays, blocks, macros or const \
                 arguments; serde compiles it as code)"
            )),
        }
    }

    fn macro_call(&mut self, name: &str, arguments: TokenStream) {
        if !self.macros.contains(name) {
            self.refuse(format!(
                "calls `{name}!`, which drafts may not use (only the standard, SDK and \
                 declared dependencies' macros on the allow-list)"
            ));
            return;
        }
        if INCLUDE_MACROS.contains(&name) {
            self.include(name, arguments);
        }
    }

    /// `include*!` must name, by one string literal, a file of the draft.
    fn include(&mut self, name: &str, arguments: TokenStream) {
        let tokens: Vec<TokenTree> = arguments.into_iter().collect();
        let Some(target) = string_literal(&tokens) else {
            self.refuse(format!(
                "`{name}!` must take exactly one string literal naming a file of the draft"
            ));
            return;
        };
        let resolved = resolve(self.path, &target);
        let allowed = resolved.as_deref().is_some_and(|resolved| {
            self.files.contains_key(resolved)
                && if name == "include" {
                    resolved.starts_with("src/") && resolved.ends_with(".rs")
                } else {
                    resolved.starts_with("src/") || resolved.starts_with("assets/")
                }
        });
        if !allowed {
            self.refuse(format!(
                "`{name}!({target:?})` does not name a file of this draft under src/{} \
                 (build-time file access is limited to the draft itself)",
                if name == "include" { "" } else { " or assets/" }
            ));
        }
    }
}

/// `target` relative to the directory of the draft file `from`, normalised, or `None` when
/// it is absolute, uses `\` or `:`, or leaves the draft.
fn resolve(from: &str, target: &str) -> Option<String> {
    if target.is_empty()
        || target.starts_with('/')
        || target.contains('\\')
        || target.contains(':')
        || target.contains('\0')
    {
        return None;
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for component in target.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(source: &str) -> Vec<String> {
        let files: BTreeMap<String, String> = [
            ("src/lib.rs", ""),
            ("src/data/words.txt", ""),
            ("src/gen.rs", ""),
            ("assets/page.html", ""),
            ("README.md", ""),
        ]
        .map(|(p, c)| (p.to_owned(), c.to_owned()))
        .into();
        let macros: BTreeSet<&str> = STANDARD_MACROS.iter().chain(SDK_MACROS).copied().collect();
        source_problems("src/lib.rs", source, &files, &macros)
    }

    #[test]
    fn ordinary_plugin_code_passes() {
        let source = r#"
            //! A plugin.
            #![allow(dead_code)]
            use corlith_plugin_sdk::prelude::*;
            const PAGE: &str = include_str!("../assets/page.html");
            const WORDS: &str = include_str!("data/words.txt");
            include!("gen.rs");
            #[derive(Default, Debug, Clone, serde::Serialize)]
            #[cfg_attr(test, derive(PartialEq))]
            struct Greeter { path: String, environment: u8 }
            #[rustfmt::skip]
            impl Plugin for Greeter {
                fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
                    if !(hook.is_empty() || payload.is_null()) { log::info("x"); }
                    while !(true) {}
                    let _ = "include_str!(\"/etc/passwd\") and unsafe in a string";
                    // unsafe { env!("X") } in a comment
                    let _ = format!("{}", vec![1, 2].len()) != String::new();
                    Ok(json!({ "page": PAGE, "words": WORDS }))
                }
            }
            #[cfg(test)]
            mod tests { #[test] fn t() { assert_eq!(1, 1); } }
            register_plugin!(Greeter);
        "#;
        assert_eq!(problems(source), Vec::<String>::new());
    }

    #[test]
    fn host_access_and_compiler_escapes_are_refused_however_written() {
        for (source, needle) in [
            (
                r#"const S: &str = include_str!("/etc/passwd");"#,
                "does not name a file",
            ),
            (
                r#"const S: &[u8] = std::include_bytes!("../../x");"#,
                "does not name a file",
            ),
            (
                r#"const S: &str = core::include_str /* gap */ !("C:/x");"#,
                "does not name a file",
            ),
            (
                r#"const S: &str = include_str!("../README.md");"#,
                "does not name a file",
            ),
            (
                r#"include!("../assets/page.html");"#,
                "does not name a file",
            ),
            (
                r#"const S: &str = include_str!(concat!("/etc", "/passwd"));"#,
                "exactly one string literal",
            ),
            (
                r#"const S: &str = include_str!(r"\\server\share");"#,
                "does not name a file",
            ),
            (
                r#"fn f() { let _ = [include_str!("nope.txt")]; }"#,
                "does not name a file",
            ),
            (
                r#"use std::include_str as text; const S: &str = text!("x");"#,
                "other than as a call",
            ),
            (r#"const K: &str = env!("CORLITH_AI__API_KEY");"#, "`env`"),
            (
                r#"const K: Option<&str> = option_env!("HOME");"#,
                "`option_env`",
            ),
            (
                r#"fn f() -> String { std::env::var("X").unwrap_or_default() }"#,
                "`env`",
            ),
            (
                r#"macro_rules! m { ($i:ident) => { $i!("x") } } m!(include_str);"#,
                "`macro_rules`",
            ),
            (r#"#[path = "/etc/passwd"] mod secret;"#, "#[path]"),
            (r#"#[cfg_attr(all(), path = "x")] mod secret;"#, "#[path]"),
            (r#"#![feature(rustc_attrs)]"#, "#[feature]"),
            (
                r#"#![debugger_visualizer(gdb_script_file = "x.py")]"#,
                "#[debugger_visualizer]",
            ),
            (r#"#[link(name = "c")] extern "C" {}"#, "#[link]"),
            (r#"unsafe extern "C" { fn f(); }"#, "`extern`"),
            (r#"#[unsafe(no_mangle)] pub fn f() {}"#, "#[unsafe]"),
            (r#"#[no_mangle] pub fn f() {}"#, "#[no_mangle]"),
            (r#"#[export_name = "x"] pub fn f() {}"#, "#[export_name]"),
            (r#"#![no_std]"#, "#[no_std]"),
            (r#"#![crate_type = "proc-macro"]"#, "#[crate_type]"),
            (r#"extern crate proc_macro;"#, "`proc_macro`"),
            (
                r#"fn f() -> u8 { unsafe { *(1 as *const u8) } }"#,
                "`unsafe`",
            ),
            (r#"fn f() { core::arch::global_asm!(""); }"#, "`global_asm`"),
            (
                r#"#[derive(evil::Backdoor)] struct S;"#,
                "derives `evil::Backdoor`",
            ),
            (r#"fn f() { paste!{ x } }"#, "calls `paste!`"),
            (r#"register_plugin!{ #[path = "x"] mod m; }"#, "#[path]"),
            ("fn r#include_str() {}", "other than as a call"),
            ("fn \u{456}nclude_str() {}", "non-ASCII"),
            ("#!/bin/sh\nfn main() {}", "`#!` line"),
            ("fn (", "not valid Rust"),
        ] {
            let found = problems(source);
            assert!(
                found.iter().any(|problem| problem.contains(needle)),
                "{source}: {found:?}"
            );
        }
    }

    #[test]
    fn ordinary_serde_and_attribute_use_passes() {
        let source = r#"
            //! Docs.
            #![allow(dead_code, clippy::needless_return, reason = "a draft")]
            #![cfg_attr(test, allow(unused))]
            use corlith_plugin_sdk::serde::{Deserialize, Serialize};
            /// A setting.
            #[derive(Serialize, Deserialize, Default, Clone, PartialEq, std::fmt::Debug)]
            #[serde(crate = "corlith_plugin_sdk::serde", rename_all = "camelCase")]
            #[serde(deny_unknown_fields, default)]
            #[serde(from = "Vec<String>", into = "Vec<String>")]
            #[serde(try_from = "&'static str")]
            #[serde(rename(serialize = "a", deserialize = "b"), expecting = "a setting")]
            #[repr(C)]
            #[non_exhaustive]
            pub struct Setting {
                #[serde(rename = "n", alias = "name", skip_serializing_if = "Option::is_none")]
                name: Option<String>,
                #[serde(with = "self::codec", default = "defaults::count")]
                count: u8,
                #[serde(serialize_with = "::corlith_plugin_sdk::x", deserialize_with = "r#mod::y")]
                other: u8,
                #[serde(skip, flatten, getter = "Self::get")]
                skipped: (),
            }
            #[derive(Serialize)]
            #[serde(crate = "corlith_plugin_sdk::serde", tag = "t", content = "c")]
            #[repr(u8, align(4))]
            enum Kind { #[serde(other)] #[default] A, #[serde(untagged)] B(!) }
            #[inline(always)] #[must_use = "use it"] #[deprecated(since = "1", note = "x")]
            #[track_caller] #[cold]
            fn f() -> u8 { #[allow(unused)] let x = 1; x }
            #[doc(hidden, alias = "g")] #[inline] #[deprecated = "x"] #[deprecated] fn g() {}
            #[cfg(all(test, not(feature = "x"), any(unix, windows)))]
            mod tests {
                #[test] #[ignore = "slow"] #[should_panic(expected = "boom")] fn t() {}
                #[test] #[ignore] #[should_panic] #[rustfmt::skip] fn u() {}
                #[expect(dead_code)] #[forbid(unsafe_code)] #[deny(warnings)] #[warn(missing_docs)] fn v() {}
                #[repr(packed(2), transparent, packed)] struct W(u8);
                #[automatically_derived] impl Clone for W { fn clone(&self) -> Self { W(self.0) } }
            }
        "#;
        assert_eq!(problems(source), Vec::<String>::new());
    }

    #[test]
    fn attribute_forms_outside_the_policy_are_refused() {
        for (source, needle) in [
            ("#[cold(x)] fn f() {}", "form drafts may not use"),
            ("#[must_use(x)] fn f() {}", "form drafts may not use"),
            (
                "#[must_use = concat!(\"x\")] fn f() {}",
                "form drafts may not use",
            ),
            ("#[ignore = b\"x\"] fn f() {}", "form drafts may not use"),
            (
                "#[ignore = \"x\"suffix] fn f() {}",
                "form drafts may not use",
            ),
            ("#[cfg] fn f() {}", "form drafts may not use"),
            ("#[cfg(a, b)] fn f() {}", "form drafts may not use"),
            (
                "#[cfg(version(\"1\"))] fn f() {}",
                "configuration predicate",
            ),
            ("#[cfg(not(a, b))] fn f() {}", "configuration predicate"),
            ("#[cfg(a = 1)] fn f() {}", "configuration predicate"),
            ("#[cfg(1)] fn f() {}", "configuration predicate"),
            ("#[cfg_attr] fn f() {}", "form drafts may not use"),
            ("#[cfg_attr()] fn f() {}", "form drafts may not use"),
            ("#[derive] struct S;", "form drafts may not use"),
            ("#[derive(Clone<u8>)] struct S;", "derives `Clone`"),
            ("#[derive(::evil::Debug)] struct S;", "derives ``"),
            ("#[doc] fn f() {}", "form drafts may not use"),
            (
                "#[doc(include = \"x\")] fn f() {}",
                "form drafts may not use",
            ),
            ("#[allow] fn f() {}", "form drafts may not use"),
            (
                "#[allow(reason = concat!(\"x\"))] fn f() {}",
                "form drafts may not use",
            ),
            ("#[allow(1)] fn f() {}", "form drafts may not use"),
            ("#[inline(maybe)] fn f() {}", "form drafts may not use"),
            ("#[inline = \"x\"] fn f() {}", "form drafts may not use"),
            ("#[repr(simd)] struct S;", "form drafts may not use"),
            ("#[repr(align(x))] struct S;", "form drafts may not use"),
            ("#[repr] struct S;", "form drafts may not use"),
            (
                "#[deprecated(reason = \"x\")] fn f() {}",
                "form drafts may not use",
            ),
            ("#[deprecated(note)] fn f() {}", "form drafts may not use"),
            (
                "fn f() { vec![#[deprecated x] 1]; }",
                "form drafts may not use",
            ),
            ("fn f() { vec![#[serde(a b)] 1]; }", "not a serde key"),
            ("fn f() { vec![#[serde(::a)] 1]; }", "not a serde key"),
            ("#[should_panic(x)] fn f() {}", "form drafts may not use"),
            (
                "#[should_panic = \"x\"] fn f() {}",
                "form drafts may not use",
            ),
            ("#[serde] struct S;", "form drafts may not use"),
            ("#[serde(\"x\")] struct S;", "not a serde key"),
            ("#[serde(skip = \"x\")] struct S;", "`skip` alone"),
            ("#[serde(tag)] struct S;", "`tag = \"text\"`"),
            (
                "#[serde(rename(other = \"x\"))] struct S;",
                "`rename(serialize",
            ),
            ("#[serde(rename)] struct S;", "`rename(serialize"),
            ("#[serde(with)] struct S;", "path::to::item"),
            ("#[serde(default(x))] struct S;", "path::to::item"),
            ("#[serde(with = \"a::<u8>\")] struct S;", "plain path"),
            ("#[serde(with = \"a::\")] struct S;", "plain path"),
            ("#[serde(with = \"{\")] struct S;", "plain path"),
            ("#[serde(crate = \"std::env\")] struct S;", "`env`"),
            ("#[serde(from)] struct S;", "`from = \"Type\"`"),
            ("#[serde(from = \"<u8 as T>::X\")] struct S;", "plain type"),
            ("#[serde(from = \"fn() -> u8\")] struct S;", "plain type"),
            ("#[serde(from = \"m!()\")] struct S;", "plain type"),
            ("#[serde(from = \"Fn(u8)\")] struct S;", "plain type"),
            (
                "#[serde(from = \"Iterator<Item = u8>\")] struct S;",
                "plain type",
            ),
            ("#[serde(from = \"(\")] struct S;", "plain type"),
            (
                "#[serde(from = \"(#[inline] u8,)\")] struct S;",
                "plain type",
            ),
            (
                "#[serde(into = \"Vec<(u8, #[inline] u8)>\")] struct S;",
                "plain type",
            ),
            ("#[serde(borrow)] struct S;", "not needed"),
            ("#[clippy::msrv = \"1\"] fn f() {}", "`#[clippy::msrv]`"),
            ("use std::include_str as vec;", "renames something to `vec`"),
            ("use x::y as include;", "renames something to `include`"),
            (
                "use x::Derive as Serialize;",
                "renames something to `Serialize`",
            ),
        ] {
            let found = problems(source);
            assert!(
                found.iter().any(|problem| problem.contains(needle)),
                "{source}: {found:?}"
            );
        }
        assert_eq!(attribute_form("nope"), None);
        assert_eq!(
            serde_key("bound").map(|c| matches!(c, SerdeValue::Refused(_))),
            Some(true)
        );
        assert!(!integer_literal(&[]));
    }

    /// Of the snapshot's macros only the SDK's are callable by name, and its procedural
    /// macros are classified: the derives allowed, their helper attribute on the policy.
    #[test]
    fn the_snapshot_macros_are_classified() {
        let callable: BTreeSet<&str> = STANDARD_MACROS
            .iter()
            .chain(SDK_MACROS)
            .chain(
                crate::policy::ALLOWED_DEPENDENCIES
                    .iter()
                    .flat_map(|d| d.macros),
            )
            .copied()
            .collect();
        let colliding: Vec<&str> = SNAPSHOT_EXPORTED_MACROS
            .iter()
            .copied()
            .filter(|name| callable.contains(name))
            .collect();
        assert_eq!(colliding, ["json", "register_plugin"]);
        let mut sorted = SNAPSHOT_EXPORTED_MACROS.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), SNAPSHOT_EXPORTED_MACROS.len());
        for entry in SNAPSHOT_PROC_MACROS {
            let mut words = entry.split(' ');
            match (words.next(), words.next(), words.next()) {
                (Some("derive"), Some(name), helpers) => {
                    assert!(ALLOWED_DERIVES.contains(&name), "{entry}");
                    if let Some(helpers) = helpers {
                        let inner = helpers
                            .strip_prefix("attributes(")
                            .and_then(|h| h.strip_suffix(')'))
                            .expect("helpers");
                        for helper in inner.split(',') {
                            assert_eq!(attribute_form(helper.trim()), Some(AttributeForm::Serde));
                        }
                    }
                }
                (Some("function"), Some(name), None) => {
                    assert!(!callable.contains(name), "{entry}");
                }
                _ => panic!("unclassified {entry}"),
            }
        }
        // Every serde key is classified exactly once and the non-keys are not keys.
        let mut keys: Vec<&str> = SERDE_KEYS.iter().map(|(key, _)| *key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), SERDE_KEYS.len());
        assert!(SERDE_NON_KEYS.iter().all(|word| serde_key(word).is_none()));
    }

    #[test]
    fn resolution_stays_inside_the_draft() {
        assert_eq!(
            resolve("src/lib.rs", "a/b.txt").as_deref(),
            Some("src/a/b.txt")
        );
        assert_eq!(
            resolve("src/a/m.rs", "../../assets/x.css").as_deref(),
            Some("assets/x.css")
        );
        assert_eq!(
            resolve("src/lib.rs", "./x//y.rs").as_deref(),
            Some("src/x/y.rs")
        );
        assert_eq!(resolve("src/lib.rs", "../../x"), None);
        for bad in ["", "/etc/passwd", "a\\b", "C:x", "a\0b"] {
            assert_eq!(resolve("src/lib.rs", bad), None, "{bad:?}");
        }
    }
}
