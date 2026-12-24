//! `GET /api/v1/openapi.json`: the OpenAPI 3.1 description, generated from
//! [`OPERATIONS`] (paths, parameters, bodies, errors) and the schemas below, which describe
//! the shapes of [`crate::shape`].

use serde_json::{Map, Value, json};

use crate::error::Code;
use crate::operations::{COMMON_PARAMS, OPERATIONS, Operation, errors_of};

fn reference(schema: &str) -> Value {
    json!({ "$ref": format!("#/components/schemas/{schema}") })
}

fn string() -> Value {
    json!({ "type": "string" })
}

fn uuid() -> Value {
    json!({ "type": "string", "format": "uuid" })
}

fn time() -> Value {
    json!({ "type": "string", "format": "date-time" })
}

fn nullable(schema: Value) -> Value {
    json!({ "anyOf": [schema, { "type": "null" }] })
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

fn page_of(item: &str) -> Value {
    object(
        json!({
            "items": { "type": "array", "items": reference(item) },
            "total": { "type": "integer", "minimum": 0 },
            "next_cursor": nullable(string()),
        }),
        &["items", "total", "next_cursor"],
    )
}

/// The component schemas, by name.
pub fn schemas() -> Map<String, Value> {
    let codes: Vec<&str> = Code::ALL.iter().map(|code| code.as_str()).collect();
    let entries = [
        (
            "Error",
            object(
                json!({
                    "error": object(
                        json!({
                            "code": { "type": "string", "enum": codes },
                            "message": string(),
                            "fields": {
                                "type": "object",
                                "additionalProperties": { "type": "array", "items": string() },
                            },
                        }),
                        &["code", "message"],
                    ),
                }),
                &["error"],
            ),
        ),
        (
            "Index",
            object(
                json!({
                    "name": string(),
                    "version": string(),
                    "openapi": string(),
                    "authenticated": { "type": "boolean" },
                }),
                &["name", "version", "openapi", "authenticated"],
            ),
        ),
        (
            "Me",
            object(
                json!({
                    "id": uuid(),
                    "username": string(),
                    // Null for an agent, which is not told its owner's address.
                    "email": nullable(string()),
                    "agent": nullable(object(
                        json!({ "id": uuid(), "name": string() }),
                        &["id", "name"],
                    )),
                    "roles": { "type": "array", "items": string() },
                    "permissions": { "type": "array", "items": string() },
                    "credential": object(
                        json!({
                            "kind": { "type": "string", "enum": ["token", "session"] },
                            "token": nullable(reference("Token")),
                        }),
                        &["kind", "token"],
                    ),
                    "card": nullable(uuid()),
                }),
                &[
                    "id",
                    "username",
                    "email",
                    "agent",
                    "roles",
                    "permissions",
                    "credential",
                    "card",
                ],
            ),
        ),
        (
            "Token",
            object(
                json!({
                    "id": uuid(),
                    "prefix": string(),
                    "name": string(),
                    "owner": object(
                        json!({ "id": uuid(), "username": nullable(string()) }),
                        &["id", "username"],
                    ),
                    "scopes": nullable(json!({ "type": "array", "items": string() })),
                    "created_at": time(),
                    "expires_at": time(),
                    "last_used_at": nullable(time()),
                    "revoked_at": nullable(time()),
                    "agent": nullable(uuid()),
                    "state": { "type": "string", "enum": ["active", "expired", "revoked"] },
                }),
                &[
                    "id",
                    "prefix",
                    "name",
                    "owner",
                    "scopes",
                    "created_at",
                    "expires_at",
                    "last_used_at",
                    "revoked_at",
                    "agent",
                    "state",
                ],
            ),
        ),
        ("TokenPage", page_of("Token")),
        (
            "User",
            object(
                json!({
                    "id": uuid(),
                    "username": string(),
                    "email": nullable(string()),
                    "status": { "type": "string", "enum": ["active", "blocked", "pending"] },
                    "roles": { "type": "array", "items": string() },
                }),
                &["id", "username", "email", "status", "roles"],
            ),
        ),
        ("UserPage", page_of("User")),
        (
            "Card",
            object(
                json!({
                    "id": uuid(),
                    "name": string(),
                    "public": { "type": "boolean" },
                    "url": nullable(string()),
                    "language": { "type": "string", "description": "The language of the card's values shown (its translation's, or the card's own)." },
                    "fields": { "type": "object" },
                }),
                &["id", "name", "public", "url", "language", "fields"],
            ),
        ),
        (
            "Field",
            object(
                json!({
                    "name": string(),
                    "label": string(),
                    "description": string(),
                    "type": string(),
                    "required": { "type": "boolean" },
                    "cardinality": nullable(json!({ "type": "integer", "minimum": 1 })),
                    "settings": { "type": "object" },
                }),
                &[
                    "name",
                    "label",
                    "description",
                    "type",
                    "required",
                    "cardinality",
                    "settings",
                ],
            ),
        ),
        (
            "ContentType",
            object(
                json!({
                    "name": string(),
                    "label": string(),
                    "description": string(),
                    "fields": { "type": "array", "items": reference("Field") },
                }),
                &["name", "label", "description", "fields"],
            ),
        ),
        (
            "ContentTypeList",
            object(
                json!({ "items": { "type": "array", "items": reference("ContentType") } }),
                &["items"],
            ),
        ),
        (
            "SafeHtml",
            object(json!({ "safe_html": string() }), &["safe_html"]),
        ),
        (
            "Run",
            object(
                json!({
                    "text": string(),
                    "marks": { "type": "array", "items": { "type": "string", "enum": ["strong", "emphasis", "code"] } },
                    "link": { "type": "string", "description": "An http(s) URL, a mailto: address or a path of this site." },
                }),
                &["text"],
            ),
        ),
        (
            "Composition",
            object(
                json!({
                    "parts": {
                        "type": "array",
                        "description": "Parts in order, each with `kind` (paragraph, heading, list, quote, code, separator, image, file, embed, table, columns, group), a unique `id` and the keys of its kind; inline text is a list of Run. Never markup. Embedded items the caller may not view are left out unless the caller may edit the item.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "kind": string(),
                                "id": string(),
                                "text": { "type": "array", "items": reference("Run") },
                            },
                            "required": ["kind", "id"],
                        },
                    },
                }),
                &["parts"],
            ),
        ),
        (
            "FormattedTextOut",
            object(
                json!({
                    "format": string(),
                    "rendered": nullable(reference("SafeHtml")),
                    "value": { "type": "string", "description": "The source; only for callers who may edit the item." },
                }),
                &["format", "rendered"],
            ),
        ),
        (
            "Item",
            object(
                json!({
                    "id": uuid(),
                    "type": string(),
                    "revision": uuid(),
                    "editable": { "type": "boolean" },
                    "title": string(),
                    "published": { "type": "boolean" },
                    "owner": nullable(string()),
                    "created_at": time(),
                    "updated_at": time(),
                    "language": { "type": "string", "description": "The language of the version shown: the request's when the caller may view the item's translation into it, else a fallback's, else the item's own." },
                    "languages": { "type": "array", "items": string(), "description": "The languages the caller may read the item in: its own and those of the translations the caller may view." },
                    "translation": {
                        "description": "The translation shown, when the version shown is one: its revision (what `If-Match` of the translation names). `revision` stays the item's.",
                        "anyOf": [
                            { "type": "null" },
                            object(json!({ "language": string(), "revision": uuid() }), &["language", "revision"]),
                        ],
                    },
                    "stage": reference("ItemStage"),
                    "fields": {
                        "type": "object",
                        "description": "Field values by field name, as stored; formatted text as FormattedTextOut (or a list of them); a composition as Composition.",
                        "additionalProperties": {
                            "anyOf": [
                                reference("FormattedTextOut"),
                                reference("Composition"),
                                { "type": "array", "items": reference("FormattedTextOut") },
                                {},
                            ],
                        },
                    },
                }),
                &[
                    "id",
                    "type",
                    "revision",
                    "editable",
                    "language",
                    "languages",
                    "translation",
                ],
            ),
        ),
        (
            "TranslationSummary",
            object(
                json!({
                    "language": string(),
                    "name": string(),
                    "published": { "type": "boolean" },
                    "outdated": { "type": "boolean", "description": "The item's title or per-language values changed since the translation was last saved." },
                    "source_language": nullable(string()),
                    "revision": uuid(),
                    "editable": { "type": "boolean" },
                    "updated_at": time(),
                }),
                &[
                    "language",
                    "name",
                    "published",
                    "outdated",
                    "source_language",
                    "revision",
                    "editable",
                    "updated_at",
                ],
            ),
        ),
        (
            "TranslationList",
            object(
                json!({
                    "item": uuid(),
                    "language": { "type": "string", "description": "The item's own language." },
                    "items": { "type": "array", "items": reference("TranslationSummary") },
                }),
                &["item", "language", "items"],
            ),
        ),
        (
            "Translation",
            object(
                json!({
                    "id": { "type": "string", "format": "uuid", "description": "The translation's own id (not the item's)." },
                    "item": uuid(),
                    "type": string(),
                    "language": string(),
                    "source_language": nullable(string()),
                    "outdated": { "type": "boolean" },
                    "revision": uuid(),
                    "editable": { "type": "boolean" },
                    "title": string(),
                    "published": { "type": "boolean" },
                    "created_at": time(),
                    "updated_at": time(),
                    "stage": reference("ItemStage"),
                    "fields": { "type": "object", "description": "The translation's per-language values the caller may see (as Item fields)." },
                }),
                &[
                    "id",
                    "item",
                    "type",
                    "language",
                    "source_language",
                    "outdated",
                    "revision",
                    "editable",
                    "title",
                    "published",
                    "created_at",
                    "updated_at",
                    "fields",
                ],
            ),
        ),
        (
            "TranslationResult",
            object(
                json!({ "translation": reference("Translation") }),
                &["translation"],
            ),
        ),
        (
            "TranslationChanges",
            object(
                json!({
                    "title": { "type": "string", "description": "Required when the translation is added." },
                    "published": { "type": "boolean", "description": "Only an editor of the item publishes a translation of an unpublished item; with review stages only its current value is accepted: use `move`." },
                    "fields": { "type": "object", "description": "Per-language fields to set; null empties one; a shared field is refused." },
                    "source_language": { "type": "string", "description": "When added: the language it is translated from (the item's own by default, or one the item has a translation in)." },
                    "keep_outdated": { "type": "boolean", "default": false, "description": "Keep it marked outdated after this change." },
                    "move": { "type": "string", "description": "A move to make with a change (content types with review stages)." },
                    "note": string(),
                }),
                &[],
            ),
        ),
        (
            "Stage",
            object(
                json!({
                    "name": string(),
                    "label": string(),
                    "live": { "type": "boolean", "description": "Items whose current version is in it are published." },
                }),
                &["name", "label", "live"],
            ),
        ),
        (
            "ItemStage",
            object(
                json!({
                    "set": string(),
                    "set_label": string(),
                    "stage": reference("Stage"),
                    "pending": {
                        "description": "The item's pending version (newer than what it shows), only for callers who may view the item unpublished.",
                        "anyOf": [
                            { "type": "null" },
                            object(json!({ "revision_id": uuid(), "stage": reference("Stage") }), &["revision_id", "stage"]),
                        ],
                    },
                    "latest_revision_id": { "type": "string", "format": "uuid", "description": "What `If-Match` names to change the latest version." },
                    "moves": {
                        "type": "array",
                        "items": object(
                            json!({
                                "name": string(),
                                "label": string(),
                                "to": reference("Stage"),
                                "version": { "type": "string", "enum": ["latest", "live"] },
                                "note_required": { "type": "boolean" },
                                "own_work": { "type": "boolean", "description": "The caller changed this version, so the move is someone else's." },
                            }),
                            &["name", "label", "to", "version", "note_required", "own_work"],
                        ),
                    },
                }),
                &[
                    "set",
                    "set_label",
                    "stage",
                    "pending",
                    "latest_revision_id",
                    "moves",
                ],
            ),
        ),
        (
            "MoveRequest",
            object(
                json!({
                    "move": string(),
                    "version": { "type": "string", "enum": ["latest", "live"], "default": "latest" },
                    "note": string(),
                }),
                &["move"],
            ),
        ),
        (
            "ItemResult",
            object(
                json!({
                    "item": reference("Item"),
                    "expanded": { "type": "object", "additionalProperties": reference("Item") },
                }),
                &["item", "expanded"],
            ),
        ),
        (
            "ItemPage",
            object(
                json!({
                    "items": { "type": "array", "items": reference("Item") },
                    "total": { "type": "integer", "minimum": 0 },
                    "next_cursor": nullable(string()),
                    "expanded": { "type": "object", "additionalProperties": reference("Item") },
                }),
                &["items", "total", "next_cursor", "expanded"],
            ),
        ),
        (
            "ListingPage",
            object(
                json!({
                    "listing": string(),
                    "items": { "type": "array", "items": reference("Item") },
                    "total": {
                        "type": ["integer", "null"],
                        "minimum": 0,
                        "description": "Null while access hooks decide which items each caller may view.",
                    },
                    "next_cursor": nullable(string()),
                }),
                &["listing", "items", "total", "next_cursor"],
            ),
        ),
        (
            "SearchSegment",
            object(
                json!({
                    "text": string(),
                    "mark": { "type": "boolean", "description": "The text holds a searched word." },
                }),
                &["text"],
            ),
        ),
        (
            "SearchResult",
            object(
                json!({
                    "id": { "type": "string", "format": "uuid", "description": "The item." },
                    "entity_type": string(),
                    "subtype": string(),
                    "language": string(),
                    "title": { "type": "array", "items": reference("SearchSegment") },
                    "snippet": { "type": "array", "items": reference("SearchSegment") },
                    "href": string(),
                }),
                &[
                    "id",
                    "entity_type",
                    "subtype",
                    "language",
                    "title",
                    "snippet",
                    "href",
                ],
            ),
        ),
        (
            "SearchPage",
            object(
                json!({
                    "terms": { "type": "array", "items": string() },
                    "items": { "type": "array", "items": reference("SearchResult") },
                    "total": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Results the caller may see among the rows examined.",
                    },
                    "next_cursor": nullable(string()),
                }),
                &["terms", "items", "total", "next_cursor"],
            ),
        ),
        (
            "NewItem",
            object(
                json!({
                    "title": string(),
                    "published": { "type": "boolean", "default": false, "description": "Not for content types with review stages (their stage decides): use `move`." },
                    "move": { "type": "string", "description": "A move to make as the item is created (content types with review stages)." },
                    "note": string(),
                    "fields": {
                        "type": "object",
                        "description": "Field values by field name; formatted text as {\"value\", \"format\"}.",
                    },
                }),
                &["title"],
            ),
        ),
        (
            "ItemChanges",
            object(
                json!({
                    "title": string(),
                    "published": { "type": "boolean", "description": "For content types with review stages only its current value is accepted: use `move`." },
                    "move": { "type": "string", "description": "A move to make with the change (content types with review stages)." },
                    "note": string(),
                    "fields": {
                        "type": "object",
                        "description": "The fields to change; null empties a field.",
                    },
                }),
                &[],
            ),
        ),
        (
            "RevisionSummary",
            object(
                json!({
                    "id": uuid(),
                    "title": string(),
                    "published": { "type": "boolean" },
                    "author": nullable(string()),
                    "message": string(),
                    "created_at": time(),
                    "current": { "type": "boolean" },
                    "stage": nullable(string()),
                    "pending": { "type": "boolean" },
                }),
                &[
                    "id",
                    "title",
                    "published",
                    "author",
                    "message",
                    "created_at",
                    "current",
                ],
            ),
        ),
        (
            "RevisionList",
            object(
                json!({ "items": { "type": "array", "items": reference("RevisionSummary") } }),
                &["items"],
            ),
        ),
        (
            "Revision",
            json!({
                "allOf": [
                    reference("RevisionSummary"),
                    { "type": "object", "properties": { "fields": { "type": "object" } }, "required": ["fields"] },
                ],
            }),
        ),
        (
            "File",
            object(
                json!({
                    "id": uuid(),
                    "filename": string(),
                    "mime": string(),
                    "size": { "type": "integer", "minimum": 0 },
                    "width": nullable(json!({ "type": "integer" })),
                    "height": nullable(json!({ "type": "integer" })),
                    "visibility": { "type": "string", "enum": ["public", "private"] },
                    "image": { "type": "boolean" },
                    "url": string(),
                    "renditions": { "type": "object", "additionalProperties": string() },
                    // Not told of a file seen through an account card only.
                    "created_at": nullable(time()),
                }),
                &[
                    "id",
                    "filename",
                    "mime",
                    "size",
                    "width",
                    "height",
                    "visibility",
                    "image",
                    "url",
                    "renditions",
                    "created_at",
                ],
            ),
        ),
        (
            "MenuLink",
            object(
                json!({
                    "id": string(),
                    "title": string(),
                    "href": string(),
                    "item": nullable(uuid()),
                    "external": { "type": "boolean" },
                    "active": { "type": "boolean" },
                    "in_trail": { "type": "boolean" },
                    "children": { "type": "array", "items": reference("MenuLink") },
                }),
                &[
                    "id", "title", "href", "item", "external", "active", "in_trail", "children",
                ],
            ),
        ),
        (
            "Menu",
            object(
                json!({
                    "name": string(),
                    "links": { "type": "array", "items": reference("MenuLink") },
                }),
                &["name", "links"],
            ),
        ),
        (
            "Menus",
            object(
                json!({ "items": { "type": "array", "items": reference("Menu") } }),
                &["items"],
            ),
        ),
        (
            "PathResolution",
            json!({
                "oneOf": [
                    object(
                        json!({
                            "kind": { "const": "item" },
                            "path": string(),
                            "item": uuid(),
                            "entity_type": { "type": "string", "enum": ["content", "term"] },
                            "type": string(),
                            "language": { "type": "string", "description": "The language of the version a visit shows." },
                        }),
                        &["kind", "path", "item", "entity_type", "type", "language"],
                    ),
                    object(
                        json!({
                            "kind": { "const": "redirect" },
                            "path": string(),
                            "status": { "type": "integer", "enum": [301, 302, 307, 308] },
                            "location": string(),
                        }),
                        &["kind", "path", "status", "location"],
                    ),
                ],
            }),
        ),
    ];
    entries
        .into_iter()
        .map(|(name, schema)| (name.to_owned(), schema))
        .collect()
}

