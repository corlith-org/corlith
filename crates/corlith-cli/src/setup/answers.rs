//! What a new site is told about itself, and the settings that makes. The browser and
//! `--non-interactive` give the same answers and are held to the same rules. Problems are keyed by
//! the answer: `site.address`.

use corlith_auth::{validate_email, validate_password, validate_username};
use corlith_core::settings::{DatabaseSettings, Environment as Kind, IpNetwork, is_loopback_host};
use corlith_core::{Error, Result, Settings, Text, ValidationErrors, msg};
use corlith_http::BaseUrl;
use corlith_http::url::Origin;
use corlith_kernel::{SiteConfig, editorial, site_problems};
use serde::{Deserialize, Deserializer, Serialize};
use toml::{Table, Value};

use super::Begun;

/// The setting that says which database.
pub const DATABASE_URL: &str = "database.url";
/// The setting that says how mail is sent.
pub const MAIL_TRANSPORT: &str = "mail.transport";
/// SQLite's file unless somebody says otherwise.
pub const DATABASE_FILE: &str = "storage/corlith.db";
/// Longest text taken for one answer, in bytes.
const MAX_BYTES: usize = 1024;

/// Text, also a whole number (a port) without quotes. A fraction is refused: it could lose zeros.
fn text<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<String, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected text in quotes")]
    enum Loose {
        Text(String),
        Number(i64),
    }
    Ok(match Loose::deserialize(deserializer)? {
        Loose::Text(text) => text,
        Loose::Number(number) => number.to_string(),
    })
}

/// Yes or no, also as the text of an environment variable.
fn truth<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected true or false")]
    enum Loose {
        Truth(bool),
        Text(String),
    }
    match Loose::deserialize(deserializer)? {
        Loose::Truth(truth) => Ok(truth),
        Loose::Text(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" => Ok(true),
            "false" | "" => Ok(false),
            _ => Err(serde::de::Error::custom("expected true or false")),
        },
    }
}

/// Every answer. An empty one was not given.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Answers {
    #[serde(deserialize_with = "text")]
    pub language: String,
    pub database: Database,
    pub site: Site,
    pub mail: Mail,
    /// `empty`, or `example` for a few made-up items.
    #[serde(deserialize_with = "text")]
    pub start: String,
    pub administrator: Administrator,
}

/// Where the site's data is kept.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Database {
    /// `sqlite`, `postgres`, `mysql` or `mariadb`.
    #[serde(deserialize_with = "text")]
    pub kind: String,
    /// SQLite's file.
    #[serde(deserialize_with = "text")]
    pub path: String,
    #[serde(deserialize_with = "text")]
    pub host: String,
    #[serde(deserialize_with = "text")]
    pub port: String,
    #[serde(deserialize_with = "text")]
    pub name: String,
    #[serde(deserialize_with = "text")]
    pub user: String,
    #[serde(deserialize_with = "text")]
    pub password: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Site {
    #[serde(deserialize_with = "text")]
    pub name: String,
    /// `https://example.com`.
    #[serde(deserialize_with = "text")]
    pub address: String,
    /// Plain http is accepted for an address other machines reach.
    #[serde(deserialize_with = "truth")]
    pub insecure: bool,
    #[serde(deserialize_with = "text")]
    pub time_zone: String,
    /// `direct`, or `proxy` with the proxy's address.
    #[serde(deserialize_with = "text")]
    pub reached: String,
    #[serde(deserialize_with = "text")]
    pub proxy: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mail {
    /// `later` or `smtp`.
    #[serde(deserialize_with = "text")]
    pub transport: String,
    #[serde(deserialize_with = "text")]
    pub host: String,
    #[serde(deserialize_with = "text")]
    pub port: String,
    /// `start_tls` or `implicit`.
    #[serde(deserialize_with = "text")]
    pub tls: String,
    #[serde(deserialize_with = "text")]
    pub username: String,
    #[serde(deserialize_with = "text")]
    pub password: String,
    #[serde(deserialize_with = "text")]
    pub from: String,
}

/// The first administrator.
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Administrator {
    #[serde(deserialize_with = "text")]
    pub username: String,
    #[serde(deserialize_with = "text")]
    pub email: String,
    #[serde(deserialize_with = "text")]
    pub password: String,
}

// Three of them hold a password: none is ever printed.
macro_rules! unsaid {
    ($($name:ident),*) => {$(
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }
    )*};
}
unsaid!(Answers, Database, Site, Mail, Administrator);

/// The settings the answers make.
pub struct Made {
    /// What the settings file says; empty when everything is given already.
    pub text: String,
    /// All settings of the site, checked as at its start.
    pub settings: Settings,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made").finish_non_exhaustive()
    }
}

