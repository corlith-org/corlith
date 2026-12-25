//! **Backups the site makes by itself**: the job behind `[backup.schedule]` (ARCHITECTURE "Backups
//! on a schedule"; what the kernel records and says of them is [`corlith_kernel::backup::schedule`]).
//!
//! A run writes in a directory of its own beside the backups, reads all of it back, records what
//! the file is known by, and only then puts it in its place under its name, which nothing may have
//! yet. It counts from the moment its record says `kept`. After that, and only then, old ones go:
//! those with such a record, whose file is still the one that was written. Whatever else is in the
//! directory or the bucket is not looked at.

use std::fs::File;
use std::future::Future;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_core::settings::{BackupContents, Settings};
use corlith_core::{Error, Result};
use corlith_kernel::backup::schedule::{self as records, Keep, LIMITS, Plan, Proof, Run, State};
use corlith_kernel::jobs::{Job, JobContext, JobError};
use corlith_kernel::{AppContext, Module, Registrar};
use corlith_media::StorageKey;
use corlith_media::storage::{ByteRange, S3Settings, S3Storage, Storage};
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{Archive, Key, Site, lock};

/// How often a run says that it is alive, and looks whether it may go on.
const BEAT: Duration = Duration::from_secs(30);
/// When to look again whether maintenance, or a restore, is over.
const PAUSE: Duration = Duration::from_secs(10 * 60);
/// A backup begun so short a time ago does for this tick too: one that waited for the end of
/// maintenance, or that was delivered twice.
const RECENT: TimeDelta = TimeDelta::minutes(30);
/// How much of each end of a file [`Proof::edges`] is made of.
const EDGE: u64 = 64 * 1024;
/// What the directories runs write in are called, before the run's id.
const WORK: &str = ".corlith-backup-";
/// The files in one: the archive to be, and the whole one a copy without personal data is made of.
const READY: &str = "ready";
const WHOLE: &str = "whole";

pub use corlith_kernel::backup::schedule::MakeBackup;

/// The module that makes them, `backup`: nothing at all without `backup.schedule.when`.
#[derive(Debug, Clone)]
pub struct ScheduledBackups(Settings);

impl ScheduledBackups {
    pub fn new(settings: &Settings) -> Self {
        Self(settings.clone())
    }
}

impl Module for ScheduledBackups {
    fn name(&self) -> &'static str {
        records::MODULE
    }

    fn version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn register(&self, registrar: &mut Registrar) {
        // Known also while it is off: one may still be queued.
        registrar.job::<MakeBackup, _, _>(|work, mut job: JobContext, app| async move {
            let (id, last) = (job.id(), job.is_last_attempt());
            run(&app, work.asked, id, last, job.cancelled()).await
        });
        // What cannot be used is refused when the application is built.
        if let Ok(Some(plan)) = records::plan(&self.0) {
            registrar.long_schedule(MakeBackup::TYPE, plan.every, MakeBackup::default(), LIMITS);
        }
    }
}

/// How long a run that ends without a backup looks for its file: the server may be shutting down.
const TAKING_BACK: Duration = Duration::from_secs(20);

