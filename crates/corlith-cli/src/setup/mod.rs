//! `corlith setup`: a new site from nothing, in the browser or from a script (ARCHITECTURE
//! "Setting up a new site"). `corlith serve` never comes here: while nobody runs this command, no
//! state of a site offers anybody to set it up.

mod answers;
mod code;
mod door;
mod place;
mod web;
mod work;

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Args;
use corlith_core::settings::{Given, answers as read_answers};
use corlith_core::{Error, Result, Settings};
use corlith_kernel::App;
use corlith_kernel::tools::OperatorKey;
use tokio::net::TcpListener;
use tokio::sync::watch;

pub use answers::{Answers, Made};
pub use place::{CODE_FILE, DONE_FILE, Place};
pub use web::{HOLDER_COOKIE, Open};
pub use work::{advice, note};

use crate::{Environment, Io, PASSWORD_ENV, serve};

/// What the environment variables of the answers begin with.
const ANSWERS_ENV: &str = "CORLITH_SETUP__";
/// Hours after which a setup nobody uses ends: a morning, or an afternoon.
const END_AFTER_HOURS: u32 = 4;
/// How long requests to the setup may still take once the site is there.
const GRACE: Duration = Duration::from_secs(5);

/// How to set the site up.
#[derive(Debug, Args)]
pub struct SetupArgs {
    /// A host name the setup is reached under, when it is neither an address, `localhost` nor
    /// the host of `app.base_url`; may be given several times. A name is reached over https or at
    /// the port the setup listens on; for anything else give the whole origin
    /// (`http://cms.example.com:8000`).
    #[arg(long = "host", value_name = "NAME", conflicts_with = "non_interactive")]
    pub hosts: Vec<String>,
    /// End the setup when nobody has given its code, or the browser that did has done nothing, for
    /// so many hours.
    #[arg(long, value_name = "HOURS", default_value_t = END_AFTER_HOURS, conflicts_with = "non_interactive", value_parser = clap::value_parser!(u32).range(1..=720))]
    pub end_after: u32,
    /// Without a browser: take the answers from --answers and the environment
    /// (`CORLITH_SETUP__SITE__NAME`), and end. A site that is set up already is left as it is.
    #[arg(long)]
    pub non_interactive: bool,
    /// A TOML file with the answers.
    #[arg(long, value_name = "FILE", requires = "non_interactive")]
    pub answers: Option<PathBuf>,
}

/// Why this is no new site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Somebody has an account there; how that is known.
    SetUp(String),
    /// Its database is in use, and nobody has an account there.
    NoAccount,
}

impl Taken {
    fn refusal(self) -> Error {
        Error::conflict(match self {
            Self::SetUp(why) => {
                format!("this site is set up already: {why}. Start it with `corlith serve`")
            }
            Self::NoAccount => "the database is in use already, and nobody has an account there. \
                                If it is this site's, make one with `corlith user create NAME \
                                EMAIL --role administrator`; for a new site name an empty database"
                .to_owned(),
        })
    }
}

/// What a setup begins with.
#[derive(Debug)]
pub struct Begun {
    /// Settings that are given already: by the environment, or by a file of this same setup.
    given: Given,
    /// The settings file this same setup wrote before it was stopped.
    before: toml::Table,
    /// What is given with the defaults.
    draft: Settings,
    place: Place,
    /// The new `plugins.ledger_key`; none when the plugin directory has one.
    ledger_key: Option<String>,
}