/// Nothing a person types into one line: too long, or with characters nobody sees.
fn unfit(text: &str) -> bool {
    text.len() > MAX_BYTES || text.chars().any(char::is_control)
}

/// Add what is wrong with each of `fields` as a line of text, and whether a needed one is missing.
fn lines(errors: &mut ValidationErrors, fields: &[(&str, &str, bool)]) {
    for (key, value, needed) in fields {
        if *needed && value.trim().is_empty() {
            errors.add(*key, msg!("first-run-required"));
        } else if unfit(value) {
            errors.add(*key, msg!("first-run-unfit"));
        }
    }
}

/// `text` as it stands in the user, password or database of a URL.
fn escaped(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// A port, `standard` when none is given.
fn port(text: &str, standard: u16) -> Option<u16> {
    match text.trim() {
        "" => Some(standard),
        text => text.parse().ok().filter(|port| *port != 0),
    }
}

impl Database {
    /// The value of `database.url`.
    pub fn url(&self) -> Result<String> {
        let mut errors = ValidationErrors::new();
        let (scheme, standard) = match self.kind.as_str() {
            "sqlite" => return self.file(),
            "postgres" => ("postgres", 5432),
            "mysql" => ("mysql", 3306),
            "mariadb" => ("mariadb", 3306),
            _ => return Err(Error::invalid("database.kind", msg!("first-run-choose"))),
        };
        lines(
            &mut errors,
            &[
                ("database.host", &self.host, true),
                ("database.name", &self.name, true),
                ("database.user", &self.user, true),
                ("database.password", &self.password, false),
            ],
        );
        let host = self.host.trim();
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-._:[]".contains(&byte);
        if !host.is_empty() && !host.bytes().all(plain) {
            errors.add("database.host", msg!("first-run-host"));
        }
        let port = port(&self.port, standard);
        if port.is_none() {
            errors.add("database.port", msg!("first-run-port"));
        }
        errors.into_result()?;
        // An IPv6 address stands in brackets.
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        Ok(format!(
            "{scheme}://{}:{}@{host}:{}/{}",
            escaped(self.user.trim()),
            escaped(&self.password),
            port.unwrap_or(standard),
            escaped(self.name.trim()),
        ))
    }

    fn file(&self) -> Result<String> {
        let path = self.path.trim();
        let mut errors = ValidationErrors::new();
        lines(&mut errors, &[("database.path", path, true)]);
        // They would end the path in a URL, or name a database that is no file.
        let special = path.contains(['?', '#', '%']) || path.starts_with(':');
        if special || path.ends_with(['/', '\\']) {
            errors.add("database.path", msg!("first-run-path"));
        }
        errors.into_result()?;
        let path = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path.to_owned()
        };
        Ok(format!("sqlite://{path}"))
    }
}

impl Site {
    /// The address with neither path nor slash at its end.
    pub fn base_url(&self) -> String {
        self.address.trim().trim_end_matches('/').to_owned()
    }

    fn host(address: &str) -> Option<String> {
        let (_, rest) = address.split_once("://")?;
        let host = match rest.strip_prefix('[') {
            Some(rest) => rest.split(']').next()?,
            None => rest.split(':').next()?,
        };
        Some(host.to_owned())
    }

    /// What is wrong with these answers, of those `begun` does not have already.
    pub fn problems(&self, begun: &Begun) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        if !begun.given.has("app.name") {
            let site = SiteConfig {
                name: self.name.trim().to_owned(),
                slogan: String::new(),
                front_page_subtype: String::new(),
                visitor_account_links: true,
                icon: None,
                home_page: String::new(),
            };
            for (_, texts) in site_problems(&site).iter() {
                for text in texts {
                    errors.add("site.name", text.clone());
                }
            }
        }
        if !begun.given.has("app.base_url") {
            self.address_problems(begun, &mut errors);
        }
        let zone = editorial::Settings {
            time_zone: self.time_zone.trim().to_owned(),
        };
        if !zone.problems().is_empty() {
            errors.add("site.time_zone", msg!("first-run-time-zone"));
        }
        if begun.asks_for_proxy() {
            match self.reached.as_str() {
                "direct" => {}
                "proxy" => {
                    let named = self.proxies();
                    let unread = |proxy: &String| IpNetwork::parse(proxy).is_err();
                    if named.is_empty() || named.iter().any(unread) {
                        errors.add("site.proxy", msg!("first-run-proxy"));
                    }
                }
                _ => {
                    errors.add("site.reached", msg!("first-run-choose"));
                }
            }
        }
        errors
    }

    fn address_problems(&self, begun: &Begun, errors: &mut ValidationErrors) {
        let address = self.base_url();
        let host = Self::host(&address).unwrap_or_default();
        let whole = Origin::parse(&address)
            .is_some_and(|origin| origin.to_string().eq_ignore_ascii_case(&address))
            || (BaseUrl::parse(&address).is_ok()
                && address.split_once("://").is_some_and(|(_, rest)| {
                    !rest.contains(['/', '?', '#', '@']) && !rest.is_empty()
                }));
        if unfit(&address) || host.is_empty() || !whole {
            errors.add("site.address", msg!("first-run-address"));
        } else if address.starts_with("http://")
            && begun.kind().is_production()
            && !self.allows_plain(&address)
            && !begun.given.has("app.allow_insecure_base_url")
        {
            errors.add("site.insecure", msg!("first-run-insecure"));
        }
    }

    /// Whether `address` may be plain http: somebody accepts it, or only this machine reaches it.
    fn allows_plain(&self, address: &str) -> bool {
        self.insecure || Self::host(address).is_some_and(|host| is_loopback_host(&host))
    }

    fn proxies(&self) -> Vec<String> {
        let parts = self.proxy.split([',', ' ']);
        let named = parts.map(str::trim).filter(|part| !part.is_empty());
        named.map(str::to_owned).collect()
    }
}

