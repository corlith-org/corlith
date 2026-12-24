//! The named places a site runs at (`corlith.targets.yml`), and `corlith targets`.
//!
//! The file comes with a repository somebody else may have written, so it is data: it says where a
//! command goes and never how. Its fields are a closed set. None is an option of another program or
//! names one, and what goes into a command line is held to a few characters.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use corlith_core::{Error, Result};
use corlith_tools::render;
use serde::Deserialize;

use crate::{Environment, Io, sync};

/// The file's name. It stands in the directory of the settings file.
pub const FILE: &str = "corlith.targets.yml";
/// The site here. It needs no entry, and cannot have one.
pub const HERE: &str = "local";
const MAX_BYTES: u64 = 64 * 1024;
const MAX_NAME: usize = 64;

/// `corlith targets`.
#[derive(Debug, clap::Args)]
pub struct TargetsCommand {
    /// Only these (`@staging` or `staging`).
    names: Vec<String>,
    /// Connect to each and ask its site who it is. Fails when one does not answer, or says of
    /// itself that it is production and the file does not.
    #[arg(long)]
    check: bool,
    /// Print the names alone, for the completion of a shell.
    #[arg(long, hide = true)]
    completion: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    #[serde(default)]
    targets: BTreeMap<String, Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Entry {
    Local {
        path: String,
        production: bool,
    },
    Ssh {
        host: String,
        user: Option<String>,
        port: Option<u16>,
        path: String,
        production: bool,
    },
    Container {
        container: String,
        #[serde(default)]
        runtime: Runtime,
        host: Option<String>,
        user: Option<String>,
        port: Option<u16>,
        path: Option<String>,
        production: bool,
    },
}

/// What runs a container.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    #[default]
    Docker,
    Podman,
}

impl Runtime {
    /// Its program.
    pub fn program(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }
}

/// A server reached with `ssh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
}

/// Where a site is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// This directory, with the settings file of the command line.
    Here,
    /// Another directory of this machine.
    Directory(PathBuf),
    /// A directory of a server.
    Server(Server, String),
    /// A container, here or on a server.
    Container {
        server: Option<Server>,
        runtime: Runtime,
        container: String,
        /// The site's directory in it; none: the one the image starts in.
        path: Option<String>,
    },
}

impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(user) = &self.user {
            write!(f, "{user}@")?;
        }
        f.write_str(&self.host)?;
        match self.port {
            Some(port) => write!(f, " port {port}"),
            None => Ok(()),
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Here => f.write_str("the site here"),
            Self::Directory(path) => write!(f, "{}", path.display()),
            Self::Server(server, path) => write!(f, "{path} on {server}"),
            Self::Container {
                server,
                runtime,
                container,
                ..
            } => {
                write!(f, "{} container {container}", runtime.program())?;
                match server {
                    Some(server) => write!(f, " on {server}"),
                    None => Ok(()),
                }
            }
        }
    }
}

/// A named place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// What the file says. The site has its own say ([`sync::About`]).
    pub production: bool,
    pub place: Place,
}

/// The targets of a site.
#[derive(Debug)]
pub struct Targets {
    file: PathBuf,
    all: Vec<Target>,
}

impl Targets {
    /// Those in the file beside `settings`. Without one there is only [`HERE`].
    pub fn beside(settings: &Path) -> Result<Self> {
        let dir = settings.parent().unwrap_or(Path::new(""));
        let file = dir.join(FILE);
        let text = match std::fs::File::open(&file) {
            Ok(open) => {
                let mut text = String::new();
                open.take(MAX_BYTES + 1)
                    .read_to_string(&mut text)
                    .map_err(|error| Error::config(format!("{}: {error}", file.display())))?;
                if text.len() as u64 > MAX_BYTES {
                    return Err(Error::config(format!("{} is too long", file.display())));
                }
                text
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(Error::config(format!("{}: {error}", file.display()))),
        };
        let all = parse(&text, dir).map_err(|error| {
            let why = render::printable(&error);
            Error::config(format!("{}: {why}", file.display()))
        })?;
        Ok(Self { file, all })
    }

    /// The target `name`, with or without its `@`.
    pub fn get(&self, name: &str) -> Result<&Target> {
        let bare = name.strip_prefix('@').unwrap_or(name);
        self.all
            .iter()
            .find(|target| target.name == bare)
            .ok_or_else(|| {
                let known: Vec<_> = self.all.iter().map(|t| format!("@{}", t.name)).collect();
                Error::not_found(format!(
                    "there is no target `@{}` in {}. There are: {}",
                    render::printable(bare),
                    self.file.display(),
                    known.join(", ")
                ))
            })
    }
}

/// Read the file's `text`; `dir` is where its relative local paths begin.
fn parse(text: &str, dir: &Path) -> std::result::Result<Vec<Target>, String> {
    // As a value first: that refuses a key given twice, of which a reader may see only the one.
    let value: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(text).map_err(|error| error.to_string())?;
    let entries = if value.is_null() {
        BTreeMap::new()
    } else {
        serde_yaml_ng::from_value::<Document>(value)
            .map_err(|error| error.to_string())?
            .targets
    };
    let mut all = vec![Target {
        name: HERE.to_owned(),
        production: false,
        place: Place::Here,
    }];
    for (name, entry) in entries {
        if name == HERE {
            return Err(format!(
                "`{HERE}` is always the site here: give this target another name"
            ));
        }
        let named = name.len() <= MAX_NAME
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c));
        if !named {
            return Err(format!(
                "`{name}` is not a target's name: up to {MAX_NAME} lower case letters, digits, `-` \
                 and `_`, a letter first"
            ));
        }
        let (production, place) =
            place(entry, dir).map_err(|why| format!("target `{name}`: {why}"))?;
        all.push(Target {
            name,
            production,
            place,
        });
    }
    Ok(all)
}