impl Begun {
    /// Begin with what `given` has; `settings` is the settings file to write.
    pub fn new(given: Given, settings: &Path) -> Result<Self> {
        let draft = given.draft()?;
        let place = Place {
            settings: settings.to_owned(),
            dir: draft.plugins.dir.clone(),
        };
        let before = if settings.is_file() && !place.has_others_settings()? {
            let text = std::fs::read_to_string(settings).map_err(Error::storage)?;
            toml::from_str(&text).map_err(|error| Error::config(error.to_string()))?
        } else {
            toml::Table::new()
        };
        let kept = corlith_kernel::plugins::kept_ledger_key(&place.dir)?.is_some();
        let written = before.get("plugins");
        let written = written.is_some_and(|plugins| plugins.get("ledger_key").is_some());
        let ledger_key = if kept || written || given.has("plugins.ledger_key") {
            None
        } else {
            let mut key = [0_u8; 32];
            rand::fill(&mut key);
            place.ledger_key()?.or_else(|| Some(hex::encode(key)))
        };
        Ok(Self {
            given,
            before,
            draft,
            place,
            ledger_key,
        })
    }

    /// Why this is no new site, if it is not. A database that does not answer is an error: it may
    /// hold a site.
    pub async fn taken(&self) -> Result<Option<Taken>> {
        if self.place.is_done() {
            let file = self.place.dir.join(DONE_FILE);
            let why = format!("it is recorded in {}", file.display());
            return Ok(Some(Taken::SetUp(why)));
        }
        let named = self.given.has(answers::DATABASE_URL);
        let database = &self.draft.database;
        let found = if named {
            work::look(database, self.place.run()?.as_deref()).await?
        } else {
            // The default file, should a site be there whose settings are lost.
            match work::sqlite_file(&database.url) {
                Some(file) if file.exists() => {
                    work::look(database, self.place.run()?.as_deref()).await?
                }
                _ => work::Found::Empty,
            }
        };
        Ok(match found {
            work::Found::Site => Some(Taken::SetUp("its database has an account".to_owned())),
            work::Found::Used => Some(Taken::NoAccount),
            work::Found::Foreign if named => {
                work::free(found)?;
                None
            }
            _ => None,
        })
    }

    /// Refuse a settings file somebody else wrote.
    fn own_settings(&self) -> Result<()> {
        if self.place.has_others_settings()? {
            return Err(Error::config(format!(
                "{} is there already, and setup never changes a settings file it did not write. \
                 Move it away, or give what it says as environment variables",
                self.place.settings.display()
            )));
        }
        Ok(())
    }
}

/// `corlith setup`.
pub async fn run(
    args: SetupArgs,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    let file = env.settings_file();
    let begun = Begun::new(Given::read(file), file)?;
    if args.non_interactive {
        let mut answers: Answers = read_answers(args.answers.as_deref(), ANSWERS_ENV)?;
        if answers.administrator.password.is_empty() {
            answers.administrator.password = env.secret(PASSWORD_ENV).unwrap_or_default();
        }
        non_interactive(&begun, answers, env, io, operator).await?;
        if let Some(file) = &args.answers {
            io.line(format!(
                "If {} holds passwords, delete it: nothing needs it any more.",
                file.display()
            ))?;
        }
        return Ok(());
    }
    let end_after = Duration::from_secs(u64::from(args.end_after) * 60 * 60);
    let shutdown = serve::shutdown_signal();
    in_browser(begun, &args.hosts, env, operator, end_after, shutdown).await
}

/// Set the site up with `answers` alone. What is not answered and has an ordinary answer gets it.
pub async fn non_interactive(
    begun: &Begun,
    mut answers: Answers,
    env: &Environment,
    io: &mut Io<'_>,
    operator: &OperatorKey,
) -> Result<()> {
    answers.fill_in(env.time_zone.as_deref());
    // The database the answers name decides: only an account there says that the site is set up. A
    // mistake in those answers is told with all others below.
    if let Ok(database) = begun.database(&answers) {
        let run = begun.place.run()?;
        match work::look(&database, run.as_deref()).await? {
            work::Found::Site => {
                return io.line(
                    "This site is set up already: its database has an account. Nothing was changed.",
                );
            }
            work::Found::Used => return Err(Taken::NoAccount.refusal()),
            _ if begun.place.is_done() => {
                return Err(Error::conflict(format!(
                    "{} says that this site was set up, but there is no account in its database. \
                     Make one with `corlith user create NAME EMAIL --role administrator`, or, for \
                     a new site, remove that file",
                    begun.place.dir.join(DONE_FILE).display()
                )));
            }
            _ => {}
        }
    }
    if let Some(taken) = begun.taken().await? {
        return Err(taken.refusal());
    }
    begun.own_settings()?;
    let done = Box::pin(work::perform(begun, &answers, env, operator)).await?;
    io.line(format!(
        "The site is set up. {} is its administrator.",
        done.administrator.username
    ))?;
    if begun.place.settings.is_file() {
        io.line(format!("Settings: {}", begun.place.settings.display()))?;
    }
    io.line(format!(
        "Start it with `corlith serve` and sign in at {}/login",
        done.env.settings.app.base_url.trim_end_matches('/')
    ))
}