impl Mail {
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        match self.transport.as_str() {
            "later" => return errors,
            "smtp" => {}
            _ => {
                errors.add("mail.transport", msg!("first-run-choose"));
                return errors;
            }
        }
        lines(
            &mut errors,
            &[
                ("mail.host", &self.host, true),
                ("mail.username", &self.username, false),
                ("mail.password", &self.password, false),
                ("mail.from", &self.from, true),
            ],
        );
        if !matches!(self.tls.as_str(), "start_tls" | "implicit") {
            errors.add("mail.tls", msg!("first-run-choose"));
        }
        if port(&self.port, 1).is_none() {
            errors.add("mail.port", msg!("first-run-port"));
        }
        if self.username.trim().is_empty() != self.password.is_empty() {
            errors.add("mail.password", msg!("first-run-mail-login"));
        }
        errors
    }

    /// `[mail]`; nothing when it is left for later.
    fn table(&self) -> Table {
        let mut table = Table::new();
        if self.transport != "smtp" {
            return table;
        }
        table.insert("transport".into(), "smtp".into());
        table.insert("host".into(), self.host.trim().into());
        table.insert("tls".into(), self.tls.clone().into());
        if let Some(port) = port(&self.port, 0).filter(|port| *port != 0) {
            table.insert("port".into(), i64::from(port).into());
        }
        if !self.username.trim().is_empty() {
            table.insert("username".into(), self.username.trim().into());
            table.insert("password".into(), self.password.clone().into());
        }
        table.insert("from".into(), self.from.trim().into());
        table
    }
}

impl Administrator {
    pub fn problems(&self) -> ValidationErrors {
        let mut errors = ValidationErrors::new();
        for (key, found) in [
            ("username", validate_username(&self.username)),
            ("email", validate_email(&self.email)),
            (
                "password",
                validate_password(&self.password, &self.username, &self.email),
            ),
        ] {
            for (_, texts) in found.iter() {
                for text in texts {
                    errors.add(format!("administrator.{key}"), text.clone());
                }
            }
        }
        errors
    }
}

/// The languages the interface is written in, each with its own name.
pub const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("fr", "Français")];

/// What is wrong with the choice of `language`.
pub fn language_problems(language: &str) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    if !LANGUAGES.iter().any(|(code, _)| *code == language) {
        errors.add("language", msg!("first-run-choose"));
    }
    errors
}

/// What is wrong with the choice of what to `start` with.
pub fn start_problems(start: &str) -> ValidationErrors {
    let mut errors = ValidationErrors::new();
    if !matches!(start, "empty" | "example") {
        errors.add("start", msg!("first-run-choose"));
    }
    errors
}

/// The answer a problem of the settings `text` ("app.base_url must …") belongs to.
fn answer_of(text: &str) -> &'static str {
    const KEYS: &[(&str, &str)] = &[
        ("app.base_url", "site.address"),
        ("http.", "site.proxy"),
        ("database.", "database.kind"),
        ("mail.", "mail.transport"),
    ];
    let known = KEYS.iter().find(|(setting, _)| text.starts_with(setting));
    known.map_or("form", |(_, answer)| answer)
}