fn parameter(param: &crate::operations::Param) -> Value {
    let mut schema = json!({ "type": param.kind });
    if !param.format.is_empty() {
        schema["format"] = json!(param.format);
    }
    json!({
        "name": param.name,
        "in": param.location.as_str(),
        "required": param.required,
        "description": param.description,
        "schema": schema,
    })
}

fn operation(operation: &Operation) -> Value {
    let mut responses = Map::new();
    let (status, body) = operation.success;
    let mut success = json!({
        "description": "Success.",
        "headers": {
            "Content-Language": {
                "description": "The language the response is written in.",
                "schema": string(),
            },
        },
    });
    if let Some(schema) = body {
        success["content"] = json!({ "application/json": { "schema": reference(schema) } });
    } else if status == 200 {
        success["content"] = json!({ "application/json": { "schema": { "type": "object" } } });
    }
    responses.insert(status.to_string(), success);
    for code in errors_of(operation) {
        let entry = responses
            .entry(code.status().to_string())
            .or_insert_with(|| {
                json!({
                    "description": "",
                    "content": { "application/json": { "schema": reference("Error") } },
                })
            });
        let described = entry["description"].as_str().unwrap_or_default().to_owned();
        entry["description"] = json!(if described.is_empty() {
            code.as_str().to_owned()
        } else {
            format!("{described}, {}", code.as_str())
        });
    }
    let mut out = json!({
        "operationId": operation.id.name(),
        "summary": operation.summary,
        "description": operation.description,
        "parameters": operation
            .params
            .iter()
            .chain(COMMON_PARAMS.iter())
            .map(parameter)
            .collect::<Vec<_>>(),
        "responses": responses,
    });
    if operation.needs_account {
        out["security"] = json!([{ "token": [] }, { "session": [] }]);
    } else {
        out["security"] = json!([{ "token": [] }, { "session": [] }, {}]);
    }
    if let Some(schema) = operation.request {
        out["requestBody"] = json!({
            "required": true,
            "content": { "application/json": { "schema": reference(schema) } },
        });
    }
    out
}

