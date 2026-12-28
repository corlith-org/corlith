//! Request extractors whose failures are framework errors, so they render like every
//! other failure (validation errors flow back to the form).

use axum::body::Bytes;
use axum::extract::{FromRef, FromRequest, FromRequestParts, Request};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use axum::{Json, RequestExt};
use corlith_core::{Error, Result, msg};
use corlith_http::HttpError;
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;

use crate::context::AppContext;
use crate::principal::Principal;

/// Field key for problems with the request body as a whole.
pub const FORM_FIELD: &str = "form";

/// The most an [`Input`] holds. The body is read before the handler asks for permission, so
/// anybody can have the site hold this much; no form of a few fields comes near it.
pub const FORM_BYTES: usize = 64 * 1024;
/// The most a [`LargeInput`] holds.
pub const LARGE_FORM_BYTES: usize = 2 * 1024 * 1024;

/// A buffered JSON request body (how the Inertia client submits forms), parsed on demand
/// with [`Input::parse`].
///
/// Parsing is deliberately not done by the extractor: extractors run before the handler
/// body, so a parse failure would be reported before the handler's permission gate. A
/// handler gates first, then parses.
///
/// It holds [`FORM_BYTES`] at most; a form that sends whole documents takes a [`LargeInput`].
/// More is a validation error keyed [`FORM_FIELD`], so the person stays on the form with what was
/// typed.
#[derive(Debug, Clone)]
pub struct Input {
    headers: HeaderMap,
    body: Bytes,
}

/// An [`Input`] of up to [`LARGE_FORM_BYTES`], for the forms that need it: content, designs, trees
/// and lists of settings. Only what a signed-in account sends is read; anybody else is answered
/// as [`Principal::require`](corlith_auth::Principal::require) would, before the body.
///
/// The handlers that take one are listed in `crates/corlith-admin/tests/form_limits.rs`.
#[derive(Debug, Clone)]
pub struct LargeInput(Input);

impl std::ops::Deref for LargeInput {
    type Target = Input;

    fn deref(&self) -> &Input {
        &self.0
    }
}

impl Input {
    /// The body as `T`. A body that is not JSON or does not match `T` is a validation
    /// error keyed [`FORM_FIELD`].
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T> {
        let is_json = self
            .headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("application/json"));
        if !is_json {
            return Err(Error::invalid(
                FORM_FIELD,
                msg!("kernel-extract-content-type"),
            ));
        }
        Json::<T>::from_bytes(&self.body)
            .map(|Json(value)| value)
            .map_err(|rejection| Error::invalid(FORM_FIELD, rejection.body_text()))
    }

    /// [`parse`](Self::parse), but an empty body (a request that sends none, such as a
    /// plain `DELETE`) is `T::default()`.
    pub fn parse_or_default<T: DeserializeOwned + Default>(&self) -> Result<T> {
        if self.body.is_empty() {
            return Ok(T::default());
        }
        self.parse()
    }
}

impl<S: Send + Sync> FromRequest<S> for Input {
    type Rejection = HttpError;

    async fn from_request(request: Request, _state: &S) -> Result<Self, HttpError> {
        Ok(read(request, FORM_BYTES).await?)
    }
}

impl<S> FromRequest<S> for LargeInput
where
    AppContext: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = HttpError;

    async fn from_request(request: Request, state: &S) -> Result<Self, HttpError> {
        let (mut parts, body) = request.into_parts();
        let principal = Principal::from_request_parts(&mut parts, state).await?;
        if !principal.is_authenticated() {
            return Err(Error::Unauthenticated.into());
        }
        let request = Request::from_parts(parts, body);
        Ok(Self(read(request, LARGE_FORM_BYTES).await?))
    }
}