fn place(entry: Entry, dir: &Path) -> std::result::Result<(bool, Place), String> {
    Ok(match entry {
        Entry::Local { path, production } => {
            (production, Place::Directory(dir.join(checked_path(path)?)))
        }
        Entry::Ssh {
            host,
            user,
            port,
            path,
            production,
        } => (
            production,
            Place::Server(server(host, user, port)?, checked_path(path)?),
        ),
        Entry::Container {
            container,
            runtime,
            host,
            user,
            port,
            path,
            production,
        } => {
            let server = match host {
                Some(host) => Some(server(host, user, port)?),
                None if user.is_some() || port.is_some() => {
                    return Err("`user` and `port` are those of a `host`".to_owned());
                }
                None => None,
            };
            let place = Place::Container {
                server,
                runtime,
                container: word("container", container, "._-")?,
                path: path.map(checked_path).transpose()?,
            };
            (production, place)
        }
    })
}

fn server(
    host: String,
    user: Option<String>,
    port: Option<u16>,
) -> std::result::Result<Server, String> {
    if port == Some(0) {
        return Err("`port` cannot be 0".to_owned());
    }
    Ok(Server {
        // `:` for an IPv6 address.
        host: word("host", host, "._-:")?,
        user: user.map(|user| word("user", user, "._-")).transpose()?,
        port,
    })
}

/// A name another program gets as an argument, and that a user's `ssh` configuration may put into
/// a command of its own: ASCII letters, digits and `signs`, never a sign first but `_` and `:`.
fn word(field: &str, value: String, signs: &str) -> std::result::Result<String, String> {
    let fits = value.len() <= 255
        && !value.is_empty()
        && !value.starts_with(['-', '.'])
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || signs.contains(c));
    if fits {
        Ok(value)
    } else {
        Err(format!(
            "`{field}` may have letters, digits and {signs} in it, and begins with neither - nor ."
        ))
    }
}

fn checked_path(value: String) -> std::result::Result<String, String> {
    if value.is_empty() || value.starts_with('-') || value.chars().any(char::is_control) {
        return Err("`path` is empty, begins with - or has a control character".to_owned());
    }
    if value.starts_with('~') {
        return Err(
            "`path` begins with ~, which is not looked up: a relative path begins in the home \
             directory at a server"
                .to_owned(),
        );
    }
    Ok(value)
}

