//! Real HTTPS through `fetch_pinned` against local TLS servers with a test certificate
//! authority (generated here with `rcgen`, trusted through the test-only
//! `fetch_pinned_trusting`, which adds roots to the platform verifier and never replaces
//! or disables it).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use corlith_plugin::fetch::{fetch_pinned, fetch_pinned_trusting};
use corlith_plugin::{HostName, OutboundRequest};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::LazyConfigAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

/// Reserved for documentation (RFC 2606), so it never resolves: a connection can only
/// succeed through the pinned address.
const HOST: &str = "api.tls-test.example";

/// A test certificate authority.
struct Authority {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

impl Authority {
    fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("params");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let key = KeyPair::generate().expect("key");
        Self {
            issuer: CertifiedIssuer::self_signed(params, key).expect("self-signed CA"),
        }
    }

    fn der(&self) -> Vec<u8> {
        self.issuer.der().to_vec()
    }

    /// A server certificate for `names`, optionally already expired.
    fn leaf(&self, names: &[&str], expired: bool) -> Identity {
        let mut params =
            CertificateParams::new(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>())
                .expect("params");
        params.distinguished_name.push(DnType::CommonName, names[0]);
        if expired {
            params.not_before = rcgen::date_time_ymd(2001, 1, 1);
            params.not_after = rcgen::date_time_ymd(2002, 1, 1);
        }
        let key = KeyPair::generate().expect("key");
        let cert = params.signed_by(&key, &self.issuer).expect("signed");
        Identity {
            chain: vec![cert.der().clone()],
            key: key.serialize_der(),
        }
    }
}

struct Identity {
    chain: Vec<CertificateDer<'static>>,
    key: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Behaviour {
    /// Complete the handshake, read the request head, send this response.
    Respond(&'static [u8]),
    /// Complete the handshake and never answer.
    Hang,
    /// Accept TCP but never speak TLS.
    Mute,
}

/// What one connection showed the server.
#[derive(Debug, Clone, Default)]
struct Seen {
    sni: Option<String>,
    head: Option<String>,
}

struct Server {
    address: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("lock").clone()
    }
}

async fn serve(listener: TcpListener, identity: Identity, behaviour: Behaviour) -> Server {
    let address = listener.local_addr().expect("address");
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = Arc::new(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("protocols")
            .with_no_client_auth()
            .with_single_cert(
                identity.chain,
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(identity.key)),
            )
            .expect("server config"),
    );
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let config = config.clone();
            let log = log.clone();
            tokio::spawn(async move {
                if let Behaviour::Mute = behaviour {
                    log.lock().expect("lock").push(Seen::default());
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    drop(socket);
                    return;
                }
                let acceptor = LazyConfigAcceptor::new(Default::default(), socket);
                let Ok(start) = acceptor.await else { return };
                let sni = start.client_hello().server_name().map(str::to_owned);
                let index = {
                    let mut log = log.lock().expect("lock");
                    log.push(Seen { sni, head: None });
                    log.len() - 1
                };
                // Fails when the client rejects the certificate.
                let Ok(mut stream) = start.into_stream(config).await else {
                    return;
                };
                let mut head = Vec::new();
                let mut buffer = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") && head.len() < 16 * 1024 {
                    match stream.read(&mut buffer).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buffer[..n]),
                    }
                }
                log.lock().expect("lock")[index].head =
                    Some(String::from_utf8_lossy(&head).into_owned());
                match behaviour {
                    Behaviour::Respond(response) => {
                        let _ = stream.write_all(response).await;
                        let _ = stream.shutdown().await;
                    }
                    Behaviour::Hang => tokio::time::sleep(Duration::from_secs(30)).await,
                    Behaviour::Mute => {}
                }
            });
        }
    });
    Server { address, seen }
}

async fn listen(ip: IpAddr, port: u16) -> std::io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::new(ip, port)).await
}

const OK: &[u8] = b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nhello";

fn request(server: SocketAddr, max_response_bytes: usize, timeout: Duration) -> OutboundRequest {
    OutboundRequest {
        method: "GET".into(),
        // A custom port only because the test server cannot bind 443; production URLs
        // never carry one (`net::check_url` refuses them).
        url: format!("https://{HOST}:{}/v1/items?x=1", server.port()),
        host: HostName::new(HOST).expect("host"),
        addresses: vec![server],
        headers: vec![("accept".into(), "text/plain".into())],
        body: Vec::new(),
        max_response_bytes,
        timeout,
        allow_http: false,
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then_some(value.trim())
    })
}

