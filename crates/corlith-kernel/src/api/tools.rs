//! Two fronts over the site's tools ([`crate::tools`]), mounted beside the operation table
//! and behind the same gate (credentials, budgets, CORS, the CSRF check of cookie writes):
//!
//! * the web API: `GET /api/v1/tools` lists every tool with its schemas and whether the
//!   caller may call it; `POST /api/v1/tools/<name>` calls one, its input as the body,
//!   `dry_run=true` and `confirm=true` in the query;
//! * the agent interface: `POST /api/v1/agent`, JSON-RPC 2.0 in the shape of the Model
//!   Context Protocol's tools ([`corlith_tools::agent`]), whose results carry tool output as
//!   data, never as instructions. It takes no query parameter (but the language) and no
//!   confirmation: it offers no tool that destroys something or changes authority.
//!
//! A front only establishes the caller ([`Invoker::caller`]) and reads the request; every check
//! is the one executor's ([`crate::tools::run`]).

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use corlith_api::{ApiError, Code, body};
use corlith_core::msg;
use corlith_tools::agent::{self, rpc};
use corlith_tools::{Flags, Front};
use serde_json::{Value, json};

use super::auth::Caller;
use super::handlers::read_body;
use super::{ApiState, error_response, framework_error};
use crate::tools::{self, Invoker};

/// The caller, signed in (a token or a session); anonymous callers have no tools.
fn caller(parts: &Parts) -> Result<Caller, ApiError> {
    let caller = parts
        .extensions
        .get::<Caller>()
        .cloned()
        .ok_or_else(|| ApiError::new(Code::Internal))?;
    if caller.principal.is_authenticated() {
        Ok(caller)
    } else {
        Err(ApiError::new(Code::Unauthenticated))
    }
}

fn unknown_parameter(key: String) -> ApiError {
    ApiError::query(msg!("kernel-api-unknown-parameter", key = key))
}

/// The query's parameters, but the language.
fn parameters(parts: &Parts) -> Result<Vec<(String, String)>, ApiError> {
    let pairs: Vec<(String, String)> = axum::extract::Query::try_from_uri(&parts.uri)
        .map(|axum::extract::Query(pairs)| pairs)
        .map_err(|_| ApiError::query(msg!("kernel-api-query-string-invalid")))?;
    Ok(pairs
        .into_iter()
        .filter(|(key, _)| !super::language::is_language(key))
        .collect())
}

/// `dry_run` and `confirm` from the query (`true` or `false`), and nothing else but the
/// language.
fn flags(parts: &Parts) -> Result<Flags, ApiError> {
    let mut flags = Flags::default();
    for (key, value) in parameters(parts)? {
        let flag = match value.as_str() {
            "true" => true,
            "false" => false,
            _ => return Err(unknown_parameter(key)),
        };
        match key.as_str() {
            "dry_run" => flags.dry_run = flag,
            "confirm" => flags.confirmed = flag,
            _ => return Err(unknown_parameter(key)),
        }
    }
    Ok(flags)
}

/// `GET /api/v1/tools`.
pub(super) async fn list(State(_state): State<ApiState>, request: Request) -> Response {
    let (parts, _) = request.into_parts();
    let listed = (|| {
        let caller = caller(&parts)?;
        let invoker = Invoker::caller(&caller, Front::Api);
        let registry = tools::registry().map_err(framework_error)?;
        let listed: Vec<Value> = registry
            .described()
            .iter()
            .filter(|described| described.definition.on(Front::Api))
            .map(|described| {
                let definition = described.definition;
                json!({
                    "name": definition.name,
                    "summary": definition.summary,
                    "permissions": definition.permissions,
                    "authority": definition.authority,
                    "effect": definition.effect,
                    "idempotent": definition.idempotent,
                    "audit": definition.audit,
                    "revisions": definition.revisions,
                    "dry_run": described.dry_run,
                    "stability": definition.stability,
                    "path": corlith_tools::openapi::tool_path(definition.name),
                    "input": described.input,
                    "output": described.output,
                    "callable": tools::Tools::callable(described, &invoker),
                })
            })
            .collect();
        Ok::<_, ApiError>(json!({ "tools": listed }))
    })();
    match listed {
        Ok(listed) => (StatusCode::OK, axum::Json(listed)).into_response(),
        Err(error) => error_response(&error),
    }
}