/// The whole document.
pub fn document() -> Value {
    let mut paths: Map<String, Value> = Map::new();
    for op in OPERATIONS {
        let item = paths.entry(op.path.to_owned()).or_insert_with(|| json!({}));
        item[op.method.lower()] = operation(op);
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Corlith web API",
            "version": crate::VERSION,
            "description": "Read and write the site with the same access rules as the admin \
                            interface. Authenticate with `Authorization: Bearer <token>` (an API \
                            token) or, from the site's own pages, the session cookie with the \
                            X-XSRF-TOKEN header on writes. Errors are \
                            {\"error\": {\"code\", \"message\", \"fields\"}} with stable codes.",
        },
        "servers": [{ "url": "/" }],
        "paths": paths,
        "components": {
            "schemas": schemas(),
            "securitySchemes": {
                "token": { "type": "http", "scheme": "bearer", "description": "An API token (crlt_…)." },
                "session": { "type": "apiKey", "in": "cookie", "name": "corlith_session", "description": "The site's session cookie; writes also need the X-XSRF-TOKEN header." },
            },
        },
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// Every `$ref` in `value`.
    fn refs(value: &Value, out: &mut BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    if key == "$ref"
                        && let Some(target) = inner.as_str()
                    {
                        out.insert(
                            target
                                .trim_start_matches("#/components/schemas/")
                                .to_owned(),
                        );
                    }
                    refs(inner, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| refs(item, out)),
            _ => {}
        }
    }

    #[test]
    fn the_document_describes_every_operation_and_nothing_else() {
        let doc = document();
        let mut documented = BTreeSet::new();
        for (path, item) in doc["paths"].as_object().expect("paths") {
            for (method, op) in item.as_object().expect("item") {
                documented.insert((method.to_uppercase(), path.clone()));
                assert!(op["operationId"].is_string());
                assert!(op["responses"].as_object().is_some_and(|r| !r.is_empty()));
            }
        }
        let table: BTreeSet<(String, String)> = OPERATIONS
            .iter()
            .map(|op| (op.method.as_str().to_owned(), op.path.to_owned()))
            .collect();
        assert_eq!(documented, table);
    }

    #[test]
    fn every_referenced_schema_exists_and_every_schema_is_used() {
        let doc = document();
        let mut used = BTreeSet::new();
        refs(&doc, &mut used);
        let defined: BTreeSet<String> = schemas().keys().cloned().collect();
        let missing: Vec<&String> = used.difference(&defined).collect();
        assert!(missing.is_empty(), "undefined schemas: {missing:?}");
        let unused: Vec<&String> = defined.difference(&used).collect();
        assert!(unused.is_empty(), "unused schemas: {unused:?}");
        // Every operation takes the language.
        for item in doc["paths"].as_object().expect("paths").values() {
            for op in item.as_object().expect("item").values() {
                let names: Vec<&str> = op["parameters"]
                    .as_array()
                    .expect("parameters")
                    .iter()
                    .filter_map(|param| param["name"].as_str())
                    .collect();
                assert!(names.contains(&"language") && names.contains(&"Accept-Language"));
            }
        }
        // Every error code is in the error schema.
        let codes = &doc["components"]["schemas"]["Error"]["properties"]["error"]["properties"]["code"]
            ["enum"];
        assert_eq!(codes.as_array().map(Vec::len), Some(Code::ALL.len()));
    }
}