/// Why a run ended without a backup.
#[derive(Debug)]
enum Stop {
    Failed(Error),
    /// Maintenance began, or the server is shutting down.
    Paused(&'static str),
    /// The run has no record any more: the site was restored, or it was taken for dead.
    Lost,
    /// An earlier attempt of the same job had made the backup after all, which is known by this.
    Made(Proof),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

async fn in_maintenance(app: &AppContext) -> Result<bool> {
    let stored = corlith_kernel::maintenance::stored(&app.kv).await?;
    Ok(stored.is_some())
}

/// One attempt of background job `job`, the `last` one or not, given up when `cancelled` is done.
/// One a person `asked` for is made however lately the last one was.
async fn run(
    app: &AppContext,
    asked: bool,
    job: Uuid,
    last: bool,
    cancelled: impl Future<Output = ()>,
) -> Result<(), JobError> {
    let settings: &Settings = &app.settings;
    // Its data is a copy, and its settings are those of the site it is a copy of.
    if settings.preview.is_on() {
        return Ok(());
    }
    let Some(plan) = records::asked(settings)? else {
        return Ok(());
    };
    if in_maintenance(app).await? {
        return Err(JobError::Defer(PAUSE));
    }
    let lock = lock::for_backup(settings);
    if matches!(lock, Ok(None)) {
        return Err(JobError::Defer(PAUSE));
    }
    let now = app.clock.now();
    // One dated later than now, by a clock that was set back since, does for no tick.
    let recent = |run: &Run| (now - run.started_at).abs() < RECENT;
    // The job's own: it was delivered again after it had made one.
    let done = |run: &Run| run.job == job || (!asked && recent(run));
    if records::kept(app, &plan.place).await?.iter().any(done) {
        return Ok(());
    }
    let id = Uuid::now_v7();
    let name = name(settings, now, id);
    if !records::begin(app, &plan, (job, asked), id, &name).await? {
        tracing::info!("another scheduled backup is being written: this one is left out");
        return Ok(());
    }
    let place = Place::of(settings);
    // Known once the file is whole, so that one put in its place can be taken back.
    let proof = Mutex::new(None);
    let made = match (lock, &place) {
        (Err(error), _) => Err(Stop::Failed(error)),
        (_, Err(error)) => Err(Stop::Failed(Error::storage(error.to_string()))),
        (Ok(_held), Ok(place)) => {
            let make = make(app, &plan, place, (job, id), &name, &proof);
            let made = tokio::select! {
                made = make => made,
                stop = watch(app, id, BEAT) => Err(stop),
                () = cancelled => Err(Stop::Paused("the server was shut down")),
            };
            let (made, placed) = match made {
                Ok(proof) => (Ok(proof), false),
                Err(stop) => match take_back(app, id, place, &name, &proof, &stop).await {
                    // Whoever took a run for dead and counts its backup goes on from there.
                    Taken::Counts(proof) if !matches!(stop, Stop::Lost) => (Ok(proof), false),
                    Taken::Counts(_) | Taken::Nothing => (Err(stop), false),
                    Taken::Perhaps => (Err(stop), true),
                },
            };
            let work = place.work_dir(settings, id);
            if let Err(error) = clear(&work) {
                tracing::warn!(%error, "what a scheduled backup left could not be removed yet");
            } else if !placed {
                records::cleared(app, id).await?;
            }
            made
        }
    };
    let stop = match made {
        Ok(proof) => {
            if let Ok(place) = &place {
                after(app, &plan, place, id, &proof).await?;
            }
            return Ok(());
        }
        Err(stop) => stop,
    };
    match stop {
        Stop::Failed(error) => {
            let why = scrubbed(settings, &error.to_string());
            tracing::error!(error = %why, "the scheduled backup failed");
            records::give_up(app, id, State::Failed, &why).await?;
            if last {
                records::tell_failed(app, id).await?;
            }
            Err(JobError::Retry(why))
        }
        Stop::Paused(why) => {
            records::give_up(app, id, State::Stopped, why).await?;
            Err(JobError::Defer(PAUSE))
        }
        Stop::Made(proof) => {
            let why = "an earlier attempt had made the backup";
            records::give_up(app, id, State::Stopped, why).await?;
            // The newest is the one that stays whatever else goes: this may be an older one.
            let newest = records::kept(app, &plan.place).await?.into_iter().next();
            if let (Ok(place), Some(newest)) = (&place, newest) {
                after(app, &plan, place, newest.id, &proof).await?;
            }
            Ok(())
        }
        Stop::Lost => {
            tracing::warn!("a scheduled backup was given up: the site it was of was replaced");
            Ok(())
        }
    }
}

/// What became of the file of a run that ended without saying that it is a backup.
#[derive(Debug)]
enum Taken {
    /// It put nothing in its place.
    Nothing,
    /// Its record says that it is one, and the file stays: the database wrote that down and its
    /// answer was lost, or another run counted it.
    Counts(Proof),
    /// It was taken back if it was there. It may still be, or come.
    Perhaps,
}

/// Take back what run `id`, ended by `stop`, may have put in its place as `name`: a backup nobody
/// counts would never be deleted. The record is asked first; when it cannot be read, the file
/// stays. Unless it counts, the record stays open and the next run looks once more ([`tidy`]): a
/// bucket may take in what it was sent after the run gave up, or not answer now.
async fn take_back(
    app: &AppContext,
    id: Uuid,
    place: &Place,
    name: &str,
    proof: &Mutex<Option<Proof>>,
    stop: &Stop,
) -> Taken {
    // Known before anything is put there.
    let proof = proof.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let Some(proof) = proof else {
        return Taken::Nothing;
    };
    let taking = async {
        let counts = records::counts(app, id).await?;
        if !counts {
            withdraw(place, name, &proof).await?;
        }
        Ok(counts)
    };
    let counts = tokio::time::timeout(TAKING_BACK, taking).await;
    match counts.unwrap_or_else(|_| Err(Error::storage("it took too long"))) {
        Ok(true) => return Taken::Counts(proof),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(%error, ?stop, name, "a scheduled backup that does not count may still be in its place");
        }
    }
    Taken::Perhaps
}

/// Take back the file of a run that does not count, if it came to its place.
async fn withdraw(place: &Place, name: &str, proof: &Proof) -> Result<()> {
    if place.is_ours(name, proof).await? {
        place.remove(name).await?;
    }
    Ok(())
}

/// Resolves when run `id` must stop.
async fn watch(app: &AppContext, id: Uuid, every: Duration) -> Stop {
    loop {
        tokio::time::sleep(every).await;
        // A database that does not answer now may later: silence is noticed by others.
        match may_go_on(app, id).await {
            Err(Stop::Failed(error)) => {
                tracing::warn!(%error, "a scheduled backup could not say that it is at work");
            }
            Err(stop) => return stop,
            Ok(()) => {}
        }
    }
}

async fn may_go_on(app: &AppContext, id: Uuid) -> Result<(), Stop> {
    if !records::beat(app, id).await? {
        return Err(Stop::Lost);
    }
    if in_maintenance(app).await? {
        return Err(Stop::Paused("maintenance began"));
    }
    Ok(())
}

/// Write, check and place the backup of run `id` of background job `job`, and have it count.
async fn make(
    app: &AppContext,
    plan: &Plan,
    place: &Place,
    (job, id): (Uuid, Uuid),
    name: &str,
    known: &Mutex<Option<Proof>>,
) -> Result<Proof, Stop> {
    let settings: &Settings = &app.settings;
    // A directory may have become a link since the server was started.
    records::check_place(settings)?;
    place.is_there(settings)?;
    if let Some(proof) = tidy(app, plan, place, job).await? {
        return Err(Stop::Made(proof));
    }
    let work = place.work_dir(settings, id);
    begin_work(&work)?;
    let proof = write(app, plan.contents, &work).await?;
    *known.lock().unwrap_or_else(PoisonError::into_inner) = Some(proof.clone());
    if !records::finished(app, id, &proof).await? {
        return Err(Stop::Lost);
    }
    may_go_on(app, id).await?;
    place.put(&work.join(READY), name, &proof).await?;
    if !records::keep(app, id).await? {
        return Err(Stop::Lost);
    }
    Ok(proof)
}

/// What follows a good backup. Nothing that fails here makes it a bad one: it is noted.
async fn after(
    app: &AppContext,
    plan: &Plan,
    place: &Place,
    id: Uuid,
    proof: &Proof,
) -> Result<()> {
    let (deleted, trouble) = delete_old(app, plan, place, id).await;
    if let Some(trouble) = trouble {
        let trouble = scrubbed(&app.settings, &trouble);
        tracing::warn!(%trouble, "after a scheduled backup");
        records::note(app, id, &trouble).await?;
    }
    records::forget_old(app).await?;
    let detail = serde_json::json!({
        "scheduled": true,
        "sanitised": plan.contents == BackupContents::Sanitised,
        "encrypted": plan.encrypted,
        "digest": proof.digest,
        "bytes": proof.bytes,
        "old_ones_deleted": deleted,
    });
    records::record(app, detail).await
}

/// Write the archive `ready` in `work` and read it back.
async fn write(app: &AppContext, contents: BackupContents, work: &Path) -> Result<Proof, Stop> {
    let settings = app.settings.clone();
    let key = settings.backup.key.as_ref();
    let key = key.map(|key| Key::from_hex(key.expose())).transpose()?;
    let (db, migrations) = (app.db.clone(), app.facts.migrations.clone());
    let work = work.to_path_buf();
    let stop = CancellationToken::new();
    // Whoever waits for this may be dropped; the thread is told so.
    let _stops = stop.clone().drop_guard();
    let handle = tokio::runtime::Handle::current();
    // Archives are written and read with the calls that block.
    let written = tokio::task::spawn_blocking(move || -> Result<Proof> {
        let ready = work.join(READY);
        let site = Site {
            settings: &settings,
            db: &db,
            migrations: &migrations,
        };
        let writing = async {
            match contents {
                BackupContents::Whole => {
                    crate::create(&site, &ready, key.as_ref()).await?;
                }
                BackupContents::Sanitised => {
                    // Everything is in this one, for as long as the copy takes.
                    let own = match &key {
                        Some(key) => key.clone(),
                        None => Key::from_hex(&hex::encode(rand::random::<[u8; 32]>()))?,
                    };
                    let whole = work.join(WHOLE);
                    crate::create(&site, &whole, Some(&own)).await?;
                    let mut whole = Archive::open_for_site(&whole, Some(&own), None, false)?;
                    crate::sanitise(&mut whole, &migrations, &ready, key.as_ref()).await?;
                }
            }
            Ok(())
        };
        handle.block_on(async {
            tokio::select! {
                written = writing => written,
                () = stop.cancelled() => Err(Error::storage("the backup was given up")),
            }
        })?;
        let mut archive = Archive::open(&ready, key.as_ref(), false)?;
        crate::verify(&mut archive)?;
        proof_of(&ready)
    })
    .await
    .map_err(Error::internal)?;
    Ok(written?)
}

/// Remove what runs that made no backup left half written; one whose server stopped just after its
/// file was in its place made one after all. If that was an attempt of `job`, which so has its
/// backup, what its file is known by.
async fn tidy(app: &AppContext, plan: &Plan, place: &Place, job: Uuid) -> Result<Option<Proof>> {
    let mut made = None;
    for run in records::uncleared(app, &plan.place).await? {
        if let Some(proof) = &run.proof
            && place.is_ours(&run.name, proof).await?
        {
            records::adopt(app, run.id).await?;
            if run.job == job {
                made = Some(proof.clone());
            }
        }
        let work = place.work_dir(&app.settings, run.id);
        match clear(&work) {
            Ok(()) => records::cleared(app, run.id).await?,
            Err(error) => tracing::warn!(%error, "what a backup left could not be removed yet"),
        }
    }
    Ok(made)
}

/// Delete the backups that need not be kept any longer, now that `new` is there: how many went,
/// and what was in the way.
async fn delete_old(
    app: &AppContext,
    plan: &Plan,
    place: &Place,
    new: Uuid,
) -> (usize, Option<String>) {
    let mut deleted = 0;
    let mut trouble = None;
    let done = async {
        let mut there = Vec::new();
        for run in records::kept(app, &plan.place).await? {
            let bytes = run.proof.as_ref().map(|proof| proof.bytes);
            match place.look(&run.name).await? {
                Look::Absent => records::gone(app, run.id, State::Missing).await?,
                Look::File(size) if Some(size) == bytes => there.push(run),
                Look::File(_) | Look::Other => {
                    records::gone(app, run.id, State::Changed).await?;
                }
            }
        }
        // Whatever took the new one away is no reason to delete the others.
        if !there.iter().any(|run| run.id == new) {
            return Err(Error::storage("the new backup is not where it was put"));
        }
        for run in too_old(&there, new, plan.keep, app.clock.now()) {
            let ours = match &run.proof {
                Some(proof) => place.is_ours(&run.name, proof).await?,
                None => false,
            };
            if !ours {
                records::gone(app, run.id, State::Changed).await?;
                continue;
            }
            place.remove(&run.name).await?;
            records::gone(app, run.id, State::Deleted).await?;
            deleted += 1;
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(error) = done {
        trouble = Some(format!("old backups could not be deleted: {error}"));
    }
    (deleted, trouble)
}

/// Those of `there`, newest first, that `keep` does not keep now that `new` was made. Never that
/// one, whatever its date: after a clock was set back, older ones are dated later. By number, only
/// those made as `new` was, by the schedule or because a person asked, make room for it.
fn too_old(there: &[Run], new: Uuid, keep: Keep, now: DateTime<Utc>) -> Vec<&Run> {
    let others = there.iter().filter(|run| run.id != new);
    let asked = there.iter().any(|run| run.id == new && run.asked);
    match keep {
        Keep::Newest(count) => others
            .filter(|run| run.asked == asked)
            .skip(usize::try_from(count.saturating_sub(1)).unwrap_or(usize::MAX))
            .collect(),
        Keep::Days(days) => others
            .filter(|run| now - run.started_at > TimeDelta::days(i64::from(days)))
            .collect(),
    }
}

/// `example-org-20261224t030000z-1a2b3c4d5e6f.corlith`: a name nobody else's file has.
fn name(settings: &Settings, at: DateTime<Utc>, id: Uuid) -> String {
    let url = settings.app.base_url.as_str();
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split(['/', '?', '#']).next().unwrap_or_default();
    let host: String = host
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(60)
        .collect();
    let host = match host.trim_matches('-') {
        "" => "site",
        host => host,
    };
    let id = id.simple().to_string();
    format!(
        "{host}-{}-{}.corlith",
        at.format("%Y%m%dt%H%M%Sz"),
        &id[id.len() - 12..]
    )
}

/// `text` without the bucket's credentials, whatever the store put into it.
fn scrubbed(settings: &Settings, text: &str) -> String {
    let Some(bucket) = &settings.backup.schedule.bucket else {
        return text.to_owned();
    };
    [&bucket.secret_access_key, &bucket.access_key_id]
        .into_iter()
        .map(|secret| secret.expose())
        .filter(|secret| !secret.is_empty())
        .fold(text.to_owned(), |text, secret| {
            text.replace(secret, "[redacted]")
        })
        // The storage speaks of the settings of the site's files.
        .replace("media.s3.", "backup.schedule.bucket.")
}

/// What has a backup's name.
#[derive(Debug, PartialEq, Eq)]
enum Look {
    Absent,
    /// A file of this size.
    File(u64),
    /// A link, a directory.
    Other,
}

/// Where backups go.
#[derive(Debug)]
enum Place {
    Dir(PathBuf),
    Bucket(S3Storage),
}

impl Place {
    fn of(settings: &Settings) -> Result<Self> {
        let given = &settings.backup.schedule;
        match (&given.dir, &given.bucket) {
            (Some(dir), None) => Ok(Self::Dir(dir.clone())),
            (None, Some(bucket)) => S3Storage::new(&S3Settings {
                endpoint: bucket.endpoint.clone(),
                region: bucket.region.clone(),
                bucket: bucket.bucket.clone(),
                access_key_id: bucket.access_key_id.expose().to_owned(),
                secret_access_key: bucket.secret_access_key.expose().to_owned(),
                virtual_hosted_style: bucket.virtual_hosted_style,
                allow_http: bucket.allow_http,
                prefix: bucket.prefix.clone(),
                timeout_secs: bucket.timeout_secs,
            })
            .map(Self::Bucket),
            _ => Err(Error::config("backup.schedule: set either dir or bucket")),
        }
    }

    /// Where runs write: on the disk the backup goes to, or what the settings say for a bucket.
    fn work(&self, settings: &Settings) -> PathBuf {
        match self {
            Self::Dir(dir) => dir.clone(),
            Self::Bucket(_) => records::work_dir(settings),
        }
    }

    /// Where run `id` writes.
    fn work_dir(&self, settings: &Settings, id: Uuid) -> PathBuf {
        self.work(settings).join(format!("{WORK}{id}"))
    }

    /// Fail when the directory to write in is not there. One the settings name is never made: that
    /// would fill the server's own disk whenever the one for backups is not mounted.
    fn is_there(&self, settings: &Settings) -> Result<()> {
        let work = self.work(settings);
        let ours = matches!(self, Self::Bucket(_)) && settings.backup.schedule.work_dir.is_none();
        if ours && !work.exists() {
            return begin_work(&work);
        }
        if !work.is_dir() {
            return Err(Error::storage(format!(
                "{} is not a directory that is there: make it, or mount the disk it is on",
                work.display()
            )));
        }
        Ok(())
    }

    async fn look(&self, name: &str) -> Result<Look> {
        match self {
            Self::Dir(dir) => match std::fs::symlink_metadata(dir.join(name)) {
                Ok(found) if found.is_file() => Ok(Look::File(found.len())),
                Ok(_) => Ok(Look::Other),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(Look::Absent),
                Err(error) => Err(Error::storage(format!("{name}: {error}"))),
            },
            Self::Bucket(storage) => {
                let found = storage.metadata(&StorageKey::parse(name)?).await?;
                Ok(found.map_or(Look::Absent, |found| Look::File(found.size)))
            }
        }
    }

    /// Whether what is called `name` is the file `proof` is of: all of it is read in a directory,
    /// its size and both its ends in a bucket.
    async fn is_ours(&self, name: &str, proof: &Proof) -> Result<bool> {
        if self.look(name).await? != Look::File(proof.bytes) {
            return Ok(false);
        }
        match self {
            Self::Dir(dir) => {
                let path = dir.join(name);
                let found = tokio::task::spawn_blocking(move || proof_of(&path))
                    .await
                    .map_err(Error::internal)??;
                Ok(found == *proof)
            }
            Self::Bucket(storage) => {
                let key = StorageKey::parse(name)?;
                let mut edges = edges_of(proof.bytes);
                for range in ends(proof.bytes) {
                    let mut body = storage.get(&key, Some(range)).await?;
                    let mut bytes = Vec::new();
                    body.read_to_end(&mut bytes)
                        .await
                        .map_err(|error| Error::storage(format!("{name}: {error}")))?;
                    edges.update(&bytes);
                }
                Ok(hex::encode(edges.finalize()) == proof.edges)
            }
        }
    }

    /// Put the finished file `from` there as `name`, which nothing may have.
    async fn put(&self, from: &Path, name: &str, proof: &Proof) -> Result<()> {
        let taken = || Error::conflict(format!("{name} is there already"));
        match self {
            Self::Dir(dir) => {
                tempfile::TempPath::try_from_path(from)
                    .map_err(Error::storage)?
                    .persist_noclobber(dir.join(name))
                    .map_err(|error| match error.error.kind() {
                        ErrorKind::AlreadyExists => taken(),
                        _ => Error::storage(format!("{name}: {}", error.error)),
                    })?;
                // The name too is to survive a loss of power.
                #[cfg(unix)]
                File::open(dir)
                    .and_then(|dir| dir.sync_all())
                    .map_err(Error::storage)?;
                Ok(())
            }
            Self::Bucket(storage) => {
                if self.look(name).await? != Look::Absent {
                    return Err(taken());
                }
                let file = tokio::fs::File::open(from).await.map_err(Error::storage)?;
                storage
                    .put(&StorageKey::parse(name)?, Box::pin(file))
                    .await?;
                if self.is_ours(name, proof).await? {
                    Ok(())
                } else {
                    Err(Error::storage(format!(
                        "{name} is not in the bucket as it was sent, and is left there"
                    )))
                }
            }
        }
    }

    async fn remove(&self, name: &str) -> Result<()> {
        match self {
            Self::Dir(dir) => std::fs::remove_file(dir.join(name))
                .map_err(|error| Error::storage(format!("{name}: {error}"))),
            Self::Bucket(storage) => {
                storage.delete(&StorageKey::parse(name)?).await?;
                // A store that does not know the way it was asked answers as if nothing was there.
                if self.look(name).await? == Look::Absent {
                    Ok(())
                } else {
                    Err(Error::storage(format!(
                        "the bucket still has {name} after it was deleted"
                    )))
                }
            }
        }
    }
}

/// Both ends of a file of `bytes` bytes, without what they share.
fn ends(bytes: u64) -> impl Iterator<Item = ByteRange> {
    let first = bytes.min(EDGE);
    [
        ByteRange {
            start: 0,
            end: first,
        },
        ByteRange {
            start: first.max(bytes.saturating_sub(EDGE)),
            end: bytes,
        },
    ]
    .into_iter()
    .filter(|range| !range.is_empty())
}

fn edges_of(bytes: u64) -> Sha256 {
    Sha256::new().chain_update(bytes.to_le_bytes())
}

/// What the file at `path` is known by.
fn proof_of(path: &Path) -> Result<Proof> {
    let failed = |error: std::io::Error| Error::storage(format!("{}: {error}", path.display()));
    let mut file = File::open(path).map_err(failed)?;
    let mut whole = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            break;
        }
        whole.update(&buffer[..read]);
        bytes += read as u64;
    }
    let mut edges = edges_of(bytes);
    for range in ends(bytes) {
        file.seek(SeekFrom::Start(range.start)).map_err(failed)?;
        let mut end = Vec::new();
        (&mut file)
            .take(range.len())
            .read_to_end(&mut end)
            .map_err(failed)?;
        edges.update(&end);
    }
    Ok(Proof {
        digest: hex::encode(whole.finalize()),
        edges: hex::encode(edges.finalize()),
        bytes,
    })
}

/// Make the directory a run writes in, for this user alone.
fn begin_work(work: &Path) -> Result<()> {
    #[cfg(unix)]
    let made = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(work)
    };
    #[cfg(not(unix))]
    let made = std::fs::create_dir(work);
    made.map_err(|error| Error::storage(format!("{}: {error}", work.display())))
}

/// Remove the directory `work` a run wrote in, with the files a run writes. A link in its place is
/// not followed, and one that holds something else stays.
fn clear(work: &Path) -> Result<()> {
    let failed = |error: std::io::Error| Error::storage(format!("{}: {error}", work.display()));
    match std::fs::symlink_metadata(work) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(failed(error)),
        Ok(found) if !found.is_dir() => {
            return Err(Error::storage(format!(
                "{} is not a directory",
                work.display()
            )));
        }
        Ok(_) => {}
    }
    for entry in std::fs::read_dir(work).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = name == READY || name == WHOLE || name.starts_with(WORK);
        if ours && entry.file_type().map_err(failed)?.is_file() {
            std::fs::remove_file(entry.path()).map_err(failed)?;
        }
    }
    std::fs::remove_dir(work).map_err(failed)
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