/// `POST /api/v1/tools/<name>`.
pub(super) async fn call(
    State(state): State<ApiState>,
    Path(name): Path<String>,
    request: Request,
) -> Response {
    let (parts, body): (Parts, Body) = request.into_parts();
    let ran = async {
        let caller = caller(&parts)?;
        let flags = flags(&parts)?;
        let bytes = read_body(&state, &parts, body, true).await?;
        let input: Value = body::decode(&bytes)?;
        let invoker = Invoker::caller(&caller, Front::Api);
        tools::run(&state.ctx, &invoker, &name, input, flags)
            .await
            .map_err(framework_error)
    }
    .await;
    match ran {
        Ok(ran) => (StatusCode::OK, axum::Json(ran.output)).into_response(),
        Err(error) => error_response(&error),
    }
}

/// `POST /api/v1/agent`.
///
/// One JSON-RPC 2.0 request per message (a batch is refused), its `id` a string, a number or
/// null (anything else is refused, answered with a null `id`); a notification (no `id`) is
/// acknowledged with 202 and not run. No query parameter is taken but the language.
pub(super) async fn agent(State(state): State<ApiState>, request: Request) -> Response {
    let (parts, body): (Parts, Body) = request.into_parts();
    let read = async {
        let caller = caller(&parts)?;
        if let Some((key, _)) = parameters(&parts)?.into_iter().next() {
            return Err(unknown_parameter(key));
        }
        let bytes = read_body(&state, &parts, body, true).await?;
        let message: Value = body::decode(&bytes)?;
        Ok::<_, ApiError>((caller, message))
    }
    .await;
    let (caller, message) = match read {
        Ok(read) => read,
        Err(error) => return error_response(&error),
    };
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    if !agent::valid_id(&id) {
        return answer(&agent::error(
            &Value::Null,
            rpc::INVALID_REQUEST,
            "the id must be a string, a number or null",
        ));
    }
    let (Some("2.0"), Some(method)) = (
        message.get("jsonrpc").and_then(Value::as_str),
        message.get("method").and_then(Value::as_str),
    ) else {
        return answer(&agent::error(
            &id,
            rpc::INVALID_REQUEST,
            "not a JSON-RPC 2.0 request",
        ));
    };
    // A notification (no id) is acknowledged and nothing is answered.
    if message.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let invoker = Invoker::caller(&caller, Front::Agent);
    let registry = match tools::registry() {
        Ok(registry) => registry,
        Err(error) => return error_response(&framework_error(error)),
    };
    let result = match method {
        "initialize" => agent::initialized("corlith", env!("CARGO_PKG_VERSION")),
        "ping" => json!({}),
        "tools/list" => {
            let listed: Vec<Value> = registry
                .described()
                .iter()
                .filter(|described| tools::Tools::callable(described, &invoker))
                .map(agent::listed)
                .collect();
            json!({ "tools": listed })
        }
        "tools/call" => {
            let Some(asked) = agent::asked(&params) else {
                return answer(&agent::error(
                    &id,
                    rpc::INVALID_PARAMS,
                    "tools/call needs `name`, and `arguments` as an object",
                ));
            };
            if registry.get(&asked.name).is_none() {
                return answer(&agent::error(&id, rpc::INVALID_PARAMS, "unknown tool"));
            }
            // Whether it is offered here, and everything else, is the executor's decision.
            let flags = Flags {
                confirmed: false,
                dry_run: asked.dry_run,
            };
            match tools::run(&state.ctx, &invoker, &asked.name, asked.arguments, flags).await {
                Ok(ran) => agent::result(&asked.name, &ran.output),
                Err(error) => {
                    let error = framework_error(error);
                    let mut envelope = error.envelope();
                    // This front answers 200, so when to come back is said in the refusal.
                    if let Some(seconds) = error.retry_after {
                        envelope["error"]["retry_after"] = json!(seconds);
                    }
                    agent::refused(&asked.name, &envelope)
                }
            }
        }
        _ => {
            return answer(&agent::error(&id, rpc::METHOD_NOT_FOUND, "unknown method"));
        }
    };
    answer(&agent::response(&id, result))
}

fn answer(message: &Value) -> Response {
    (StatusCode::OK, axum::Json(message)).into_response()
}
