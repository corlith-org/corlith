//! `corlith setup` (ARCHITECTURE "Setting up a new site"): who is let in, what the steps make, and
//! that a site is never set up twice. Every test runs on whichever backend `TEST_DATABASE_URL`
//! selects, in an empty database of its own.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use corlith_cli::setup::{
    self, Answers, Begun, CODE_FILE, DONE_FILE, HOLDER_COOKIE, Open, Place, Taken,
};
use corlith_cli::{Environment, Io};
use corlith_core::settings::Given;
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_kernel::App;
use corlith_kernel::governance::{self, Actor, UserChange, first_run};
use corlith_kernel::tools::OperatorKey;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tower::ServiceExt as _;

const HOST: &str = "127.0.0.1:9123";
const ORIGIN: &str = "http://127.0.0.1:9123";
const PASSWORD: &str = "correct horse battery staple";
/// Longer than any test.
const HOUR: Duration = Duration::from_secs(3600);

/// A folder for a new site and the address of its empty database.
struct Ground {
    dir: tempfile::TempDir,
    url: String,
}

impl Ground {
    async fn new(db: &Db) -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        let vite = dir.path().join("build/.vite");
        std::fs::create_dir_all(&vite).expect("a folder");
        std::fs::write(
            vite.join("manifest.json"),
            r#"{"src/main.tsx":{"file":"assets/main.js","src":"src/main.tsx","isEntry":true}}"#,
        )
        .expect("a manifest");
        let name = corlith_db::testing::database_name(db).await.expect("asks");
        let url = match name {
            Some(name) => {
                let server = corlith_db::testing::test_database_url().expect("a server");
                let (server, _) = server.rsplit_once('/').expect("a path");
                format!("{server}/{name}")
            }
            None => {
                let file = dir.path().join("data/site.db");
                format!("sqlite://{}", file.display().to_string().replace('\\', "/"))
            }
        };
        Self { dir, url }
    }

    /// The site's database, as whoever has its password sees it.
    async fn connect(&self) -> Db {
        let settings = corlith_core::settings::DatabaseSettings {
            url: self.url.clone(),
            max_connections: 1,
            ..Default::default()
        };
        Db::connect(&settings).await.expect("connects")
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("corlith.toml")
    }

    fn plugins(&self) -> PathBuf {
        self.dir.path().join("plugins")
    }

    fn place(&self) -> Place {
        Place {
            settings: self.file(),
            dir: self.plugins(),
        }
    }

    /// What the environment gives besides `more`.
    fn given(&self, more: &str) -> Given {
        let path = |name: &str| {
            let path = self.dir.path().join(name).display().to_string();
            toml::Value::String(path)
        };
        Given::text(&format!(
            "[plugins]\ndir = {}\n[assets]\nbuild_dir = {}\n[storage]\nfiles_dir = {}\n{more}",
            path("plugins"),
            path("build"),
            path("files"),
        ))
    }

    fn begun(&self) -> Begun {
        Begun::new(self.given(""), &self.file()).expect("begins")
    }

    /// With the database named by the environment.
    fn begun_with_database(&self, url: &str) -> Begun {
        let url = toml::Value::String(url.to_owned());
        let given = self.given(&format!(
            "[database]\nurl = {url}\nconnect_timeout_secs = 2\n"
        ));
        Begun::new(given, &self.file()).expect("begins")
    }

    /// The answers of the database step.
    fn database(&self) -> Value {
        if let Some(path) = self.url.strip_prefix("sqlite://") {
            return json!({ "kind": "sqlite", "path": path, "host": "", "port": "", "name": "",
                "user": "", "password": "" });
        }
        let (scheme, rest) = self.url.split_once("://").expect("a scheme");
        let (login, rest) = rest.rsplit_once('@').expect("a login");
        let (user, password) = login.split_once(':').expect("a password");
        let (server, name) = rest.split_once('/').expect("a name");
        let (host, port) = server.split_once(':').expect("a port");
        json!({ "kind": scheme, "path": "", "host": host, "port": port, "name": name,
            "user": user, "password": password })
    }

    fn answers(&self, start: &str) -> Answers {
        serde_json::from_value(json!({
            "language": "en",
            "database": self.database(),
            "site": site_answers(),
            "mail": { "transport": "later" },
            "start": start,
            "administrator": administrator(),
        }))
        .expect("answers")
    }

    async fn set_up(&self, begun: &Begun, answers: Answers) -> (Result<()>, String) {
        let mut out = Vec::new();
        let mut input = "".as_bytes();
        let mut io = Io {
            out: &mut out,
            input: &mut input,
        };
        let env = Environment::default();
        let key = OperatorKey::testing();
        let done = setup::non_interactive(begun, answers, &env, &mut io, &key).await;
        (done, String::from_utf8(out).expect("text"))
    }
}

fn site_answers() -> Value {
    json!({ "name": "Harbour & Sons", "address": ORIGIN, "insecure": false,
        "time_zone": "Europe/Paris", "reached": "direct", "proxy": "" })
}

fn administrator() -> Value {
    json!({ "username": "ada", "email": "ada@example.com", "password": PASSWORD })
}

fn problems(error: Error) -> String {
    match error {
        Error::Validation(errors) => errors.to_string(),
        error => panic!("not a problem with an answer: {error}"),
    }
}

struct Answered {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: String,
}

impl Answered {
    fn header(&self, name: impl header::AsHeaderName) -> &str {
        let value = self.headers.get(name);
        value.map_or("", |value| value.to_str().expect("text"))
    }

    fn is_nothing(&self) -> bool {
        self.status == StatusCode::SERVICE_UNAVAILABLE
            && self.body == "This site is not set up yet.\n"
    }
}

/// Where a browser sends its requests.
#[derive(Clone)]
enum Port {
    /// A router in this process.
    Inside(Router),
    /// A connection of its own for each.
    Wire(SocketAddr),
}

impl From<Router> for Port {
    fn from(router: Router) -> Self {
        Self::Inside(router)
    }
}

/// `body` without the frames of the transfer coding "chunked".
fn whole(mut body: &[u8]) -> Vec<u8> {
    let mut whole = Vec::new();
    loop {
        let end = body.windows(2).position(|two| two == b"\r\n");
        let end = end.expect("a length");
        let length = std::str::from_utf8(&body[..end]).expect("text");
        let length = usize::from_str_radix(length, 16).expect("a number");
        if length == 0 {
            return whole;
        }
        whole.extend_from_slice(&body[end + 2..end + 2 + length]);
        body = &body[end + 2 + length + 2..];
    }
}

/// Send `request` over a new connection and read the answer to its end.
async fn over_the_wire(
    address: SocketAddr,
    request: Request<String>,
) -> axum::http::Response<Vec<u8>> {
    let (parts, body) = request.into_parts();
    let mut text = format!("{} {} HTTP/1.1\r\n", parts.method, parts.uri);
    for (name, value) in &parts.headers {
        text.push_str(&format!("{name}: {}\r\n", value.to_str().expect("text")));
    }
    let length = body.len();
    text.push_str(&format!(
        "content-length: {length}\r\nconnection: close\r\n\r\n{body}"
    ));
    let mut stream = tokio::net::TcpStream::connect(address)
        .await
        .expect("connects");
    stream.write_all(text.as_bytes()).await.expect("sent");
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await.expect("answered");
    let end = answer.windows(4).position(|four| four == b"\r\n\r\n");
    let (head, body) = answer.split_at(end.expect("headers") + 4);
    let head = std::str::from_utf8(head).expect("text");
    let mut lines = head.lines();
    let status = lines.next().and_then(|line| line.split(' ').nth(1));
    let mut response = axum::http::Response::builder().status(status.expect("a status"));
    for line in lines.filter(|line| !line.is_empty()) {
        let (name, value) = line.split_once(": ").expect("a header");
        response = response.header(name, value);
    }
    let chunked = response
        .headers_ref()
        .is_some_and(|headers| headers.contains_key(header::TRANSFER_ENCODING));
    let body = if chunked { whole(body) } else { body.to_vec() };
    response.body(body).expect("an answer")
}

