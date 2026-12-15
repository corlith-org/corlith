//! Request extractors whose failures are framework errors, so they render like every
//! other failure (validation errors flow back to the form).

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use corlith_core::{Error, Result};
use corlith_http::HttpError;
use serde::de::DeserializeOwned;

/// Field key for problems with the request body as a whole.
pub const FORM_FIELD: &str = "form";

/// A buffered JSON request body (how the Inertia client submits forms), parsed on demand
/// with [`Input::parse`].
///
/// Parsing is deliberately not done by the extractor: extractors run before the handler
/// body, so a parse failure would be reported before the handler's permission gate. A
/// handler gates first, then parses.
#[derive(Debug, Clone)]
pub struct Input {
    headers: HeaderMap,
    body: Bytes,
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
                "Expected request with `Content-Type: application/json`",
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

    async fn from_request(request: Request, state: &S) -> Result<Self, HttpError> {
        let headers = request.headers().clone();
        let body = Bytes::from_request(request, state)
            .await
            .map_err(|rejection| Error::invalid(FORM_FIELD, rejection.body_text()))?;
        Ok(Self { headers, body })
    }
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
