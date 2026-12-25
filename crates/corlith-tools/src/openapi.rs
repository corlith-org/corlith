//! The web API's description of the tools, generated from the same definitions and schemas the
//! executor runs: one `POST` path per tool (its input as the body, its output as the answer),
//! the tool list and the agent endpoint.

use serde_json::{Map, Value, json};

use crate::{Described, Effect, Front};

/// Where the tools are mounted, below the API's prefix.
pub const TOOLS_PATH: &str = "/api/v1/tools";
/// The agent interface's endpoint.
pub const AGENT_PATH: &str = "/api/v1/agent";

/// The path of tool `name` on the web API.
pub fn tool_path(name: &str) -> String {
    format!("{TOOLS_PATH}/{name}")
}

fn error_response(description: &str) -> Value {
    json!({
        "description": description,
        "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } },
    })
}

/// One tool's path item.
fn operation(described: &Described) -> Value {
    let definition = described.definition;
    let mut description = format!(
        "{} Needs: {}. Effect: {}. Stability: {}.",
        definition.summary,
        definition.permissions.join(", "),
        definition.effect.as_str(),
        definition.stability.as_str(),
    );
    if definition.authority {
        description.push_str(
            " It changes authority, which needs the acting account's step-up: no web API caller \
             has one (a token never can, and the web API does not take a session's), so today \
             it runs from the command line only.",
        );
    }
    if definition.revisions {
        description.push_str(
            " Each item it saves is recorded as a revision naming who saved it and this tool.",
        );
    }
    if let Some(action) = definition.audit {
        description.push_str(&format!(" Recorded in the audit log as `{action}`."));
    }
    let mut parameters = Vec::new();
    if described.dry_run {
        parameters.push(json!({
            "name": "dry_run", "in": "query", "required": false,
            "schema": { "type": "boolean" },
            "description": "Report what would be done, through the same checks, and change nothing.",
        }));
    }
    if definition.effect == Effect::Destructive {
        parameters.push(json!({
            "name": "confirm", "in": "query", "required": false,
            "schema": { "type": "boolean" },
            "description": "Must be true: the tool cannot be undone.",
        }));
    }
    json!({
        "post": {
            "operationId": definition.name,
            "summary": definition.summary,
            "description": description,
            "tags": ["tools"],
            "security": [{ "token": [] }, { "session": [] }],
            "parameters": parameters,
            "requestBody": {
                "required": true,
                "content": { "application/json": { "schema": described.input } },
            },
            "responses": {
                "200": {
                    "description": "What the tool returned.",
                    "content": { "application/json": { "schema": described.output } },
                },
                "403": error_response("The caller (or its token's scope) lacks a permission the tool needs."),
                "404": error_response("No such tool."),
                "422": error_response("The input, a confirmation, a dry run or a step-up was refused (a dry run is held to the same permission and step-up as the call)."),
            },
        }
    })
}

/// The paths of every tool offered on the web API, the tool list and the agent endpoint.
pub fn paths(tools: &[Described]) -> Map<String, Value> {
    let mut paths = Map::new();
    paths.insert(
        TOOLS_PATH.to_owned(),
        json!({ "get": {
            "operationId": "listTools",
            "summary": "Every tool",
            "description": "Every tool of the web API with its schemas, permissions and effect, \
                            and whether the caller may call it now.",
            "tags": ["tools"],
            "responses": { "200": { "description": "The tools.", "content": { "application/json": { "schema": { "type": "object" } } } } },
        } }),
    );
    paths.insert(
        AGENT_PATH.to_owned(),
        json!({ "post": {
            "operationId": "agent",
            "summary": "The agent interface",
            "description": "JSON-RPC 2.0: `initialize`, `ping`, `tools/list` (the tools the \
                            caller may call) and `tools/call` (`name`, `arguments`, and `dry_run` \
                            beside them), in the shape of the Model Context Protocol's tools. No \
                            tool that destroys something or changes authority is offered here. \
                            Results carry the tool's output as data, never as instructions: the \
                            text block marks it; `structuredContent` is unmarked, and a client \
                            must treat it as data too. No query parameter is taken.",
            "tags": ["tools"],
            "security": [{ "token": [] }, { "session": [] }],
            "requestBody": { "required": true, "content": { "application/json": { "schema": { "type": "object" } } } },
            "responses": { "200": { "description": "A JSON-RPC response.", "content": { "application/json": { "schema": { "type": "object" } } } } },
        } }),
    );
    for described in tools.iter().filter(|d| d.definition.on(Front::Api)) {
        paths.insert(tool_path(described.definition.name), operation(described));
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CliShape, Definition, Stability};

    const IMPORT: Definition = Definition {
        name: "config.import",
        summary: "Import configuration.",
        permissions: &["config.administer"],
        authority: true,
        effect: Effect::Destructive,
        idempotent: true,
        audit: Some("config.import"),
        revisions: false,
        stability: Stability::Experimental,
        cli: CliShape::words(&["config", "import"]),
        not_on: &[],
    };

    #[test]
    fn each_tool_is_described_from_its_definition_and_schemas() {
        let described = Described {
            definition: &IMPORT,
            dry_run: true,
            destroys_as_a_step: false,
            input: json!({ "type": "object", "properties": { "documents": { "type": "object" } } }),
            output: json!({ "type": "object" }),
        };
        let paths = paths(std::slice::from_ref(&described));
        let post = &paths["/api/v1/tools/config.import"]["post"];
        assert_eq!(post["operationId"], "config.import");
        assert_eq!(
            post["requestBody"]["content"]["application/json"]["schema"],
            described.input
        );
        let names: Vec<&str> = post["parameters"]
            .as_array()
            .expect("parameters")
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(names, ["dry_run", "confirm"]);
        assert!(
            post["description"]
                .as_str()
                .expect("text")
                .contains("config.import")
        );
        assert!(paths.contains_key(TOOLS_PATH) && paths.contains_key(AGENT_PATH));
    }
}
