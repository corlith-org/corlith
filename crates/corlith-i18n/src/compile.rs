//! The browser's catalogue: the checked Fluent entries of one language and scope, compiled
//! to a compact JSON form that `frontend/src/lib/messages.ts` formats (and the render
//! service, with the same code, so the server's markup and the browser's agree).
//!
//! ```text
//! catalogue := { "lang": code, "rtl": bool, "m": { id: pattern, "id.attr": pattern, "-term": pattern } }
//! pattern   := "text" | [ "text" | expr, … ]
//! expr      := { "v": name }                                  a variable
//!            | { "s": "text" } | { "n": number }              literals
//!            | { "m": id, "a"?: attribute }                    a message
//!            | { "t": "-id", "a"?: attribute, "x"?: { name: expr } }   a term
//!            | { "f": "NUMBER" | "DATETIME", "p": [expr], "o"?: { name: literal } }
//!            | { "sel": expr, "k": [[key, pattern], …], "d": default index }
//! key       := "category" | number
//! ```
//!
//! Only checked resources are compiled, so every pattern is bounded and acyclic; the browser
//! enforces a placeable budget of its own as well.

use std::collections::BTreeMap;

use fluent_bundle::FluentResource;
use fluent_syntax::ast;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::catalogue::Scope;

/// One compiled catalogue and the digest naming it (its address is content-addressed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCatalogue {
    /// The serialised catalogue.
    pub json: String,
    /// The first 16 hexadecimal digits of the SHA-256 of [`json`](Self::json).
    pub hash: String,
}

/// What every message is called that only the Page Designer shows.
pub const DESIGNER_PREFIX: &str = "admin-design-";

/// The beginnings of the ids of messages only some pages of the administration show. Its other
/// pages are sent their catalogue without them, so none of those may name one
/// (`frontend/src/i18n.test.ts`); which pages get the whole is the server's to say
/// (`corlith-kernel`'s `language::interface`).
pub const ADMIN_PAGE_PREFIXES: &[&str] = &[
    DESIGNER_PREFIX,
    "admin-content-share-",
    "admin-listings-groups-",
    "admin-renditions-",
    "auth-previews-",
    "auth-security-",
    "auth-sessions-",
];

/// The same for the site's public and sign-in pages: the page of an account's sign-in security.
pub const PUBLIC_PAGE_PREFIXES: &[&str] = &[
    "auth-previews-",
    "auth-second-step-",
    "auth-security-",
    "auth-sessions-",
];

impl ClientCatalogue {
    fn new(language: &Value, rtl: &Value, messages: &impl serde::Serialize) -> Self {
        let json = json!({ "lang": language, "rtl": rtl, "m": messages }).to_string();
        let hash = hex::encode(Sha256::digest(json.as_bytes()))[..16].to_owned();
        Self { json, hash }
    }

    /// This catalogue without the messages whose ids begin with one of `prefixes`.
    #[must_use]
    pub fn without(&self, prefixes: &[&str]) -> Self {
        let whole: Value = serde_json::from_str(&self.json).unwrap_or_default();
        let kept: BTreeMap<&String, &Value> = whole["m"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| !prefixes.iter().any(|prefix| id.starts_with(prefix)))
            .collect();
        Self::new(&whole["lang"], &whole["rtl"], &kept)
    }
}

fn literal(value: &str) -> String {
    fluent_syntax::unicode::unescape_unicode_to_string(value).into_owned()
}