/// The body of `request`, `most` bytes at most. The rest of a longer one is read and dropped, as
/// far as the route lets any body go: a browser still sending would report a broken connection
/// instead of the answer (see [`crate::body_limit`]).
async fn read(request: Request, most: usize) -> Result<Input> {
    let too_large = || {
        let limit = corlith_media::human_size(most as u64);
        Error::invalid(FORM_FIELD, msg!("kernel-form-too-large", limit = limit))
    };
    let headers = request.headers().clone();
    let mut body = request.into_limited_body();
    let mut held = Vec::new();
    let mut passed = false;
    while let Some(frame) = body.frame().await {
        let frame = match frame {
            Ok(frame) => frame,
            Err(_) if passed => break,
            Err(error) => {
                let mut cause: Option<&dyn std::error::Error> = Some(&error);
                while let Some(at) = cause {
                    if at.is::<http_body_util::LengthLimitError>() {
                        return Err(too_large());
                    }
                    cause = at.source();
                }
                return Err(Error::invalid(FORM_FIELD, error.to_string()));
            }
        };
        let Some(part) = frame.data_ref() else {
            continue;
        };
        passed = passed || held.len().saturating_add(part.len()) > most;
        if passed {
            held = Vec::new();
        } else {
            held.extend_from_slice(part);
        }
    }
    if passed {
        return Err(too_large());
    }
    let body = Bytes::from(held);
    Ok(Input { headers, body })
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use serde_json::{Value, json};

    use super::*;

    async fn input(content_type: &str, body: &str) -> Input {
        let request = Request::builder()
            .header(CONTENT_TYPE, content_type)
            .body(Body::from(body.to_owned()))
            .expect("request");
        Input::from_request(request, &()).await.expect("buffers")
    }

    #[tokio::test]
    async fn parses_json_and_reports_problems_on_the_form() {
        let parsed: Value = input("application/json; charset=utf-8", r#"{"a":1}"#)
            .await
            .parse()
            .expect("json");
        assert_eq!(parsed, json!({ "a": 1 }));
        for (content_type, body) in [
            ("text/plain", "{}"),
            ("application/json", "{"),
            ("application/json", "[]"),
        ] {
            let error = input(content_type, body)
                .await
                .parse::<std::collections::BTreeMap<String, Value>>()
                .expect_err("rejected");
            assert!(
                matches!(&error, Error::Validation(errors) if !errors.get(FORM_FIELD).is_empty()),
                "{error}"
            );
        }
    }

    #[tokio::test]
    async fn a_form_holds_no_more_than_its_limit() {
        let sent = |bytes: usize| {
            let sizes = std::iter::repeat_n(1024, bytes / 1024).chain([bytes % 1024]);
            let parts = sizes.map(|size| Ok::<_, std::io::Error>(Bytes::from(vec![b' '; size])));
            let parts = futures::stream::iter(parts);
            let request = Request::new(Body::from_stream(parts));
            read(request, FORM_BYTES)
        };
        let input = sent(FORM_BYTES).await.expect("as much as it may");
        assert_eq!(input.body.len(), FORM_BYTES);
        // Without a length declared, past the form's limit and past the route's.
        for bytes in [FORM_BYTES + 1, LARGE_FORM_BYTES + 1] {
            let error = sent(bytes).await.expect_err("too much");
            let Error::Validation(errors) = &error else {
                panic!("{error}");
            };
            let said = format!("{:?}", errors.get(FORM_FIELD));
            assert!(said.contains("kernel-form-too-large"), "{said}");
        }
    }

    #[tokio::test]
    async fn an_empty_body_parses_as_the_default() {
        #[derive(Debug, Default, PartialEq, serde::Deserialize)]
        struct Body {
            #[serde(default)]
            items: Vec<String>,
        }
        let empty: Body = input("", "").await.parse_or_default().expect("default");
        assert_eq!(empty, Body::default());
        let given: Body = input("application/json", r#"{"items":["a"]}"#)
            .await
            .parse_or_default()
            .expect("parsed");
        assert_eq!(given.items, ["a"]);
        // A body that is there must still be JSON.
        assert!(
            input("text/plain", "x")
                .await
                .parse_or_default::<Body>()
                .is_err()
        );
    }
}