/// `corlith targets`.
pub fn run(command: &TargetsCommand, env: &Environment, io: &mut Io<'_>) -> Result<()> {
    let settings = env.settings_file();
    let targets = Targets::beside(settings)?;
    if command.completion {
        return targets
            .all
            .iter()
            .try_for_each(|target| io.line(format!("@{}", target.name)));
    }
    let chosen: Vec<&Target> = if command.names.is_empty() {
        targets.all.iter().collect()
    } else {
        command
            .names
            .iter()
            .map(|name| targets.get(name))
            .collect::<Result<_>>()?
    };
    let mut failed = Vec::new();
    for target in chosen {
        io.line(format!(
            "@{}{}: {}",
            target.name,
            if target.production {
                " (production)"
            } else {
                ""
            },
            render::printable(&target.place.to_string())
        ))?;
        if !command.check {
            continue;
        }
        match sync::about(target, settings) {
            Ok(about) => {
                io.line(format!("  {about}"))?;
                if about.production && !target.production && target.place != Place::Here {
                    io.line(format!(
                        "  The site says it is production, and {FILE} does not. Correct the file: \
                         until then commands there do not ask for its name."
                    ))?;
                    failed.push(format!("@{}", target.name));
                }
            }
            Err(error) => {
                io.line(format!("  {error}"))?;
                failed.push(format!("@{}", target.name));
            }
        }
    }
    if targets.all.len() == 1 && command.names.is_empty() {
        io.line(format!(
            "There are no others: {} has none. How to write it: docs/guide/self-hosting.md.",
            targets.file.display()
        ))?;
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(Error::conflict(format!(
            "not in order: {}",
            failed.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> std::result::Result<Vec<Target>, String> {
        parse(text, Path::new("site"))
    }

    fn refused(text: &str) -> String {
        read(text).expect_err(text)
    }

    #[test]
    fn a_file_names_places() {
        let all = read(
            "targets:\n  production:\n    kind: ssh\n    host: www.example.org\n    user: deploy\n    \
             port: 2222\n    path: /srv/my site\n    production: true\n  staging:\n    kind: container\n    \
             container: site-1\n    runtime: podman\n    host: 2001:db8::1\n    production: false\n  \
             copy:\n    kind: local\n    path: ../copy\n    production: false\n",
        )
        .expect("reads");
        let shown: Vec<_> = all
            .iter()
            .map(|t| format!("{} {} {}", t.name, t.production, t.place))
            .collect();
        assert_eq!(shown[0], "local false the site here");
        assert!(shown[1].starts_with("copy false site"), "{shown:?}");
        assert_eq!(
            shown[2],
            "production true /srv/my site on deploy@www.example.org port 2222"
        );
        assert_eq!(
            shown[3],
            "staging false podman container site-1 on 2001:db8::1"
        );
        for empty in ["", "targets: {}\n", "# nothing\n"] {
            assert_eq!(read(empty).expect(empty).len(), 1);
        }
    }

    /// Nothing in the file is an option, a program or a second meaning of a name.
    #[test]
    fn a_hostile_file_is_refused() {
        let ssh = |field: &str| {
            let mut fields = BTreeMap::from([
                ("host", "h"),
                ("path", "/srv"),
                ("production", "false"),
                ("kind", "ssh"),
            ]);
            let (name, value) = field.split_once(' ').expect("a field and a value");
            fields.insert(name, value);
            let lines: Vec<_> = fields.iter().map(|(n, v)| format!("{n}: {v}")).collect();
            format!("targets: {{t: {{{}}}}}", lines.join(", "))
        };
        read(&ssh("port 22")).expect("the frame itself is good");
        for field in [
            "host '-oProxyCommand=calc'",
            "host 'a b'",
            "host 'a;id'",
            "host '$(id)'",
            "host 'a%h'",
            "host 'root@h'",
            "host 'h/x'",
            "host ''",
            "host \"a\\nb\"",
            "host 'exämple.org'",
            "user '-l'",
            "user 'a`id`'",
            "user \"a\\u0007\"",
            "port 0",
            "port 70000",
            "port '-1'",
            "path '-P'",
            "path '~/site'",
            "path ''",
            "path \"/srv\\n/x\"",
            "path \"/srv\\u001b[2J\"",
            "options '-A'",
            "identity_file /x",
            "program calc",
            "password secret",
            "kind shell",
        ] {
            refused(&ssh(field));
        }
        for text in [
            "targets: {local: {kind: ssh, host: h, path: /srv, production: false}}",
            "targets: {-x: {kind: local, path: a, production: false}}",
            "targets: {A: {kind: local, path: a, production: false}}",
            "targets: {'a$(id)': {kind: local, path: a, production: false}}",
            "targets: {t: {kind: local, path: a}}",
            "targets: {t: {kind: local, path: a, production: true, production: false}}",
            "targets: {t: {kind: container, container: -v, production: false}}",
            "targets: {t: {kind: container, container: c, user: u, production: false}}",
            "targets: {t: {kind: container, container: c, runtime: sh, production: false}}",
            "ssh: /bin/evil",
        ] {
            refused(text);
        }
    }

    #[test]
    fn a_target_is_found_with_or_without_its_sign() {
        let dir = tempfile::tempdir().expect("dir");
        let settings = dir.path().join("corlith.toml");
        let targets = Targets::beside(&settings).expect("no file is none");
        assert_eq!(targets.get("@local").expect("here").place, Place::Here);
        targets.get("staging").expect_err("not there");
        std::fs::write(
            dir.path().join(FILE),
            "targets: {staging: {kind: local, path: s, production: false}}",
        )
        .expect("writes");
        let targets = Targets::beside(&settings).expect("reads");
        assert_eq!(
            targets.get("staging").expect("there"),
            targets.get("@staging").expect("there")
        );
        std::fs::write(dir.path().join(FILE), "a".repeat(70_000)).expect("writes");
        Targets::beside(&settings).expect_err("too long");
    }
}
