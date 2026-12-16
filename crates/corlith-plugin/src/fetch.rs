//! The intended implementation of [`Host::http_fetch`](crate::Host::http_fetch).
//!
//! The broker has already checked the URL and resolved the host to public addresses;
//! [`fetch_pinned`] connects only to those addresses (no second DNS lookup, so no DNS
//! rebinding), follows no redirects (a redirect could point anywhere), ignores proxy
//! environment variables, enforces the timeout and stops reading once the body exceeds
//! the cap.

use corlith_core::{Error, Result, msg};
use reqwest::redirect::Policy;

use crate::host::{OutboundRequest, OutboundResponse};

/// Perform `request` under the rules above. Certificates are validated by the platform
/// verifier against the system trust store; there is no way to turn validation off.
pub async fn fetch_pinned(request: &OutboundRequest) -> Result<OutboundResponse> {
    fetch_with_roots(request, Vec::new()).await
}

/// [`fetch_pinned`], additionally trusting the DER certificate authorities in
/// `extra_roots` (on top of, never instead of, the system store; validation and host name
/// checks still apply). Test-only: lets the TLS tests run a local server with a test CA.
#[cfg(any(test, feature = "testing"))]
pub async fn fetch_pinned_trusting(
    request: &OutboundRequest,
    extra_roots: &[Vec<u8>],
) -> Result<OutboundResponse> {
    let roots = extra_roots
        .iter()
        .map(|der| reqwest::Certificate::from_der(der))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|error| Error::invalid("roots", error.to_string()))?;
    fetch_with_roots(request, roots).await
}

async fn fetch_with_roots(
    request: &OutboundRequest,
    extra_roots: Vec<reqwest::Certificate>,
) -> Result<OutboundResponse> {
    let failed = |error: reqwest::Error| {
        // Include the cause chain (TLS and connection errors are nested).
        let mut message = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            message.push_str(": ");
            message.push_str(&cause.to_string());
            source = cause.source();
        }
        Error::plugin(format!("http-fetch failed: {message}"))
    };
    let mut builder = reqwest::Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .https_only(!request.allow_http)
        .timeout(request.timeout)
        .resolve_to_addrs(request.host.as_str(), &request.addresses);
    if !extra_roots.is_empty() {
        builder = builder.tls_certs_merge(extra_roots);
    }
    let client = builder.build().map_err(failed)?;
    let method = reqwest::Method::from_bytes(request.method.as_bytes())
        .map_err(|_| Error::invalid("method", msg!("plugin-fetch-method")))?;
    let mut builder = client
        .request(method, &request.url)
        .body(request.body.clone());
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    let mut response = builder.send().await.map_err(failed)?;
    let too_large = || {
        Error::plugin(format!(
            "http-fetch response exceeds {} bytes",
            request.max_response_bytes
        ))
    };
    if response
        .content_length()
        .is_some_and(|length| length > request.max_response_bytes as u64)
    {
        return Err(too_large());
    }
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_owned(), value.to_owned()))
        })
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if body.len() + chunk.len() > request.max_response_bytes {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(OutboundResponse {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::capability::HostName;

    /// A one-shot HTTP server answering every connection with `response`.
    async fn serve(response: &'static [u8]) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = [0u8; 4096];
                let _ = socket.read(&mut buffer).await;
                let _ = socket.write_all(response).await;
                let _ = socket.shutdown().await;
            }
        });
        address
    }

    fn request(address: SocketAddr, max: usize) -> OutboundRequest {
        // The URL names a host that does not exist: the connection can only succeed
        // through the pinned address.
        OutboundRequest {
            method: "GET".into(),
            url: format!("http://pinned.invalid-test.example:{}/x", address.port()),
            host: HostName::new("pinned.invalid-test.example").expect("valid"),
            addresses: vec![address],
            headers: vec![("accept".into(), "text/plain".into())],
            body: Vec::new(),
            max_response_bytes: max,
            timeout: Duration::from_secs(5),
            allow_http: true,
        }
    }

    #[tokio::test]
    async fn connects_only_to_pinned_addresses() {
        let address =
            serve(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello").await;
        let response = fetch_pinned(&request(address, 1024))
            .await
            .expect("fetches");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
    }

    #[tokio::test]
    async fn does_not_follow_redirects() {
        let address = serve(
            b"HTTP/1.1 302 Found\r\nlocation: http://169.254.169.254/latest/meta-data\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        )
        .await;
        let response = fetch_pinned(&request(address, 1024))
            .await
            .expect("fetches");
        assert_eq!(response.status, 302);
    }

    #[tokio::test]
    async fn caps_the_response_body() {
        let declared =
            serve(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n").await;
        assert!(fetch_pinned(&request(declared, 10)).await.is_err());
        let streamed = serve(
            b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\nthis body has no length header and is long",
        )
        .await;
        let error = fetch_pinned(&request(streamed, 10))
            .await
            .expect_err("capped");
        assert!(error.to_string().contains("exceeds 10 bytes"), "{error}");
    }

    #[tokio::test]
    async fn refuses_plain_http_without_the_dev_flag() {
        let address = serve(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n").await;
        let mut request = request(address, 10);
        request.allow_http = false;
        assert!(fetch_pinned(&request).await.is_err());
    }
}