/// A browser, with its cookies.
struct Browser {
    port: Port,
    peer: SocketAddr,
    /// What it calls the server.
    host: String,
    cookies: Vec<(String, String)>,
}

impl Browser {
    fn new(port: Router) -> Self {
        Self::at(port, "203.0.113.5:40000")
    }

    fn at(port: Router, peer: &str) -> Self {
        Self {
            port: port.into(),
            peer: peer.parse().expect("an address"),
            host: HOST.to_owned(),
            cookies: Vec::new(),
        }
    }

    fn on_the_wire(address: SocketAddr) -> Self {
        Self {
            port: Port::Wire(address),
            peer: address,
            host: address.to_string(),
            cookies: Vec::new(),
        }
    }

    fn origin(&self) -> String {
        format!("http://{}", self.host)
    }

    fn cookie(&self, name: &str) -> Option<&str> {
        let found = self.cookies.iter().find(|(known, _)| known == name);
        found.map(|(_, value)| value.as_str())
    }

    async fn send(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> Answered {
        let mut request = Request::builder().method(method).uri(path);
        if !headers.iter().any(|(name, _)| *name == "host") {
            request = request.header("host", self.host.as_str());
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if !self.cookies.is_empty() {
            let cookies: Vec<String> = self
                .cookies
                .iter()
                .map(|(name, value)| format!("{name}={value}"))
                .collect();
            request = request.header("cookie", cookies.join("; "));
        }
        let request = request
            .extension(ConnectInfo(self.peer))
            .body(body.to_owned())
            .expect("a request");
        let (parts, bytes) = match self.port.clone() {
            Port::Inside(router) => {
                let Ok(response) = router.oneshot(request.map(Body::from)).await;
                let (parts, body) = response.into_parts();
                let bytes = axum::body::to_bytes(body, usize::MAX).await;
                (parts, bytes.expect("a body").to_vec())
            }
            Port::Wire(address) => over_the_wire(address, request).await.into_parts(),
        };
        for cookie in parts.headers.get_all(header::SET_COOKIE) {
            let cookie = cookie.to_str().expect("text");
            let (pair, rest) = cookie.split_once(';').unwrap_or((cookie, ""));
            let (name, value) = pair.split_once('=').expect("a cookie");
            self.cookies.retain(|(known, _)| known != name);
            if !rest.contains("Max-Age=0") {
                self.cookies.push((name.to_owned(), value.to_owned()));
            }
        }
        Answered {
            status: parts.status,
            headers: parts.headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    async fn get(&mut self, path: &str) -> Answered {
        self.send("GET", path, &[], "").await
    }

    async fn give(&mut self, code: &str) -> Answered {
        self.give_with(code, &[]).await
    }

    async fn give_with(&mut self, code: &str, more: &[(&str, &str)]) -> Answered {
        let origin = self.origin();
        let mut headers = vec![("content-type", "application/x-www-form-urlencoded")];
        if !more.iter().any(|(name, _)| *name == "origin") {
            headers.push(("origin", origin.as_str()));
        }
        headers.extend(more);
        self.send("POST", "/setup/code", &headers, &format!("code={code}"))
            .await
    }

    /// Send a step as the page's form does.
    async fn step(&mut self, step: &str, answers: &Value) -> Answered {
        let xsrf = self.cookie("XSRF-TOKEN").unwrap_or_default().to_owned();
        let origin = self.origin();
        let headers = [
            ("origin", origin.as_str()),
            ("referer", origin.as_str()),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-inertia", "true"),
            ("x-xsrf-token", xsrf.as_str()),
        ];
        self.send(
            "POST",
            &format!("/setup/{step}"),
            &headers,
            &answers.to_string(),
        )
        .await
    }

    /// The step on the screen and what the page was given.
    async fn page(&mut self) -> Value {
        let page = self.get("/setup").await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.body);
        page_of(&page.body)
    }
}

/// The page object of an HTML page.
fn page_of(html: &str) -> Value {
    let (_, rest) = html.split_once("data-page=\"app\"").expect("a page");
    let (_, rest) = rest.split_once('>').expect("a tag");
    let (page, _) = rest.split_once("</script>").expect("its end");
    serde_json::from_str(page).expect("a page object")
}

fn code(ground: &Ground) -> String {
    let code = std::fs::read_to_string(ground.plugins().join(CODE_FILE)).expect("a code");
    code.trim().to_owned()
}

fn open(ground: &Ground) -> Open {
    Open::new(ground.begun(), &[]).expect("opens")
}

/// Answer every step but the last; the site's address is the browser's.
async fn answer(browser: &mut Browser, ground: &Ground, language: &str, start: &str) {
    let address = browser.origin();
    answer_for(browser, ground, language, start, &address).await;
}

async fn answer_for(
    browser: &mut Browser,
    ground: &Ground,
    language: &str,
    start: &str,
    address: &str,
) {
    let mut site = site_answers();
    site["address"] = json!(address);
    let mail = json!({ "transport": "later", "host": "", "port": "", "tls": "start_tls",
        "username": "", "password": "", "from": "" });
    for (step, answers) in [
        ("language", json!({ "language": language })),
        ("database", ground.database()),
        ("site", site),
        ("mail", mail),
        ("start", json!({ "start": start })),
    ] {
        assert_eq!(browser.page().await["props"]["step"], step);
        let taken = browser.step(step, &answers).await;
        assert_eq!(taken.status, StatusCode::FOUND, "{step}: {}", taken.body);
    }
    assert_eq!(browser.page().await["props"]["step"], "administrator");
}

#[corlith_db::test]
async fn a_site_is_set_up_in_the_browser(db: Db) {
    let ground = Ground::new(&db).await;
    let mut open = open(&ground);
    let mut browser = Browser::new(open.router());
    let let_in = browser.give(&code(&ground)).await;
    assert_eq!(let_in.status, StatusCode::SEE_OTHER, "{}", let_in.body);
    answer(&mut browser, &ground, "fr", "example").await;

    let env = Environment::default();
    let key = OperatorKey::testing();
    let last = administrator();
    let (app, finished) = tokio::join!(open.work(&env, &key), browser.step("administrator", &last));
    let app: App = app.expect("a site");
    // An address outside the page: the browser loads it whole.
    assert_eq!(finished.status, StatusCode::CONFLICT, "{}", finished.body);
    assert_eq!(finished.header("x-inertia-location"), "/admin");
    assert_eq!(
        browser.cookie(HOLDER_COOKIE),
        None,
        "the setup's own is gone"
    );

    // Signed in, and told what is left. What still arrives at the setup is the site's already.
    for port in [open.router(), app.router()] {
        browser.port = port.into();
        let admin = browser.get("/admin").await;
        assert_eq!(admin.status, StatusCode::OK, "{}", admin.body);
        let page = page_of(&admin.body);
        assert_eq!(page["component"], "Admin/Dashboard");
        assert_eq!(page["props"]["auth"]["user"]["username"], "ada");
        assert_eq!(page["props"]["auth"]["is_admin"], true);
        assert_eq!(page["props"]["site"]["name"], "Harbour & Sons");
        assert_eq!(page["props"]["site"]["time_zone"], "Europe/Paris");
        assert_eq!(page["props"]["language"]["code"], "fr");
        assert_eq!(page["props"]["first_steps"], json!(["two_step", "mail"]));
        assert_eq!(page["props"]["stats"]["content"], 8);
    }

    let text = std::fs::read_to_string(ground.file()).expect("the settings file");
    assert!(!text.contains(PASSWORD), "{text}");
    let written = ground.given(&text_without_plugins(&text));
    let settings = written.draft().expect("settings");
    assert_eq!(settings.database.url, ground.url);
    assert_eq!(settings.app.name, "Harbour & Sons");
    assert!(text.contains("ledger_key"), "{text}");
    // BN8: also at an address of this machine alone it is a site for production.
    assert!(settings.app.environment.is_production(), "{text}");
    assert!(settings.app.allow_insecure_base_url, "{text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(ground.file())
            .expect("there")
            .permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }
    // No code, no trace of the run, and no way back.
    let left: Vec<String> = std::fs::read_dir(ground.plugins())
        .expect("the folder")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with(".set"))
        .collect();
    assert_eq!(left, [DONE_FILE]);
    let taken = ground.begun().taken().await.expect("looks");
    assert!(taken.is_some());
}

/// The last step sent twice, and an answer changed under the work: one site, with the first answers.
#[corlith_db::test]
async fn one_piece_of_work_runs_at_a_time(db: Db) {
    let ground = Ground::new(&db).await;
    let mut open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    answer(&mut browser, &ground, "en", "empty").await;
    let mut tab = Browser::new(open.router());
    tab.cookies.clone_from(&browser.cookies);

    let env = Environment::default();
    let key = OperatorKey::testing();
    let last = administrator();
    let meanwhile = async {
        while tab.page().await["props"]["busy"] != true {
            tokio::task::yield_now().await;
        }
        let french = json!({ "language": "fr" });
        for (step, answers) in [("language", &french), ("administrator", &last)] {
            tab.step(step, answers).await;
            let page = tab.page().await;
            let said = page["props"]["errors"]["form"].as_str().unwrap_or_default();
            assert!(said.contains("at this moment"), "{step}: {page}");
        }
        open.work(&env, &key).await
    };
    let (finished, app) = tokio::join!(browser.step("administrator", &last), meanwhile);
    app.expect("a site");
    assert_eq!(finished.header("x-inertia-location"), "/admin");
    let admin = page_of(&browser.get("/admin").await.body);
    assert_eq!(admin["props"]["language"]["code"], "en", "the first answer");
}

/// `text` without the table that `Ground::given` has as well.
fn text_without_plugins(text: &str) -> String {
    let mut table: toml::Table = toml::from_str(text).expect("TOML");
    table.remove("plugins");
    toml::to_string(&table).expect("TOML")
}

#[corlith_db::test]
async fn before_the_code_the_port_says_nothing(db: Db) {
    let ground = Ground::new(&db).await;
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    for path in [
        "/",
        "/healthz",
        "/login",
        "/admin",
        "/setup/",
        "/setup/state",
        "/setup/site",
        "/setup/code",
        "/build/.vite/manifest.json",
        "/build/assets/main.js",
        "/interface/en/admin.0000000000000000.json",
        "/api/v1",
    ] {
        let answer = browser.get(path).await;
        assert!(
            answer.is_nothing(),
            "{path}: {} {}",
            answer.status,
            answer.body
        );
        assert_eq!(answer.header("cache-control"), "no-store", "{path}");
        assert!(answer.headers.get(header::SERVER).is_none(), "{path}");
        assert!(answer.headers.get(header::SET_COOKIE).is_none(), "{path}");
        assert!(browser.step("site", &site_answers()).await.status.as_u16() >= 400);
    }
    let page = browser.get("/setup").await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Setup code") && !page.body.contains("<script"));
    assert!(!page.body.contains(&code(&ground)));
    assert!(!page.body.contains(&ground.dir.path().display().to_string()));
    let policy = page.header("content-security-policy");
    assert!(policy.contains("frame-ancestors 'none'") && policy.contains("default-src 'none'"));
    let french = browser
        .send(
            "GET",
            "/setup",
            &[("accept-language", "de, fr-CA;q=0.8, en")],
            "",
        )
        .await;
    assert!(french.body.contains("lang=\"fr\"") && french.body.contains("Installer votre site"));
}

#[corlith_db::test]
async fn only_the_code_from_the_setups_own_page_lets_in(db: Db) {
    let ground = Ground::new(&db).await;
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    let right = format!("code={}", code(&ground));
    let form = ("content-type", "application/x-www-form-urlencoded");

    // DNS rebinding: a name that points here.
    let evil = [
        ("host", "evil.example"),
        ("origin", "http://evil.example"),
        form,
    ];
    assert!(
        browser
            .send("POST", "/setup/code", &evil, &right)
            .await
            .is_nothing()
    );
    assert!(
        browser
            .send("GET", "/setup", &evil[..1], "")
            .await
            .is_nothing()
    );
    // Another page in the operator's browser.
    for foreign in [vec![("origin", "http://evil.example"), form], vec![form]] {
        let answer = browser.send("POST", "/setup/code", &foreign, &right).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
    }
    assert_eq!(browser.cookie(HOLDER_COOKIE), None);

    let wrong = browser.give("AAAA-AAAA-AAAA-AAAA").await;
    assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(wrong.body.contains("aria-invalid=\"true\""));
    assert!(
        wrong
            .body
            .contains("aria-describedby=\"code-help code-error\"")
    );

    let first = code(&ground);
    let let_in = browser.give(&first).await;
    assert_eq!(let_in.status, StatusCode::SEE_OTHER);
    let cookie = let_in.header(header::SET_COOKIE);
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"),
        "{cookie}"
    );
    browser.page().await;

    // BN5: it was used up, and there is no other one until that browser asks for it.
    let mut other = Browser::at(open.router(), "203.0.113.6:40000");
    let again = other.give(&first).await;
    assert_eq!(again.status, StatusCode::UNPROCESSABLE_ENTITY);
    let page = other.get("/setup").await;
    assert!(
        page.body.contains("Another browser is setting"),
        "{}",
        page.body
    );
    assert!(!ground.plugins().join(CODE_FILE).exists());
    let forged = other.step("take-over", &json!({})).await;
    assert_eq!(forged.header("x-inertia-location"), "/setup");
    assert!(!ground.plugins().join(CODE_FILE).exists());
    assert_eq!(browser.page().await["props"]["take_over"], false);
    let asked = browser.step("take-over", &json!({})).await;
    assert_eq!(asked.status, StatusCode::FOUND, "{}", asked.body);
    let page = browser.page().await;
    assert_eq!(page["props"]["take_over"], true);
    assert!(!page.to_string().contains(&code(&ground)));
    assert_ne!(code(&ground), first);
    assert_eq!(
        other.give(&code(&ground)).await.status,
        StatusCode::SEE_OTHER
    );
    other.page().await;
    let page = browser.get("/setup").await;
    assert!(page.body.contains("Setup code") && !page.body.contains("data-page"));
    let sent = browser.step("language", &json!({ "language": "en" })).await;
    assert_eq!(sent.header("x-inertia-location"), "/setup");
    let forged = [("cookie", "corlith_setup=")];
    let mut none = Browser::new(open.router());
    assert!(
        none.send("GET", "/setup/state", &forged, "")
            .await
            .is_nothing()
    );
}

#[corlith_db::test]
async fn a_client_that_guesses_is_shut_out(db: Db) {
    let ground = Ground::new(&db).await;
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    for _ in 0..5 {
        let wrong = browser.give("AAAA-AAAA-AAAA-AAAA").await;
        assert_eq!(wrong.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let right = browser.give(&code(&ground)).await;
    assert_eq!(right.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(!right.header(header::RETRY_AFTER).is_empty());
    // A header anybody can send makes nobody somebody else.
    let headers = [
        ("origin", ORIGIN),
        ("content-type", "application/x-www-form-urlencoded"),
        ("x-forwarded-for", "198.51.100.9"),
    ];
    let body = format!("code={}", code(&ground));
    let forwarded = browser.send("POST", "/setup/code", &headers, &body).await;
    assert_eq!(forwarded.status, StatusCode::TOO_MANY_REQUESTS);
    let mut other = Browser::at(open.router(), "203.0.113.6:40000");
    assert_eq!(
        other.give(&code(&ground)).await.status,
        StatusCode::SEE_OTHER
    );
}

/// BN5: a browser that went away does not keep the operator out, and one that is back is not
/// replaced.
#[corlith_db::test]
async fn another_browser_takes_over_from_a_silent_one(db: Db) {
    let ground = Ground::new(&db).await;
    let silence = Duration::from_millis(300);
    let open = Open::with_silence(ground.begun(), &[], silence).expect("opens");
    let there = || ground.plugins().join(CODE_FILE).exists();
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    let mut other = Browser::at(open.router(), "203.0.113.6:40000");

    tokio::time::sleep(silence).await;
    assert!(!there(), "nobody needs one yet");
    let page = other.get("/setup").await;
    assert!(page.body.contains("output of the command"), "{}", page.body);
    let unasked = code(&ground);
    browser.page().await;
    assert!(!there(), "it is back");
    let late = other.give(&unasked).await;
    assert_eq!(late.status, StatusCode::UNPROCESSABLE_ENTITY);

    tokio::time::sleep(silence).await;
    other.get("/setup").await;
    let taken = other.give(&code(&ground)).await;
    assert_eq!(taken.status, StatusCode::SEE_OTHER);
    let page = browser.get("/setup").await;
    assert!(!page.body.contains("data-page"));
}

/// BN4: strangers behind a proxy on the same machine use up its attempts, and the operator, who is
/// on that machine or comes through a tunnel, gets in.
#[corlith_db::test]
async fn whoever_is_on_the_server_is_never_shut_out(db: Db) {
    let ground = Ground::new(&db).await;
    let open = open(&ground);
    let mut proxy = Browser::at(open.router(), "127.0.0.1:40000");
    let handed_on = [("x-forwarded-for", "198.51.100.9")];
    for _ in 0..5 {
        proxy.give_with("AAAA-AAAA-AAAA-AAAA", &handed_on).await;
    }
    let right = code(&ground);
    for sign in ["x-forwarded-for", "forwarded", "x-real-ip", "via"] {
        let shut_out = proxy.give_with(&right, &[(sign, "127.0.0.1")]).await;
        assert_eq!(shut_out.status, StatusCode::TOO_MANY_REQUESTS, "{sign}");
    }
    let wrong = proxy.give("AAAA-AAAA-AAAA-AAAA").await;
    assert_eq!(wrong.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(proxy.give(&right).await.status, StatusCode::SEE_OTHER);
}

/// A proxy that is named tells the visitors apart, and `--host` the name it is reached under.
#[corlith_db::test]
async fn a_named_proxy_and_a_named_host_are_believed(db: Db) {
    let ground = Ground::new(&db).await;
    let given = ground.given("[http]\ntrusted_proxies = [\"203.0.113.5\"]\n");
    let begun = Begun::new(given, &ground.file()).expect("begins");
    let open = Open::new(begun, &["cms.example.com".to_owned()]).expect("opens");
    let mut browser = Browser::new(open.router());
    let from = |ip: &'static str| {
        [
            ("host", "cms.example.com"),
            ("origin", "https://cms.example.com"),
            ("x-forwarded-for", ip),
        ]
    };
    for _ in 0..5 {
        browser.give_with("AAAA", &from("198.51.100.9")).await;
    }
    let right = code(&ground);
    let guesser = browser.give_with(&right, &from("198.51.100.9")).await;
    assert_eq!(guesser.status, StatusCode::TOO_MANY_REQUESTS);
    // BN3: the name alone is not the setup's page.
    let mut elsewhere = from("198.51.100.7");
    elsewhere[1].1 = "http://cms.example.com:9999";
    let refused = browser.give_with(&right, &elsewhere).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    let let_in = browser.give_with(&right, &from("198.51.100.7")).await;
    assert_eq!(let_in.status, StatusCode::SEE_OTHER);
    assert!(let_in.header(header::SET_COOKIE).contains("Secure"));
}

/// BN9: a browser at another address than the site's is sent to its login page, without a token.
#[corlith_db::test]
async fn at_another_address_the_administrator_logs_in(db: Db) {
    let ground = Ground::new(&db).await;
    let mut open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    let address = "https://cms.example.com";
    answer_for(&mut browser, &ground, "en", "empty", address).await;
    let env = Environment::default();
    let key = OperatorKey::testing();

    // What stops the last step says nothing of the password.
    std::fs::write(ground.file(), "[app]\nname = \"Mine\"\n").expect("written");
    let last = administrator();
    let short = json!({ "username": "ada", "email": "ada@example.com", "password": "geheim" });
    let refused = browser.step("administrator", &short).await;
    let page = browser.page().await;
    assert!(page["props"]["errors"]["administrator.password"].is_string());
    assert!(!refused.body.contains("geheim") && !page.to_string().contains("geheim"));
    let stopped = async {
        let refused = browser.step("administrator", &last).await;
        (refused, browser.page().await)
    };
    let (refused, page) = tokio::select! {
        stopped = stopped => stopped,
        app = open.work(&env, &key) => panic!("a site: {}", app.is_ok()),
    };
    let said = page["props"]["errors"]["form"].as_str().expect("said");
    assert!(said.contains("is there already"), "{said}");
    assert!(!refused.body.contains(PASSWORD) && !page.to_string().contains(PASSWORD));
    std::fs::remove_file(ground.file()).expect("removed");

    let (app, finished) = tokio::join!(open.work(&env, &key), browser.step("administrator", &last));
    let app = app.expect("a site");
    let location = finished.header("x-inertia-location");
    assert_eq!(location, "https://cms.example.com/login");
    assert!(
        browser
            .cookies
            .iter()
            .all(|(name, _)| name != HOLDER_COOKIE)
    );
    let links = "DELETE FROM user_tokens";
    drop(app);
    let links = corlith_db::testing::execute_raw(&ground.connect().await, links).await;
    assert_eq!(links.expect("asks"), 0, "no link was made");
}

#[corlith_db::test]
async fn a_step_is_taken_only_from_its_own_page_and_checked(db: Db) {
    let ground = Ground::new(&db).await;
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    browser.page().await;
    let xsrf = browser.cookie("XSRF-TOKEN").expect("a token").to_owned();
    let body = json!({ "language": "en" }).to_string();
    let json = ("content-type", "application/json");
    let token = ("x-xsrf-token", xsrf.as_str());
    for refused in [
        vec![("origin", "http://evil.example"), json, token],
        vec![
            ("origin", ORIGIN),
            ("sec-fetch-site", "cross-site"),
            json,
            token,
        ],
        vec![json, token],
        vec![("origin", ORIGIN), json],
    ] {
        let answer = browser
            .send("POST", "/setup/language", &refused, &body)
            .await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{refused:?}");
    }
    assert_eq!(browser.page().await["props"]["step"], "language");
    browser.step("language", &json!({ "language": "en" })).await;

    // What is wrong with an answer stands at that answer.
    let nowhere = json!({ "kind": "postgres", "path": "", "host": "", "port": "x", "name": "a",
        "user": "b", "password": "geheim" });
    browser.step("database", &nowhere).await;
    let page = browser.page().await;
    let errors = &page["props"]["errors"];
    assert!(errors["database.host"].is_string() && errors["database.port"].is_string());
    assert!(!page.to_string().contains("geheim"), "{page}");
    // A step ahead of the first unanswered one is not shown, and the last one does nothing yet.
    let ahead = browser.get("/setup?step=administrator").await;
    assert_eq!(page_of(&ahead.body)["props"]["step"], "database");
    let early = browser.step("administrator", &administrator()).await;
    assert_eq!(early.status, StatusCode::FOUND);
    assert!(!ground.file().exists());
}

#[corlith_db::test]
async fn a_password_that_was_given_is_not_shown_again(db: Db) {
    let ground = Ground::new(&db).await;
    if ground.url.starts_with("sqlite:") {
        return;
    }
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    browser.page().await;
    browser.step("language", &json!({ "language": "en" })).await;

    let mut wrong = ground.database();
    wrong["password"] = json!("nicht-geheim");
    browser.step("database", &wrong).await;
    let page = browser.page().await;
    let said = page["props"]["errors"]["database.user"]
        .as_str()
        .expect("said");
    assert!(said.contains("does not accept"), "{page}");
    let mut wrong = ground.database();
    wrong["name"] = json!("no_such_database_here");
    browser.step("database", &wrong).await;
    let page = browser.page().await;
    assert!(
        page["props"]["errors"]["database.name"].is_string(),
        "{page}"
    );

    let taken = browser.step("database", &ground.database()).await;
    assert_eq!(taken.status, StatusCode::FOUND);
    let page = browser.get("/setup?step=database").await;
    let page = page_of(&page.body);
    assert_eq!(page["props"]["answers"]["has_password"], true);
    assert!(page["props"]["answers"].get("password").is_none());
    // Left empty it stays, for the same server only.
    let mut kept = ground.database();
    kept["password"] = json!("");
    browser.step("database", &kept).await;
    assert_eq!(browser.page().await["props"]["step"], "site");
    kept["host"] = json!("localhost");
    browser.step("database", &kept).await;
    let page = browser.page().await;
    assert!(
        page["props"]["errors"]["database.user"].is_string(),
        "{page}"
    );
}

#[corlith_db::test]
async fn a_script_sets_up_the_same_site_once(db: Db) {
    let ground = Ground::new(&db).await;
    let (done, said) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    done.expect("a site");
    assert!(said.contains("ada is its administrator"), "{said}");
    let before = std::fs::read_to_string(ground.file()).expect("settings");
    let (again, said) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    again.expect("nothing to do is no failure");
    assert!(
        said.contains("already") && said.contains("Nothing was changed"),
        "{said}"
    );
    assert_eq!(
        std::fs::read_to_string(ground.file()).expect("settings"),
        before
    );
}

/// Whatever is lost of a site, setup does not open again in its database. (With both files lost and
/// a database only the answers named, the command cannot know the site: it opens for a new one.)
#[corlith_db::test]
async fn a_site_never_falls_back_into_setup(db: Db) {
    let ground = Ground::new(&db).await;
    let (done, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    done.expect("a site");
    // The settings file.
    std::fs::remove_file(ground.file()).expect("removed");
    assert!(
        ground.begun().taken().await.expect("looks").is_some(),
        "the record"
    );
    // The record as well: the database says so.
    std::fs::remove_file(ground.plugins().join(DONE_FILE)).expect("removed");
    let named = ground.begun_with_database(&ground.url);
    assert!(
        named.taken().await.expect("looks").is_some(),
        "the database"
    );
    // Somebody who types that database into a new setup.
    let (refused, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    refused.expect("BN2: its database says that there is a site");
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    browser.page().await;
    browser.step("language", &json!({ "language": "en" })).await;
    browser.step("database", &ground.database()).await;
    let page = browser.page().await;
    let said = page["props"]["errors"]["database.kind"].as_str();
    assert!(
        said.is_some_and(|said| said.contains("in use already")),
        "{page}"
    );
    drop(open);
    // A database that does not answer may be the site's.
    let silent = ground.begun_with_database("postgres://a:b@127.0.0.1:1/site");
    silent.taken().await.expect_err("nobody can say");
    // A server that finds an account writes the record again.
    let mut settings = ground.given("").draft().expect("settings");
    settings.database.url.clone_from(&ground.url);
    let env = Environment {
        settings,
        ..Environment::default()
    };
    let site = env.setup().await.expect("the site");
    assert!(setup::note(site.context(), &ground.file()).await);
    assert!(ground.plugins().join(DONE_FILE).exists());
}

/// BN2: a setup that was stopped and whose files are gone, or a site whose accounts are, is not a
/// site that is set up.
#[corlith_db::test]
async fn a_database_in_use_without_an_account_is_no_success(db: Db) {
    let ground = Ground::new(&db).await;
    let mut settings = ground.given("").draft().expect("settings");
    settings.database.url.clone_from(&ground.url);
    std::fs::create_dir_all(ground.dir.path().join("data")).expect("a folder");
    let env = Environment {
        settings,
        ..Environment::default()
    };
    let site = env.setup().await.expect("tables");
    let open_to_setup = setup::advice(site.context(), &ground.file()).await;
    assert!(
        open_to_setup.contains("run `corlith setup`"),
        "{open_to_setup}"
    );
    let operator = Actor::operator(&OperatorKey::testing());
    first_run::begin(site.context(), &operator, "lost")
        .await
        .expect("claims");

    let (refused, said) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    let refused = refused.expect_err("nobody can sign in").to_string();
    assert!(refused.contains("corlith user create"), "{refused}");
    assert!(!said.contains("set up already"), "{said}");
    let named = ground.begun_with_database(&ground.url);
    let taken = named.taken().await.expect("looks");
    assert_eq!(taken, Some(Taken::NoAccount));
    let advice = setup::advice(site.context(), &ground.file()).await;
    assert!(advice.contains("does not open"), "{advice}");

    // The record alone does not make it one either.
    std::fs::create_dir_all(ground.plugins()).expect("a folder");
    std::fs::write(ground.plugins().join(DONE_FILE), "").expect("written");
    let mut answers = ground.answers("empty");
    answers.database.kind = "sqlite".into();
    answers.database.path = ground.dir.path().join("new.db").display().to_string();
    let (refused, _) = ground.set_up(&ground.begun(), answers).await;
    let refused = refused.expect_err("no account").to_string();
    assert!(refused.contains("there is no account"), "{refused}");
}

/// The gate itself: one setup has the site, and only until there is an account.
#[corlith_db::test]
async fn one_setup_has_the_site_until_there_is_an_account(db: Db) {
    let ground = Ground::new(&db).await;
    let mut settings = ground.given("").draft().expect("settings");
    settings.database.url.clone_from(&ground.url);
    std::fs::create_dir_all(ground.dir.path().join("data")).expect("a folder");
    let env = Environment {
        settings,
        ..Environment::default()
    };
    let site = env.setup().await.expect("tables");
    let ctx = site.context();
    assert!(!setup::note(ctx, &ground.file()).await, "nobody is there");
    let operator = Actor::operator(&OperatorKey::testing());
    let change = |name: &str| UserChange {
        username: name.into(),
        email: format!("{name}@example.com"),
        status: corlith_auth::UserStatus::Pending,
        roles: Vec::new(),
        password: Some(PASSWORD.into()),
    };
    let early = first_run::create_administrator(ctx, &operator, "one", change("ada")).await;
    assert!(matches!(early, Err(Error::Conflict(_))), "not claimed");
    first_run::begin(ctx, &operator, "one")
        .await
        .expect("claims");
    first_run::begin(ctx, &operator, "one")
        .await
        .expect("goes on");
    let other = first_run::begin(ctx, &operator, "two").await;
    assert!(matches!(other, Err(Error::Conflict(_))));
    let other = first_run::create_administrator(ctx, &operator, "two", change("eve")).await;
    assert!(matches!(other, Err(Error::Conflict(_))));
    let administrator = corlith_auth::Principal {
        is_admin: true,
        ..corlith_auth::Principal::default()
    };
    for actor in [Actor::testing_system(), Actor::principal(&administrator)] {
        let refused = first_run::begin(ctx, &actor, "one").await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{refused:?}"
        );
        let refused = first_run::create_administrator(ctx, &actor, "one", change("eve")).await;
        assert!(
            matches!(refused, Err(Error::AccessDenied(_))),
            "{refused:?}"
        );
    }

    let ada = first_run::create_administrator(ctx, &operator, "one", change("ada")).await;
    let ada = ada.expect("the first");
    assert_eq!(ada.status, corlith_auth::UserStatus::Active);
    let second = first_run::create_administrator(ctx, &operator, "one", change("eve")).await;
    assert!(matches!(second, Err(Error::Conflict(_))));
    let begun = first_run::begin(ctx, &operator, "one").await;
    assert!(matches!(begun, Err(Error::Conflict(_))));
    assert!(first_run::set_up_at(ctx).await.expect("reads").is_some());
    // BN13: with the accounts gone the setup that ended stays ended.
    for table in ["user_roles", "users"] {
        let gone = format!("DELETE FROM {table}");
        let gone = corlith_db::testing::execute_raw(&ground.connect().await, &gone).await;
        assert_eq!(gone.expect("deletes"), 1, "{table}");
    }
    let begun = first_run::begin(ctx, &operator, "one").await;
    let said = begun.expect_err("ended").to_string();
    assert!(said.contains("set up before"), "{said}");
    let third = first_run::create_administrator(ctx, &operator, "one", change("eve")).await;
    assert!(matches!(third, Err(Error::Conflict(_))));
    let audit = governance::audit_log(
        ctx,
        &governance::AuditQuery {
            limit: 100,
            ..governance::AuditQuery::default()
        },
    )
    .await;
    let audit = format!("{:?}", audit.expect("the audit log"));
    assert!(
        audit.contains("site.setup") && audit.contains("user.create"),
        "{audit}"
    );
    assert!(!audit.contains(PASSWORD));
}

/// Stopped after its settings file and before its administrator, it goes on where it was.
#[corlith_db::test]
async fn a_setup_that_was_stopped_goes_on(db: Db) {
    let ground = Ground::new(&db).await;
    let begun = ground.begun();
    let made = ground
        .answers("example")
        .settings(&begun)
        .expect("settings");
    let place = ground.place();
    let run = place.begin(None).expect("begins");
    std::fs::create_dir_all(ground.dir.path().join("data")).expect("a folder");
    let env = Environment {
        settings: made.settings,
        ..Environment::default()
    };
    let site = env.setup().await.expect("tables");
    let operator = Actor::operator(&OperatorKey::testing());
    first_run::begin(site.context(), &operator, &run)
        .await
        .expect("claims");
    place.write_settings(&made.text).expect("written");
    drop(site);

    // What the file has is not asked again, and its key is not replaced.
    let text = std::fs::read_to_string(ground.file()).expect("settings");
    let given = ground.given(&text_without_plugins(&text));
    let begun = Begun::new(given, &ground.file()).expect("begins");
    assert_eq!(begun.taken().await.expect("looks"), None);
    let open = Open::new(begun, &[]).expect("opens");
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    let steps = browser.page().await["props"]["steps"].to_string();
    assert!(
        !steps.contains("database") && steps.contains("administrator"),
        "{steps}"
    );
    drop(open);

    let given = ground.given(&text_without_plugins(&text));
    let begun = Begun::new(given, &ground.file()).expect("begins");
    let mut answers = ground.answers("empty");
    answers.database = setup::Answers::default().database;
    let (done, _) = ground.set_up(&begun, answers).await;
    done.expect("a site");
    let after = std::fs::read_to_string(ground.file()).expect("settings");
    let key = |text: &str| {
        let line = text.lines().find(|line| line.starts_with("ledger_key"));
        line.map(str::to_owned)
    };
    assert_eq!(key(&after), key(&text));
    assert!(after.contains("Harbour & Sons"), "{after}");
}

/// Each ends in words, and leaves nothing that looks finished.
#[corlith_db::test]
async fn what_cannot_be_done_is_said_and_leaves_nothing(db: Db) {
    let ground = Ground::new(&db).await;
    let nothing = |ground: &Ground| {
        assert!(!ground.plugins().join(DONE_FILE).exists());
    };
    // A settings file somebody wrote.
    std::fs::write(ground.file(), "[app]\nname = \"Mine\"\n").expect("written");
    let (refused, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    let said = refused.expect_err("never written over").to_string();
    assert!(said.contains("never changes a settings file"), "{said}");
    let kept = std::fs::read_to_string(ground.file()).expect("settings");
    assert!(kept.contains("Mine"));
    std::fs::remove_file(ground.file()).expect("removed");
    nothing(&ground);

    // A folder that cannot be written: here, one that is a file.
    std::fs::write(ground.dir.path().join("closed"), "").expect("written");
    let settings = ground.dir.path().join("closed/corlith.toml");
    let begun = Begun::new(ground.given(""), &settings).expect("begins");
    let (refused, _) = ground.set_up(&begun, ground.answers("empty")).await;
    let said = problems(refused.expect_err("cannot write"));
    assert!(said.contains("cannot write in the folder"), "{said}");
    assert!(
        db.table_names().await.expect("tables").is_empty(),
        "nothing was begun"
    );
    nothing(&ground);

    // Every wrong answer at once, each at its place.
    let mut answers = ground.answers("nonsense");
    answers.site.address = "http://example.com".into();
    answers.site.time_zone = "Mars/Olympus".into();
    answers.administrator.password = "short".into();
    let (refused, _) = ground.set_up(&ground.begun(), answers).await;
    let said = problems(refused.expect_err("wrong answers"));
    for key in [
        "start",
        "site.insecure",
        "site.time_zone",
        "administrator.password",
    ] {
        assert!(said.contains(key), "{key}: {said}");
    }
    assert!(!ground.file().exists());

    // BN6: the step looks, and makes no folder: only the last one does.
    let open = open(&ground);
    let mut browser = Browser::new(open.router());
    browser.give(&code(&ground)).await;
    browser.page().await;
    browser.step("language", &json!({ "language": "en" })).await;
    let far = ground.dir.path().join("a/b/site.db").display().to_string();
    let mut file = json!({ "kind": "sqlite", "path": far, "host": "", "port": "", "name": "",
        "user": "", "password": "" });
    browser.step("database", &file).await;
    assert_eq!(browser.page().await["props"]["step"], "site");
    assert!(!ground.dir.path().join("a").exists());
    let under_a_file = ground.dir.path().join("closed/site.db");
    file["path"] = json!(under_a_file.display().to_string());
    browser.step("database", &file).await;
    let page = browser.page().await;
    assert!(
        page["props"]["errors"]["database.path"].is_string(),
        "{page}"
    );
    drop(open);

    // A database with something else in it.
    let mut settings = ground.given("").draft().expect("settings").database;
    settings.url.clone_from(&ground.url);
    std::fs::create_dir_all(ground.dir.path().join("data")).expect("a folder");
    let theirs = Db::connect(&settings).await.expect("connects");
    corlith_db::testing::execute_raw(&theirs, "CREATE TABLE ledger_of_somebody (id INT)")
        .await
        .expect("a table");
    let (refused, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    let said = problems(refused.expect_err("not empty"));
    assert!(said.contains("something else"), "{said}");
    assert_eq!(theirs.table_names().await.expect("tables").len(), 1);
    ground
        .begun_with_database(&ground.url)
        .taken()
        .await
        .expect_err("nor as the environment's");
    nothing(&ground);
}

/// A database this setup's tables could not all be made in: the next attempt goes on.
#[corlith_db::test]
async fn a_failing_migration_ends_in_words_and_is_tried_again(db: Db) {
    let ground = Ground::new(&db).await;
    let site = Db::connect(&corlith_core::settings::DatabaseSettings {
        url: {
            std::fs::create_dir_all(ground.dir.path().join("data")).expect("a folder");
            if ground.url.starts_with("sqlite:") {
                format!("{}?mode=rwc", ground.url)
            } else {
                ground.url.clone()
            }
        },
        ..Default::default()
    })
    .await
    .expect("connects");
    // The ledger is there, and in the way of a migration a table of its name.
    let migrations = Environment::default()
        .builder()
        .migrations()
        .expect("known");
    site.apply(&migrations[..1]).await.expect("the first");
    let taken = if site.table_exists("users").await.expect("asks") {
        "roles"
    } else {
        "users"
    };
    let make = format!("CREATE TABLE {taken} (id INT)");
    corlith_db::testing::execute_raw(&site, &make)
        .await
        .expect("a table");
    let (failed, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    let said = problems(failed.expect_err("a table is in the way"));
    assert!(
        said.contains("tables of the site could not be made"),
        "{said}"
    );
    assert!(!ground.file().exists() && !ground.plugins().join(DONE_FILE).exists());

    let drop = format!("DROP TABLE {taken}");
    corlith_db::testing::execute_raw(&site, &drop)
        .await
        .expect("removed");
    let (done, _) = ground
        .set_up(&ground.begun(), ground.answers("empty"))
        .await;
    done.expect("goes on");
}

/// `corlith setup` on a port of its own.
struct Served {
    address: SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    ended: tokio::task::JoinHandle<Result<()>>,
}

impl Served {
    async fn new(ground: &Ground, end_after: Duration) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let address = listener.local_addr().expect("its number");
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let begun = ground.begun();
        let ended = tokio::spawn(async move {
            let env = Environment::default();
            let key = OperatorKey::testing();
            let shutdown = async move {
                // Only when it is told to: a test that waits for another end keeps this.
                let _ = stopped.await;
            };
            Box::pin(setup::serve_on(
                begun,
                &[],
                &env,
                &key,
                listener,
                end_after,
                shutdown,
            ))
            .await
        });
        Self {
            address,
            stop,
            ended,
        }
    }
}

/// Wait until nothing listens at `address`. On Windows a program another test has started meanwhile
/// inherits the port, and keeps it until it ends.
async fn nobody_listens(address: SocketAddr) {
    let closed = async {
        while tokio::net::TcpStream::connect(address).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    let closed = tokio::time::timeout(Duration::from_secs(60), closed).await;
    closed.expect("nobody listens");
}

/// Over the wire: the port shows the setup until it is stopped, and leaves nothing.
#[corlith_db::test]
async fn a_setup_that_is_stopped_closes_its_port(db: Db) {
    let ground = Ground::new(&db).await;
    let mut served = Served::new(&ground, HOUR).await;
    let mut browser = Browser::on_the_wire(served.address);
    assert!(browser.get("/healthz").await.is_nothing());
    assert!(ground.plugins().join(CODE_FILE).exists());
    let (stop, _) = tokio::sync::oneshot::channel();
    let stop = std::mem::replace(&mut served.stop, stop);
    stop.send(()).expect("it waits");
    (&mut served.ended).await.expect("the task").expect("ends");
    assert!(!ground.plugins().join(CODE_FILE).exists());
    nobody_listens(served.address).await;
}

/// BN5: and by itself when nobody uses it.
#[corlith_db::test]
async fn a_setup_nobody_uses_closes_its_port(db: Db) {
    let ground = Ground::new(&db).await;
    let mut served = Served::new(&ground, Duration::from_millis(500)).await;
    let ended = tokio::time::timeout(Duration::from_secs(60), &mut served.ended).await;
    ended.expect("by itself").expect("the task").expect("ends");
    assert!(!ground.plugins().join(CODE_FILE).exists());
    nobody_listens(served.address).await;
    assert!(!ground.plugins().join(DONE_FILE).exists());
}

/// BN1: over the wire, the same port shows the setup and then the site.
#[corlith_db::test]
async fn the_port_goes_over_to_the_site(db: Db) {
    let ground = Ground::new(&db).await;
    let served = Served::new(&ground, HOUR).await;
    let mut browser = Browser::on_the_wire(served.address);
    assert!(browser.get("/healthz").await.is_nothing());
    // Somebody who connected before and says nothing does not hold it up for good.
    let _idle = tokio::net::TcpStream::connect(served.address)
        .await
        .expect("connects");
    let right = code(&ground);
    let let_in = browser.give(&right).await;
    assert_eq!(let_in.status, StatusCode::SEE_OTHER, "{}", let_in.body);
    answer(&mut browser, &ground, "en", "empty").await;

    let finished = browser.step("administrator", &administrator()).await;
    assert_eq!(finished.status, StatusCode::CONFLICT, "{}", finished.body);
    assert_eq!(finished.header("x-inertia-location"), "/admin");
    assert_eq!(finished.header(header::CONNECTION), "close");
    assert_eq!(browser.cookie(HOLDER_COOKIE), None);

    // The next connections are the site's, whichever router gets the first of them.
    let admin = browser.get("/admin").await;
    assert_eq!(admin.status, StatusCode::OK, "{}", admin.body);
    let page = page_of(&admin.body);
    assert_eq!(page["props"]["auth"]["user"]["username"], "ada");
    let mut stranger = Browser::on_the_wire(served.address);
    let health = stranger.get("/healthz").await;
    assert_eq!(health.status, StatusCode::OK, "{}", health.body);
    for path in ["/setup", "/setup/state"] {
        let gone = stranger.get(path).await;
        assert_eq!(gone.status, StatusCode::NOT_FOUND, "{path}");
    }
    let given = stranger.give(&right).await;
    assert!(given.status.is_client_error(), "{}", given.status);
    assert_eq!(stranger.cookie(HOLDER_COOKIE), None);
    assert!(!ground.plugins().join(CODE_FILE).exists());

    served.stop.send(()).expect("it waits");
    let ended = tokio::time::timeout(Duration::from_secs(60), served.ended).await;
    ended.expect("stops").expect("the task").expect("ends");
    nobody_listens(served.address).await;
}

/// The program `file`, with no setting of this process's environment.
fn command(file: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new(file);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("CORLITH_") {
            command.env_remove(name);
        }
    }
    command.env_remove("RUST_LOG");
    command
}

/// The program itself, in an empty folder.
struct Program {
    dir: tempfile::TempDir,
}

impl Program {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a folder");
        let vite = dir.path().join("public/build/.vite");
        std::fs::create_dir_all(&vite).expect("a folder");
        let manifest = r#"{"src/main.tsx":{"file":"main.js","src":"src/main.tsx","isEntry":true}}"#;
        std::fs::write(vite.join("manifest.json"), manifest).expect("a manifest");
        Self { dir }
    }

    /// Whether it succeeded, and what it said.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> (bool, String) {
        let output = command(std::path::Path::new(env!("CARGO_BIN_EXE_corlith")))
            .args(args)
            .envs(env.iter().copied())
            .env("TZ", "Europe/Berlin")
            .current_dir(self.dir.path())
            .stdin(std::process::Stdio::null())
            .output()
            .expect("runs");
        let said = [output.stdout, output.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        (output.status.success(), said)
    }

    /// The user `name` with `password` at the site in the SQLite file `file`.
    async fn knows(&self, file: &str, name: &str, password: &str) -> bool {
        let file = self.dir.path().join(file).display().to_string();
        let mut settings = corlith_core::Settings::default();
        settings.database.url = format!("sqlite://{}", file.replace('\\', "/"));
        let env = Environment {
            settings,
            ..Environment::default()
        };
        let site = env.setup().await.expect("the site");
        let users = &site.context().users;
        users.authenticate(name, password, None).await.is_ok()
    }
}

/// BN7: what stands in the environment is the answer, whatever else it looks like.
#[tokio::test]
async fn a_script_answers_with_any_text() {
    let password = "[correct horse, battery = 1]";
    let program = Program::new();
    let file = program.dir.path().join("answers.toml");
    std::fs::write(
        &file,
        "[site]\nname = \"From the file\"\naddress = \"http://localhost:8080\"\n\
         [mail]\ntransport = \"smtp\"\nhost = \"mail.example.com\"\nport = 2525\n\
         from = \"site@example.com\"\nusername = \"me\"\n\
         [administrator]\nusername = \"ada\"\nemail = \"ada@example.com\"\n",
    )
    .expect("written");
    let args = ["setup", "--non-interactive", "--answers", "answers.toml"];
    let env = [
        ("CORLITH_SETUP__SITE__NAME", "2024.10"),
        ("CORLITH_SETUP__SITE__INSECURE", "false"),
        ("CORLITH_SETUP__DATABASE__PATH", "0123"),
        ("CORLITH_SETUP__MAIL__PASSWORD", "{k = 0010}"),
        ("CORLITH_PASSWORD", password),
    ];
    let (done, said) = program.run(&args, &env);
    assert!(done, "{said}");
    assert!(said.contains("ada is its administrator"), "{said}");
    assert!(
        said.contains("answers.toml holds passwords, delete it"),
        "{said}"
    );
    assert!(!said.contains(password), "{said}");
    let text = std::fs::read_to_string(program.dir.path().join("corlith.toml"));
    let written: toml::Table = toml::from_str(&text.expect("settings")).expect("TOML");
    assert_eq!(written["app"]["name"].as_str(), Some("2024.10"));
    assert_eq!(written["app"]["environment"].as_str(), Some("production"));
    assert_eq!(written["database"]["url"].as_str(), Some("sqlite://0123"));
    assert_eq!(written["mail"]["password"].as_str(), Some("{k = 0010}"));
    assert_eq!(written["mail"]["port"].as_integer(), Some(2525));
    assert!(program.knows("0123", "ada", password).await);

    // Again, as a container does at every start, also without the answers.
    let (done, said) = program.run(&["setup", "--non-interactive"], &[]);
    assert!(done && said.contains("Nothing was changed"), "{said}");

    // Of the three passwords the one of the answers comes before the general one.
    let program = Program::new();
    let env = [
        ("CORLITH_SETUP__SITE__NAME", "Harbour"),
        ("CORLITH_SETUP__SITE__ADDRESS", "https://cms.example.com"),
        ("CORLITH_SETUP__ADMINISTRATOR__USERNAME", "ada"),
        ("CORLITH_SETUP__ADMINISTRATOR__EMAIL", "ada@example.com"),
        ("CORLITH_SETUP__ADMINISTRATOR__PASSWORD", password),
        ("CORLITH_PASSWORD", "another password altogether"),
    ];
    let (done, said) = program.run(&["setup", "--non-interactive"], &env);
    assert!(done, "{said}");
    assert!(program.knows("storage/corlith.db", "ada", password).await);
}

/// The image names a settings file in its volume: a site that never had one runs as before.
#[test]
fn a_settings_file_that_is_named_and_not_there_changes_nothing() {
    let program = Program::new();
    let missing = program.dir.path().join("volume/corlith.toml");
    let missing = missing.display().to_string();
    let named = ("CORLITH_SETTINGS_FILE", missing.as_str());
    let url = ("CORLITH_DATABASE__URL", "sqlite://site.db");
    let (done, said) = program.run(&["migrate"], &[named, url]);
    assert!(done, "{said}");
    assert!(program.dir.path().join("site.db").exists());
    // With a file where they were looked for until now, that one counts.
    let usual = "[database]\nurl = \"sqlite://usual.db\"\n";
    std::fs::write(program.dir.path().join("corlith.toml"), usual).expect("written");
    let (done, said) = program.run(&["migrate"], &[named]);
    assert!(done, "{said}");
    assert!(program.dir.path().join("usual.db").exists());
    // On the command line a file is named on purpose: no other one is read, and what is missing is
    // said.
    let program = Program::new();
    std::fs::write(program.dir.path().join("corlith.toml"), usual).expect("written");
    let (done, said) = program.run(&["--settings", "elsewhere.toml", "migrate"], &[]);
    assert!(
        !done && said.contains("storage of the SQLite database is not there"),
        "{said}"
    );
}

/// A release has the administration's files beside the program, and the site is in a folder of its
/// own: the first start needs no setting.
#[test]
fn the_program_finds_the_files_beside_it() {
    use std::io::BufRead as _;

    let program = Program::new();
    let beside = program
        .dir
        .path()
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let built = std::path::Path::new(env!("CARGO_BIN_EXE_corlith"));
    std::fs::hard_link(built, &beside)
        .or_else(|_| std::fs::copy(built, &beside).map(drop))
        .expect("a program");
    let start = |site: &str| {
        let site = program.dir.path().join(site);
        std::fs::create_dir_all(&site).expect("a folder");
        let mut child = command(&beside)
            .arg("setup")
            .env("CORLITH_HTTP__BIND", "127.0.0.1:0")
            .current_dir(&site)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("starts");
        let said = std::io::BufReader::new(child.stderr.take().expect("its log"));
        let mut lines = said.lines().map_while(std::result::Result::ok);
        let open = lines.any(|line| line.contains("Setup code"));
        // It may have ended by itself.
        let _ = child.kill();
        child.wait().expect("ends");
        open
    };
    assert!(start("site"));
    std::fs::rename(
        program.dir.path().join("public"),
        program.dir.path().join("elsewhere"),
    )
    .expect("moved");
    assert!(!start("another"), "it was these files");
}