impl Answers {
    /// The ordinary answer to what a script did not answer; `zone` is this machine's.
    pub fn fill_in(&mut self, zone: Option<&str>) {
        for (answer, ordinary) in [
            (&mut self.language, "en"),
            (&mut self.database.kind, "sqlite"),
            (&mut self.database.path, DATABASE_FILE),
            (&mut self.site.time_zone, zone.unwrap_or("UTC")),
            (&mut self.site.reached, "direct"),
            (&mut self.mail.transport, "later"),
            (&mut self.mail.tls, "start_tls"),
            (&mut self.start, "empty"),
        ] {
            if answer.trim().is_empty() {
                ordinary.clone_into(answer);
            }
        }
    }

    /// Every problem at once, then the settings these answers make with what `begun` has.
    pub fn settings(&self, begun: &Begun) -> Result<Made> {
        let mut errors = language_problems(&self.language);
        let mut add = |found: ValidationErrors| {
            for (key, texts) in found.iter() {
                for text in texts {
                    errors.add(key, text.clone());
                }
            }
        };
        let url = if begun.given.has(DATABASE_URL) {
            None
        } else {
            match self.database.url() {
                Ok(url) => Some(url),
                Err(Error::Validation(found)) => {
                    add(found);
                    None
                }
                Err(error) => return Err(error),
            }
        };
        add(self.site.problems(begun));
        if !begun.given.has(MAIL_TRANSPORT) {
            add(self.mail.problems());
        }
        add(start_problems(&self.start));
        add(self.administrator.problems());
        errors.into_result()?;

        let text = self.file(begun, url)?;
        let settings = begun.settings(&text)?;
        Ok(Made { text, settings })
    }

    /// The settings file: only what is not given already, beside what this setup wrote before.
    fn file(&self, begun: &Begun, url: Option<String>) -> Result<String> {
        let given = &begun.given;
        let mut file = begun.before.clone();
        let mut put = |section: &str, key: &str, value: Value| {
            if given.has(&format!("{section}.{key}")) {
                return;
            }
            let table = file
                .entry(section)
                .or_insert_with(|| Value::Table(Table::new()));
            if let Value::Table(table) = table {
                table.insert(key.to_owned(), value);
            }
        };
        put("app", "name", self.site.name.trim().into());
        let address = if given.has("app.base_url") {
            begun.draft.app.base_url.clone()
        } else {
            self.site.base_url()
        };
        // Always said, also at an address of this machine alone: a proxy may be put before it one
        // day, and a site that was made to try things out would refuse no unsafe setting then.
        put("app", "environment", "production".into());
        if begun.kind().is_production()
            && address.starts_with("http://")
            && self.site.allows_plain(&address)
        {
            put("app", "allow_insecure_base_url", true.into());
        }
        put("app", "base_url", address.into());
        if begun.asks_for_proxy() {
            let behind = self.site.reached == "proxy";
            put("http", "behind_proxy", behind.into());
            if behind {
                let proxies = self.site.proxies();
                let proxies = proxies.into_iter().map(Value::from).collect();
                put("http", "trusted_proxies", Value::Array(proxies));
            }
        }
        if let Some(url) = url {
            put("database", "url", url.into());
        }
        if !given.has(MAIL_TRANSPORT) {
            for (key, value) in self.mail.table() {
                put("mail", &key, value);
            }
        }
        if let Some(key) = &begun.ledger_key {
            put("plugins", "ledger_key", key.clone().into());
        }
        if file.is_empty() {
            return Ok(String::new());
        }
        let text = toml::to_string(&file).map_err(Error::internal)?;
        Ok(format!(
            "# Written by `corlith setup`. Change it as you like and restart the server; the \
             self-hosting guide\n# describes every setting. It holds secrets: keep it readable \
             by the server's account only.\n\n{text}"
        ))
    }
}

impl Begun {
    /// What kind of site this becomes: one for production, unless the environment says otherwise.
    pub fn kind(&self) -> Kind {
        if self.given.has("app.environment") {
            self.draft.app.environment
        } else {
            Kind::Production
        }
    }

    /// The database: the one that is given, else the one `answers` name.
    pub fn database(&self, answers: &Answers) -> Result<DatabaseSettings> {
        let mut database = self.draft.database.clone();
        if !self.given.has(DATABASE_URL) {
            database.url = answers.database.url()?;
        }
        Ok(database)
    }

    /// Whether how visitors reach the server is still to be said.
    pub fn asks_for_proxy(&self) -> bool {
        !self.given.has("http.behind_proxy") && !self.given.has("http.trusted_proxies")
    }

    /// The settings of a site whose file says `text`. What is wrong with them is the answer's.
    fn settings(&self, text: &str) -> Result<Settings> {
        let checked = self.given.with(text).and_then(|settings| {
            corlith_kernel::mail::check(&settings)?;
            Ok(settings)
        });
        checked.map_err(|error| match error {
            Error::Config(text) => Error::invalid(answer_of(&text), Text::plain(text)),
            error => error,
        })
    }
}