/// Serve the setup on `http.bind`, then the site.
async fn in_browser(
    begun: Begun,
    hosts: &[String],
    env: &Environment,
    operator: &OperatorKey,
    end_after: Duration,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    if let Some(taken) = begun.taken().await? {
        return Err(taken.refusal());
    }
    begun.own_settings()?;
    let bind = begun.draft.http.bind.clone();
    let listener = TcpListener::bind(&bind)
        .await
        .map_err(|error| Error::config(format!("cannot listen on {bind}: {error}")))?;
    serve_on(begun, hosts, env, operator, listener, end_after, shutdown).await
}

/// Serve the setup on `listener` until the site is there, then the site, until `shutdown`. A setup
/// nobody uses for `end_after` ends.
pub async fn serve_on(
    mut begun: Begun,
    hosts: &[String],
    env: &Environment,
    operator: &OperatorKey,
    listener: TcpListener,
    end_after: Duration,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let address = listener.local_addr().map_err(Error::internal)?;
    // The port its own pages are at.
    begun.draft.http.bind = address.to_string();
    // The same socket for the site: whoever connects meanwhile waits a moment.
    let listener = listener.into_std().map_err(Error::internal)?;
    let own = listener.try_clone().map_err(Error::internal)?;
    let own = TcpListener::from_std(own).map_err(Error::internal)?;

    let (stop, stopped) = watch::channel(false);
    let end = stop.clone();
    let signal = tokio::spawn(async move {
        shutdown.await;
        // Nobody may be waiting for it any more.
        let _ = end.send(true);
    });
    let mut open = Open::new(begun, hosts)?;
    let (over, is_over) = watch::channel(false);
    let mut all = stopped.clone();
    let mut setup_over = is_over;
    let served = axum::serve(
        own,
        open.router()
            .into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        tokio::select! {
            _ = all.wait_for(|stop| *stop) => {}
            _ = setup_over.wait_for(|over| *over) => {}
        }
    });
    let mut served = tokio::spawn(served.into_future());
    open.announce(address);
    let forgotten = open.forgotten(end_after);

    let mut waiting = stopped.clone();
    let app: Result<Option<App>> = tokio::select! {
        app = Box::pin(open.work(env, operator)) => app.map(Some),
        _ = waiting.wait_for(|stop| *stop) => Ok(None),
        () = forgotten => {
            tracing::warn!(
                "The setup has ended: nobody has used it for {} hours. No site was made. Run \
                 `corlith setup` again when you are ready; the answers are asked again",
                end_after.as_secs() / 3600
            );
            Ok(None)
        }
    };
    // The answer that says so is still to be sent.
    let _ = over.send(true);
    if tokio::time::timeout(GRACE, &mut served).await.is_err() {
        served.abort();
    }
    open.close();
    drop(open);
    let ended = match app {
        Ok(Some(app)) => {
            let listener = TcpListener::from_std(listener).map_err(Error::internal)?;
            let mut stopped = stopped;
            serve::serve_app(app, listener, async move {
                // An error means that nobody can say so any more.
                let _ = stopped.wait_for(|stop| *stop).await;
            })
            .await
        }
        Ok(None) => Ok(()),
        Err(error) => Err(error),
    };
    signal.abort();
    ended
}