fn number(value: &str) -> Value {
    value
        .parse::<f64>()
        .ok()
        .and_then(serde_json::Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

fn pattern(pattern: &ast::Pattern<&str>) -> Value {
    let mut parts: Vec<Value> = Vec::new();
    let push_text = |parts: &mut Vec<Value>, text: &str| match parts.last_mut() {
        Some(Value::String(last)) => last.push_str(text),
        _ => parts.push(Value::String(text.to_owned())),
    };
    for element in &pattern.elements {
        match element {
            ast::PatternElement::TextElement { value } => push_text(&mut parts, value),
            ast::PatternElement::Placeable { expression } => match expression {
                ast::Expression::Inline(ast::InlineExpression::StringLiteral { value }) => {
                    push_text(&mut parts, &literal(value));
                }
                expression => parts.push(expr(expression)),
            },
        }
    }
    match parts.as_slice() {
        [] => Value::String(String::new()),
        [Value::String(text)] => Value::String(text.clone()),
        _ => Value::Array(parts),
    }
}

fn expr(expression: &ast::Expression<&str>) -> Value {
    match expression {
        ast::Expression::Inline(inline) => inline_expr(inline),
        ast::Expression::Select { selector, variants } => {
            let default = variants
                .iter()
                .position(|variant| variant.default)
                .unwrap_or(0);
            let keys: Vec<Value> = variants
                .iter()
                .map(|variant| {
                    let key = match &variant.key {
                        ast::VariantKey::Identifier { name } => Value::String((*name).to_owned()),
                        ast::VariantKey::NumberLiteral { value } => number(value),
                    };
                    json!([key, pattern(&variant.value)])
                })
                .collect();
            json!({ "sel": inline_expr(selector), "k": keys, "d": default })
        }
    }
}

fn named(arguments: &[ast::NamedArgument<&str>]) -> Map<String, Value> {
    arguments
        .iter()
        .map(|argument| (argument.name.name.to_owned(), inline_expr(&argument.value)))
        .collect()
}

fn inline_expr(inline: &ast::InlineExpression<&str>) -> Value {
    match inline {
        ast::InlineExpression::StringLiteral { value } => json!({ "s": literal(value) }),
        ast::InlineExpression::NumberLiteral { value } => json!({ "n": number(value) }),
        ast::InlineExpression::VariableReference { id } => json!({ "v": id.name }),
        ast::InlineExpression::MessageReference { id, attribute } => {
            let mut reference = json!({ "m": id.name });
            if let Some(attribute) = attribute {
                reference["a"] = json!(attribute.name);
            }
            reference
        }
        ast::InlineExpression::TermReference {
            id,
            attribute,
            arguments,
        } => {
            let mut reference = json!({ "t": format!("-{}", id.name) });
            if let Some(attribute) = attribute {
                reference["a"] = json!(attribute.name);
            }
            if let Some(arguments) = arguments
                && !arguments.named.is_empty()
            {
                reference["x"] = Value::Object(named(&arguments.named));
            }
            reference
        }
        ast::InlineExpression::FunctionReference { id, arguments } => {
            let mut call = json!({
                "f": id.name,
                "p": arguments.positional.iter().map(inline_expr).collect::<Vec<_>>(),
            });
            if !arguments.named.is_empty() {
                call["o"] = Value::Object(named(&arguments.named));
            }
            call
        }
        ast::InlineExpression::Placeable { expression } => expr(expression),
    }
}

/// Every entry of `resource`, compiled, keyed as the browser looks them up.
fn entries(resource: &FluentResource, into: &mut BTreeMap<String, Value>) {
    for entry in resource.entries() {
        let (id, value, attributes) = match entry {
            ast::Entry::Message(message) => (
                message.id.name.to_owned(),
                message.value.as_ref(),
                &message.attributes,
            ),
            ast::Entry::Term(term) => (
                format!("-{}", term.id.name),
                Some(&term.value),
                &term.attributes,
            ),
            _ => continue,
        };
        // A replacing entry replaces the whole message, attributes included.
        let prefix = format!("{id}.");
        into.retain(|key, _| !key.starts_with(&prefix));
        match value {
            Some(value) => {
                into.insert(id.clone(), pattern(value));
            }
            None => {
                into.remove(&id);
            }
        }
        for attribute in attributes {
            into.insert(
                format!("{id}.{}", attribute.id.name),
                pattern(&attribute.value),
            );
        }
    }
}

/// The browser's catalogue of `language` for `client` (public or admin): the entries of
/// `layers` (in order, later replacing earlier) whose scope the client's sees.
pub fn compile(
    language: &str,
    rtl: bool,
    layers: &[(Scope, &FluentResource)],
    client: Scope,
) -> ClientCatalogue {
    let mut messages = BTreeMap::new();
    for (scope, resource) in layers {
        if *scope != Scope::Server && client.sees(*scope) {
            entries(resource, &mut messages);
        }
    }
    ClientCatalogue::new(&json!(language), &json!(rtl), &messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(source: &str) -> FluentResource {
        FluentResource::try_new(source.to_owned()).expect("parses")
    }

    #[test]
    fn patterns_compile_to_the_documented_form() {
        let source = resource(concat!(
            "-brand = Corlith\n    .short = C\n",
            "short = { -brand.short ->\n   *[C] C\n}\n",
            "plain = Just text\n",
            "joined = A { \"{\" } brace\n",
            "hello = Hello, { $name }! { -brand } { -brand(case: \"x\") } { other.attr }\n",
            "other = O\n    .attr = Attr\n",
            "count = { $n ->\n    [0] none\n    [one] one\n   *[other] { NUMBER($n, minimumFractionDigits: 2) }\n}\n",
            "nested = { { $x } }\n",
            "lit = { 5 }\n",
            "only-attr =\n    .label = Label\n",
        ));
        let catalogue = compile("en", false, &[(Scope::Public, &source)], Scope::Public);
        let value: Value = serde_json::from_str(&catalogue.json).expect("json");
        let m = &value["m"];
        assert_eq!(value["lang"], "en");
        assert_eq!(value["rtl"], false);
        assert_eq!(m["plain"], "Just text");
        assert_eq!(m["joined"], "A { brace");
        assert_eq!(
            m["hello"],
            json!(["Hello, ", {"v": "name"}, "! ", {"t": "-brand"}, " ", {"t": "-brand", "x": {"case": {"s": "x"}}}, " ", {"m": "other", "a": "attr"}])
        );
        assert_eq!(m["-brand"], "Corlith");
        assert_eq!(m["-brand.short"], "C");
        assert_eq!(
            m["short"],
            json!([{"sel": {"t": "-brand", "a": "short"}, "k": [["C", "C"]], "d": 0}])
        );
        assert_eq!(m["other.attr"], "Attr");
        assert_eq!(
            m["count"],
            json!([{"sel": {"v": "n"}, "k": [[0.0, "none"], ["one", "one"], ["other", [{"f": "NUMBER", "p": [{"v": "n"}], "o": {"minimumFractionDigits": {"n": 2.0}}}]]], "d": 2}])
        );
        assert_eq!(m["nested"], json!([{"v": "x"}]));
        assert_eq!(m["lit"], json!([{"n": 5.0}]));
        assert!(m.get("only-attr").is_none());
        assert_eq!(m["only-attr.label"], "Label");
        assert_eq!(catalogue.hash.len(), 16);
    }

    #[test]
    fn scopes_and_layers_decide_what_is_sent() {
        let public = resource("a = Public A\nshared = Old\n    .title = Old title\n");
        let admin = resource("b = Admin B\n");
        let server = resource("c = Server C\n");
        let replacing = resource("shared = New\n");
        let layers = [
            (Scope::Public, &public),
            (Scope::Admin, &admin),
            (Scope::Server, &server),
            (Scope::Public, &replacing),
        ];
        let public_catalogue = compile("fr", false, &layers, Scope::Public);
        let value: Value = serde_json::from_str(&public_catalogue.json).expect("json");
        assert_eq!(value["m"]["a"], "Public A");
        assert!(value["m"].get("b").is_none());
        assert!(value["m"].get("c").is_none());
        assert_eq!(value["m"]["shared"], "New");
        assert!(
            value["m"].get("shared.title").is_none(),
            "replaced with its attributes"
        );
        let admin_catalogue = compile("fr", false, &layers, Scope::Admin);
        let value: Value = serde_json::from_str(&admin_catalogue.json).expect("json");
        assert_eq!(value["m"]["b"], "Admin B");
        assert!(value["m"].get("c").is_none());
        assert_ne!(public_catalogue.hash, admin_catalogue.hash);
        assert_eq!(
            compile("fr", false, &layers, Scope::Public),
            public_catalogue
        );
    }
}