async fn local(identity: Identity, behaviour: Behaviour) -> Server {
    let listener = listen(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .await
        .expect("bind");
    serve(listener, identity, behaviour).await
}

#[tokio::test]
async fn valid_certificates_work_with_the_requested_name() {
    let ca = Authority::new("Corlith Test CA");
    let server = local(ca.leaf(&[HOST], false), Behaviour::Respond(OK)).await;
    let response = fetch_pinned_trusting(
        &request(server.address, 1024, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect("fetches over TLS");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"hello");

    let seen = server.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    // SNI and Host are the requested name, never the pinned address.
    assert_eq!(seen[0].sni.as_deref(), Some(HOST));
    let head = seen[0].head.clone().expect("request head");
    assert!(head.starts_with("GET /v1/items?x=1 HTTP/1.1\r\n"), "{head}");
    assert_eq!(
        header(&head, "host"),
        Some(format!("{HOST}:{}", server.address.port()).as_str())
    );
    assert_eq!(header(&head, "accept"), Some("text/plain"));
}

#[tokio::test]
async fn the_pinned_address_is_the_one_connected_to() {
    // Two servers on the same port of two loopback addresses, both with valid
    // certificates for HOST: only the pinned one may see a connection.
    let ca = Authority::new("Corlith Test CA");
    let second = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    let mut pair = None;
    for _ in 0..20 {
        let Ok(a) = listen(second, 0).await else {
            eprintln!("127.0.0.2 is not available here; skipping the two-address check");
            return;
        };
        let port = a.local_addr().expect("address").port();
        if let Ok(b) = listen(IpAddr::V4(Ipv4Addr::LOCALHOST), port).await {
            pair = Some((a, b));
            break;
        }
    }
    let (a, b) = pair.expect("a port free on both loopback addresses");
    let pinned = serve(a, ca.leaf(&[HOST], false), Behaviour::Respond(OK)).await;
    let decoy = serve(b, ca.leaf(&[HOST], false), Behaviour::Respond(OK)).await;
    assert_eq!(pinned.address.port(), decoy.address.port());

    let response = fetch_pinned_trusting(
        &request(pinned.address, 1024, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect("fetches");
    assert_eq!(response.status, 200);
    assert_eq!(pinned.seen().len(), 1);
    assert!(decoy.seen().is_empty(), "the decoy was contacted");

    fetch_pinned_trusting(
        &request(decoy.address, 1024, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect("fetches");
    assert_eq!(pinned.seen().len(), 1);
    assert_eq!(decoy.seen().len(), 1);
}

#[tokio::test]
async fn certificate_validation_cannot_be_skipped() {
    let ca = Authority::new("Corlith Test CA");
    let stranger = Authority::new("Some Other CA");
    /// A case, the server's identity, the roots trusted besides the system's, and the reason
    /// it is refused for as each platform's verifier words it: Windows names it alone,
    /// elsewhere it is spelled out with the names or times it is about.
    type Case = (
        &'static str,
        Identity,
        Vec<Vec<u8>>,
        &'static [&'static str],
    );
    let cases: Vec<Case> = vec![
        // Signed by a CA nobody trusts.
        (
            "untrusted issuer",
            stranger.leaf(&[HOST], false),
            vec![ca.der()],
            &["UnknownIssuer"],
        ),
        // Valid chain, wrong name.
        (
            "wrong name",
            ca.leaf(&["other.tls-test.example"], false),
            vec![ca.der()],
            &[
                "NotValidForName",
                "certificate not valid for name \"api.tls-test.example\"",
            ],
        ),
        // Valid chain and name, expired.
        (
            "expired",
            ca.leaf(&[HOST], true),
            vec![ca.der()],
            &["Expired", "certificate expired: "],
        ),
        // The test CA is not in the system store: without the test-only root, nothing.
        (
            "system store only",
            ca.leaf(&[HOST], false),
            Vec::new(),
            &["UnknownIssuer"],
        ),
    ];
    for (case, identity, roots, reasons) in cases {
        let server = local(identity, Behaviour::Respond(OK)).await;
        let mut outbound = request(server.address, 1024, Duration::from_secs(5));
        // Even the development flag for plain http does not relax https validation.
        outbound.allow_http = true;
        let result = if roots.is_empty() {
            fetch_pinned(&outbound).await
        } else {
            fetch_pinned_trusting(&outbound, &roots).await
        };
        let error = result.expect_err(case);
        eprintln!("{case}: {error}");
        let message = error.to_string();
        assert!(
            reasons.iter().any(|reason| message.contains(reason)),
            "{case}: {error}"
        );
        // The handshake started (with the right SNI) but no request was ever sent.
        let seen = server.seen();
        assert!(
            seen.iter()
                .all(|seen| seen.head.as_deref().is_none_or(str::is_empty)),
            "{case}: a request reached the server: {seen:?}"
        );
    }
}

#[tokio::test]
async fn redirects_are_not_followed_over_tls() {
    let ca = Authority::new("Corlith Test CA");
    let server = local(
        ca.leaf(&[HOST], false),
        Behaviour::Respond(
            b"HTTP/1.1 301 Moved\r\nlocation: https://169.254.169.254/latest/meta-data\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        ),
    )
    .await;
    let response = fetch_pinned_trusting(
        &request(server.address, 1024, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect("answers");
    assert_eq!(response.status, 301);
    assert_eq!(server.seen().len(), 1);
}

#[tokio::test]
async fn response_size_caps_hold_over_tls() {
    let ca = Authority::new("Corlith Test CA");
    let declared = local(
        ca.leaf(&[HOST], false),
        Behaviour::Respond(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\nconnection: close\r\n\r\n"),
    )
    .await;
    let error = fetch_pinned_trusting(
        &request(declared.address, 10, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect_err("declared length over the cap");
    assert!(error.to_string().contains("exceeds 10 bytes"), "{error}");

    let streamed = local(
        ca.leaf(&[HOST], false),
        Behaviour::Respond(
            b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n8\r\n12345678\r\n8\r\n12345678\r\n0\r\n\r\n",
        ),
    )
    .await;
    let error = fetch_pinned_trusting(
        &request(streamed.address, 10, Duration::from_secs(5)),
        &[ca.der()],
    )
    .await
    .expect_err("streamed body over the cap");
    assert!(error.to_string().contains("exceeds 10 bytes"), "{error}");
}

#[tokio::test]
async fn time_caps_hold_over_tls() {
    let ca = Authority::new("Corlith Test CA");
    for behaviour in [Behaviour::Hang, Behaviour::Mute] {
        let server = local(ca.leaf(&[HOST], false), behaviour).await;
        let started = Instant::now();
        let error = fetch_pinned_trusting(
            &request(server.address, 1024, Duration::from_millis(400)),
            &[ca.der()],
        )
        .await
        .expect_err("times out");
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(350), "{elapsed:?}");
        assert!(elapsed < Duration::from_secs(3), "{elapsed:?}: {error}");
    }
}
