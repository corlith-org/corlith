//! Scheduled backups as they go wrong: a killed run, a full or foreign directory, a file somebody
//! changed, a site that is restored meanwhile. What is there afterwards is looked at on the disk.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Request, State as Shared};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use corlith_auth::UserStatus;
use corlith_cache::ManualClock;
use corlith_core::settings::{BackupBucketSettings, SecretText};
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::backup::schedule::{Health, RUNS_TABLE, STALE, report};
use corlith_kernel::governance::operations::start_backup;
use corlith_kernel::governance::{self, Actor, UserChange};
use corlith_kernel::{App, AppBuilder};
use corlith_mail::testing::MemoryTransport;

use super::*;

const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct Site {
    app: App,
    mail: MemoryTransport,
    clock: Arc<ManualClock>,
    dir: tempfile::TempDir,
}

impl Site {
    /// A site that keeps the two newest of nightly backups in `<dir>/backups`.
    async fn new(db: Db) -> Self {
        Self::with(db, |_| {}).await
    }

    async fn with(db: Db, change: impl FnOnce(&mut Settings)) -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        std::fs::create_dir(dir.path().join("backups")).expect("made");
        let clock = ManualClock::fixed();
        let root = dir.path().to_path_buf();
        let mail = MemoryTransport::new();
        let mut builder = AppBuilder::testing(db)
            .clock(clock.clone())
            .mail_transport(Arc::new(mail.clone()))
            .settings(|settings| {
                settings.app.base_url = "https://example.org".to_owned();
                settings.storage.files_dir = root.join("files");
                settings.plugins.dir = root.join("plugins");
                settings.assets.build_dir = root.join("build");
                settings.backup.key = Some(SecretText::new(KEY));
                let schedule = &mut settings.backup.schedule;
                schedule.when = Some("0 3 * * *".to_owned());
                schedule.dir = Some(root.join("backups"));
                schedule.keep = Some(2);
                change(settings);
            });
        let mut settings = Settings::default();
        builder = builder.settings(|given| settings = given.clone());
        let app = builder
            .module(ScheduledBackups::new(&settings))
            .build()
            .await
            .expect("builds");
        Self {
            app,
            mail,
            clock,
            dir,
        }
    }

    fn ctx(&self) -> &AppContext {
        self.app.context()
    }

    async fn run(&self) -> Result<(), JobError> {
        self.attempt(Uuid::now_v7(), true).await
    }

    async fn attempt(&self, job: Uuid, last: bool) -> Result<(), JobError> {
        run(self.ctx(), false, job, last, std::future::pending()).await
    }

    /// A day later, another one.
    async fn next(&self) -> Result<(), JobError> {
        self.clock.advance(DAY);
        self.run().await
    }

    fn backups(&self) -> PathBuf {
        self.dir.path().join("backups")
    }

    fn names(&self) -> BTreeSet<String> {
        std::fs::read_dir(self.backups())
            .expect("read")
            .map(|entry| {
                let name = entry.expect("read").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect()
    }

    async fn states(&self) -> Vec<String> {
        let mut rows: Vec<(Uuid, String)> = self
            .ctx()
            .db
            .fetch_all(
                &Query::select()
                    .columns(["id", "state"])
                    .from(RUNS_TABLE)
                    .to_owned(),
            )
            .await
            .expect("read");
        rows.sort();
        rows.into_iter().map(|(_, state)| state).collect()
    }

    async fn health(&self) -> Health {
        let report = report(self.ctx()).await.expect("reported");
        report.expect("on").health
    }

    async fn plan(&self) -> Plan {
        let plan = records::asked(&self.ctx().settings).expect("good");
        plan.expect("on")
    }

    /// A run whose server was killed after it had written `proof` of its file down, if it had.
    async fn killed(&self, job: Uuid, proof: Option<&Proof>) -> (Uuid, String) {
        let id = Uuid::now_v7();
        let name = name(&self.ctx().settings, self.clock.now(), id);
        assert!(
            records::begin(self.ctx(), &self.plan().await, (job, false), id, &name)
                .await
                .expect("begun")
        );
        if let Some(proof) = proof {
            assert!(
                records::finished(self.ctx(), id, proof)
                    .await
                    .expect("kept")
            );
        }
        (id, name)
    }
}

use corlith_cache::Clock as _;

fn failed(result: Result<(), JobError>) -> String {
    match result {
        Err(JobError::Retry(why)) => why,
        other => panic!("not a failure: {other:?}"),
    }
}

#[corlith_db::test]
async fn a_backup_is_whole_encrypted_and_old_ones_go(db: Db) {
    let site = Site::new(db).await;
    assert_eq!(site.health().await, Health::Waiting);
    site.run().await.expect("made");
    let first = site.names();
    assert_eq!(first.len(), 1, "nothing half written stays: {first:?}");
    let name = first.first().expect("one").clone();
    assert!(
        name.starts_with("example-org-20300101t000000z-") && name.ends_with(".corlith"),
        "{name}"
    );
    let path = site.backups().join(&name);
    assert!(Archive::open(&path, None, false).is_err(), "encrypted");
    let key = Key::from_hex(KEY).expect("a key");
    let mut archive = Archive::open(&path, Some(&key), false).expect("opens");
    crate::verify(&mut archive).expect("whole");
    assert_eq!(site.health().await, Health::Good);

    // The same tick again, or one that waited, makes no second one.
    site.run().await.expect("left out");
    assert_eq!(site.names(), first);

    site.next().await.expect("made");
    assert_eq!(site.names().len(), 2);
    site.next().await.expect("made");
    let now = site.names();
    assert_eq!(now.len(), 2, "two are kept");
    assert!(!now.contains(&name), "the oldest went");
    assert_eq!(site.states().await, ["deleted", "kept", "kept"]);
}

#[corlith_db::test]
async fn nothing_is_deleted_that_the_schedule_did_not_write(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    let foreign = [
        "example-org-20290101t000000z-0123456789ab.corlith",
        "before-the-upgrade.corlith",
        ".corlith-backup-mine",
    ];
    for name in foreign {
        std::fs::write(site.backups().join(name), "somebody's").expect("written");
    }
    site.run().await.expect("made");
    let kept = records::kept(site.ctx(), &site.plan().await.place).await;
    let ours = kept.expect("read").remove(0);
    // Same name, same length, another file.
    let path = site.backups().join(&ours.name);
    let bytes = ours.proof.expect("known").bytes;
    std::fs::write(&path, vec![7; usize::try_from(bytes).expect("small")]).expect("written");
    site.next().await.expect("made");
    assert!(path.is_file(), "it is not the file that was written");
    for name in foreign {
        assert!(site.backups().join(name).is_file(), "{name}");
    }
    assert_eq!(site.states().await, ["changed", "kept"]);
}

/// Whether symbolic links can be made here: Windows allows it to some.
fn link(from: &Path, to: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(from, to).is_ok();
    #[cfg(windows)]
    return if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to).is_ok()
    } else {
        std::os::windows::fs::symlink_file(from, to).is_ok()
    };
}

#[corlith_db::test]
async fn a_link_with_a_backups_name_is_left_alone(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    site.run().await.expect("made");
    let name = site.names().pop_first().expect("one");
    let path = site.backups().join(&name);
    let moved = site.dir.path().join("moved");
    std::fs::rename(&path, &moved).expect("moved");
    if !link(&moved, &path) {
        return;
    }
    site.next().await.expect("made");
    assert!(std::fs::symlink_metadata(&path).is_ok(), "the link stays");
    assert!(moved.is_file(), "and what it leads to");
    // One put there between the look and the removal goes; what it leads to does not.
    let place = Place::of(&site.ctx().settings).expect("a place");
    place.remove(&name).await.expect("removed");
    assert!(std::fs::symlink_metadata(&path).is_err());
    assert!(moved.is_file());
}

#[corlith_db::test]
async fn a_failed_backup_deletes_nothing_and_administrators_are_told(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    let ctx = site.ctx();
    let operator = Actor::testing_operator();
    let root = UserChange {
        username: "root".to_owned(),
        email: "root@example.org".to_owned(),
        password: Some("correct horse battery staple".to_owned()),
        status: UserStatus::Active,
        roles: vec!["administrator".to_owned()],
    };
    governance::create_user(ctx, &operator, root)
        .await
        .expect("user");
    site.run().await.expect("made");
    let good = site.names();

    // The disk is not mounted any more.
    let away = site.dir.path().join("away");
    std::fs::rename(site.backups(), &away).expect("renamed");
    let mail = async || {
        let filter = corlith_kernel::jobs::JobFilter {
            queue: Some("mail".to_owned()),
            ..Default::default()
        };
        ctx.jobs.jobs().list(&filter).await.expect("lists").len()
    };
    site.clock.advance(DAY);
    let job = Uuid::now_v7();
    let why = failed(site.attempt(job, false).await);
    assert!(why.contains("mount"), "{why}");
    assert_eq!(mail().await, 0, "it is tried again first");
    failed(site.attempt(job, true).await);
    assert_eq!(mail().await, 1);
    assert_eq!(site.health().await, Health::Failed);
    assert!(!site.backups().exists(), "the directory is not made");
    let checks = corlith_kernel::doctor::examine(ctx).await;
    let check = checks.iter().find(|check| check.check == "backups");
    let check = check.expect("looked at");
    assert_eq!(check.outcome, corlith_kernel::doctor::Outcome::Problem);
    assert!(check.detail.contains("mount"), "{}", check.detail);
    failed(site.attempt(Uuid::now_v7(), true).await);
    assert_eq!(mail().await, 1, "told once a day at most");

    std::fs::rename(&away, site.backups()).expect("renamed");
    assert_eq!(site.names(), good, "the good one is there");
    site.run().await.expect("made");
    assert_eq!(site.health().await, Health::Good);
}

/// The schedule stands in the site's own, and one that nothing carries out is noticed.
#[corlith_db::test]
async fn a_backup_that_was_due_and_never_made_is_a_problem(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    assert_eq!(site.health().await, Health::Waiting);
    ctx.jobs.jobs().run_schedules().await.expect("entered");
    let schedules = ctx.jobs.schedules().await.expect("read");
    let ours = schedules
        .iter()
        .find(|schedule| schedule.name == format!("module:backup/{}", records::JOB));
    let next = ours.expect("entered").next_at.expect("to come");
    site.clock.set(next + TimeDelta::hours(5));
    assert_eq!(site.health().await, Health::Waiting);
    site.clock.set(next + TimeDelta::hours(7));
    assert_eq!(site.health().await, Health::Overdue);
}

#[corlith_db::test]
async fn a_new_one_that_is_not_there_deletes_no_old_one(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    site.run().await.expect("made");
    let plan = site.plan().await;
    let place = Place::of(&site.ctx().settings).expect("a place");
    // One that is recorded as kept, and was taken away at once.
    let proof = Proof {
        digest: "0".repeat(64),
        edges: "0".repeat(64),
        bytes: 1,
    };
    site.clock.advance(DAY);
    let (id, _) = site.killed(Uuid::now_v7(), Some(&proof)).await;
    assert!(records::keep(site.ctx(), id).await.expect("kept"));
    let (deleted, trouble) = delete_old(site.ctx(), &plan, &place, id).await;
    assert_eq!(deleted, 0);
    assert!(trouble.expect("said").contains("not where it was put"));
    assert_eq!(site.names().len(), 1, "the good one stays");
}

#[corlith_db::test]
async fn one_runs_at_a_time_and_a_killed_one_is_cleared_away(db: Db) {
    let site = Site::new(db).await;
    let job = Uuid::now_v7();
    let (dead, _) = site.killed(job, None).await;
    let work = site.backups().join(format!("{WORK}{dead}"));
    begin_work(&work).expect("made");
    std::fs::write(work.join(READY), "half").expect("written");
    // It may be alive.
    site.run().await.expect("left out");
    assert_eq!(site.states().await, ["running"]);
    assert!(work.is_dir());

    // It has been silent for too long.
    site.clock
        .advance((STALE + TimeDelta::minutes(1)).to_std().expect("positive"));
    site.run().await.expect("made");
    assert_eq!(site.states().await, ["failed", "kept"]);
    assert!(!work.exists());
    assert_eq!(site.names().len(), 1);

    // The same job delivered again takes its own place at once.
    site.clock.advance(DAY);
    let job = Uuid::now_v7();
    site.killed(job, None).await;
    site.attempt(job, false).await.expect("made");
    assert_eq!(site.states().await, ["failed", "kept", "failed", "kept"]);
}

#[corlith_db::test]
async fn what_is_not_the_runs_own_in_its_directory_stays(db: Db) {
    let site = Site::new(db).await;
    let (dead, _) = site.killed(Uuid::now_v7(), None).await;
    let work = site.backups().join(format!("{WORK}{dead}"));
    begin_work(&work).expect("made");
    std::fs::write(work.join("notes.txt"), "mine").expect("written");
    std::fs::create_dir(work.join(WHOLE)).expect("made");
    site.clock.advance(DAY);
    site.run().await.expect("made");
    assert!(work.join("notes.txt").is_file() && work.join(WHOLE).is_dir());
}

#[corlith_db::test]
async fn one_killed_just_after_its_file_was_placed_counts(db: Db) {
    let site = Site::new(db).await;
    let file = site.dir.path().join("whole");
    std::fs::write(&file, vec![3; 300_000]).expect("written");
    let proof = proof_of(&file).expect("read");
    let (_, placed) = site.killed(Uuid::now_v7(), Some(&proof)).await;
    std::fs::rename(&file, site.backups().join(&placed)).expect("placed");
    site.clock.advance(DAY);
    site.run().await.expect("made");
    assert_eq!(site.states().await, ["kept", "kept"]);
    assert!(site.names().contains(&placed));
}

#[corlith_db::test]
async fn none_is_made_in_maintenance_a_restore_or_a_preview(db: Db) {
    let site = Site::new(db.clone()).await;
    let ctx = site.ctx();
    let deferred = |result| matches!(result, Err(JobError::Defer(_)));

    let held = lock::for_backup(&ctx.settings)
        .expect("opens")
        .expect("free");
    assert!(deferred(site.run().await), "a restore holds the lock");
    drop(held);

    let (running, _) = site.killed(Uuid::now_v7(), None).await;
    let operator = Actor::testing_operator();
    governance::operations::maintenance_on(ctx, &operator, 300)
        .await
        .expect("on");
    assert!(in_maintenance(ctx).await.expect("read"));
    assert!(deferred(site.run().await), "maintenance");
    // One that was at work when it began.
    let stop = may_go_on(ctx, running).await;
    assert!(matches!(stop, Err(Stop::Paused(_))), "{stop:?}");
    assert!(site.names().is_empty());

    let dir = site.backups();
    let preview = Site::with(db, |settings| {
        settings.preview.name = Some("trial".to_owned());
        settings.backup.schedule.dir = Some(dir);
    })
    .await;
    preview.run().await.expect("nothing to do");
    assert!(site.names().is_empty());
    let schedules = preview.ctx().jobs.schedules().await.expect("read");
    let ours = |name: &str| name.ends_with(records::JOB);
    assert!(!schedules.iter().any(|s| s.registered && ours(&s.name)));
}

#[corlith_db::test]
async fn a_restore_is_refused_while_a_backup_is_written(db: Db) {
    let site = Site::new(db).await;
    site.run().await.expect("made");
    let ctx = site.ctx();
    let name = site.names().pop_first().expect("one");
    let key = Key::from_hex(KEY).expect("a key");
    let path = site.backups().join(name);
    let mut archive = Archive::open(&path, Some(&key), false).expect("opens");
    let of = crate::Site {
        settings: &ctx.settings,
        db: &ctx.db,
        migrations: &ctx.facts.migrations,
    };
    let options = crate::Options {
        replace: true,
        ..crate::Options::default()
    };
    let _held = lock::for_backup(&ctx.settings)
        .expect("opens")
        .expect("free");
    let refused = crate::restore(&of, &mut archive, &options).await;
    let refused = refused.expect_err("refused").to_string();
    assert!(refused.contains("being written"), "{refused}");
}

#[corlith_db::test]
async fn a_run_whose_site_was_replaced_leaves_nothing(db: Db) {
    let site = Site::new(db).await;
    let (id, name) = site.killed(Uuid::now_v7(), None).await;
    let everything = Query::delete().from_table(RUNS_TABLE).to_owned();
    site.ctx().db.execute(&everything).await.expect("deleted");
    let place = Place::of(&site.ctx().settings).expect("a place");
    let plan = site.plan().await;
    let known = Mutex::new(None);
    let made = make(
        site.ctx(),
        &plan,
        &place,
        (Uuid::now_v7(), id),
        &name,
        &known,
    )
    .await;
    assert!(matches!(made, Err(Stop::Lost)), "{made:?}");
    assert!(!site.names().contains(&name), "it never came to its place");

    // One that had come there goes again, and nothing else of that name does.
    let file = site.backups().join(&name);
    std::fs::write(&file, "whole").expect("written");
    let proof = proof_of(&file).expect("read");
    std::fs::write(&file, "other").expect("written");
    withdraw(&place, &name, &proof).await.expect("looked");
    assert!(file.is_file());
    std::fs::write(&file, "whole").expect("written");
    withdraw(&place, &name, &proof).await.expect("gone");
    assert!(!file.exists());
}

#[corlith_db::test]
async fn a_copy_without_personal_data_can_be_what_is_made(db: Db) {
    let site = Site::with(db, |settings| {
        settings.backup.key = None;
        settings.backup.schedule.contents = BackupContents::Sanitised;
    })
    .await;
    site.run().await.expect("made");
    let names = site.names();
    assert_eq!(names.len(), 1, "the whole one is gone: {names:?}");
    let path = site.backups().join(names.first().expect("one"));
    let archive = Archive::open(&path, None, false).expect("opens");
    assert!(archive.manifest().sanitised && !archive.encrypted());
    // Whoever looks at the state of the backups is told (seventy-ninth review BT6).
    let report = report(site.ctx()).await.expect("reported").expect("on");
    assert!(!report.encrypted && report.kept_unencrypted == 1);
    assert!(report.to_string().contains("; not encrypted"), "{report}");
}

#[test]
fn the_newest_is_always_kept() {
    let now = DateTime::<Utc>::UNIX_EPOCH + TimeDelta::days(1000);
    let run = |days: i64| Run {
        id: Uuid::now_v7(),
        job: Uuid::now_v7(),
        asked: false,
        name: format!("{days}"),
        started_at: now - TimeDelta::days(days),
        ended_at: None,
        proof: None,
    };
    let there = [run(20), run(30), run(40)];
    let names = |keep| {
        let old = too_old(&there, there[0].id, keep, now);
        old.iter().map(|run| run.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(names(Keep::Days(10)), ["30", "40"]);
    assert_eq!(names(Keep::Days(35)), ["40"]);
    assert_eq!(names(Keep::Newest(0)), ["30", "40"]);
    assert_eq!(names(Keep::Newest(2)), ["40"]);

    // The clock was set back: the one just made is dated before the others.
    let old = |keep| {
        let old = too_old(&there, there[2].id, keep, now);
        old.iter().map(|run| run.name.clone()).collect::<Vec<_>>()
    };
    assert_eq!(old(Keep::Newest(1)), ["20", "30"]);
    assert_eq!(old(Keep::Newest(2)), ["30"]);
    assert_eq!(old(Keep::Days(25)), ["30"]);
}

/// A clock that was set back makes no run delete its own backup, nor leave out the next ones
/// (seventy-ninth review BT9).
#[corlith_db::test]
async fn a_clock_that_was_set_back_costs_no_backup(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    site.run().await.expect("made");
    let first = site.names();
    site.clock.set(site.clock.now() - TimeDelta::days(2));
    site.run().await.expect("made");
    let second = site.names();
    assert_eq!(second.len(), 1);
    assert_ne!(second, first, "the new one is there, the old one went");
}

/// Backups wait for no other job and hold none up.
#[test]
fn backups_have_a_queue_of_their_own_that_is_served() {
    let served = Settings::default().jobs.queues;
    assert!(served.contains_key(MakeBackup::QUEUE), "{served:?}");
    assert_ne!(MakeBackup::QUEUE, "default");
}

/// As much of an object store as is asked for here.
type Bucket = Arc<Mutex<BTreeMap<String, Bytes>>>;

async fn bucket_answers(Shared(bucket): Shared<Bucket>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let name = parts.uri.path().to_owned();
    let body = axum::body::to_bytes(body, usize::MAX).await.expect("read");
    let mut bucket = bucket.lock().expect("lock");
    let mut headers = HeaderMap::new();
    headers.insert(header::ETAG, "\"1\"".parse().expect("value"));
    let modified = "Tue, 01 Jan 2030 00:00:00 GMT".parse().expect("value");
    headers.insert(header::LAST_MODIFIED, modified);
    if parts.method == Method::PUT {
        bucket.insert(name, body);
        return headers.into_response();
    }
    if parts.method == Method::POST && parts.uri.query() == Some("delete") {
        let asked = String::from_utf8(body.to_vec()).expect("text");
        let key = asked.split("<Key>").nth(1).expect("a key");
        let key = key.split("</Key>").next().expect("a key");
        bucket.remove(&format!("{name}/{key}"));
        let done = "<DeleteResult><Deleted><Key>it</Key></Deleted></DeleteResult>";
        return done.into_response();
    }
    let Some(found) = bucket.get(&name).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if parts.method == Method::HEAD {
        headers.insert(header::CONTENT_LENGTH, found.len().into());
        return headers.into_response();
    }
    let range = parts.headers.get(header::RANGE).map(|range| {
        let range = range.to_str().expect("text").trim_start_matches("bytes=");
        let (start, end) = range.split_once('-').expect("a range");
        let number = |text: &str| text.parse::<usize>().expect("a number");
        (number(start), number(end) + 1)
    });
    let Some((start, end)) = range else {
        return (headers, found).into_response();
    };
    let content = format!("bytes {start}-{}/{}", end - 1, found.len());
    headers.insert(header::CONTENT_RANGE, content.parse().expect("value"));
    (
        StatusCode::PARTIAL_CONTENT,
        headers,
        found.slice(start..end),
    )
        .into_response()
}

async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("binds");
    let address = listener.local_addr().expect("an address");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serves") });
    format!("http://{address}")
}

fn into_bucket(settings: &mut Settings, endpoint: String) {
    settings.backup.schedule.dir = None;
    settings.backup.schedule.bucket = Some(BackupBucketSettings {
        endpoint,
        region: "us-east-1".to_owned(),
        bucket: "backups".to_owned(),
        prefix: "example".to_owned(),
        access_key_id: SecretText::new("AKIDEXAMPLE"),
        secret_access_key: SecretText::new("very-secret"),
        virtual_hosted_style: false,
        allow_http: true,
        timeout_secs: 5,
    });
}

#[corlith_db::test]
async fn backups_go_into_a_bucket_and_old_ones_out_of_it(db: Db) {
    let bucket = Bucket::default();
    let answers = axum::Router::new()
        .fallback(bucket_answers)
        .with_state(Arc::clone(&bucket));
    let endpoint = serve(answers).await;
    let site = Site::with(db, |settings| into_bucket(settings, endpoint)).await;
    let mine = "/backups/example/example-org-by-hand.corlith";
    let names = || -> Vec<String> { bucket.lock().expect("lock").keys().cloned().collect() };
    bucket
        .lock()
        .expect("lock")
        .insert(mine.to_owned(), Bytes::from_static(b"by hand"));
    site.run().await.expect("made");
    site.next().await.expect("made");
    let two = names();
    assert_eq!(two.len(), 3, "{two:?}");
    // Somebody puts another file of the same size in place of the oldest.
    let oldest = two[0].clone();
    let size = bucket.lock().expect("lock")[&oldest].len();
    bucket
        .lock()
        .expect("lock")
        .insert(oldest.clone(), Bytes::from(vec![1; size]));
    site.next().await.expect("made");
    assert!(names().contains(&oldest), "not the one that was written");
    site.next().await.expect("made");
    assert_eq!(site.states().await, ["changed", "deleted", "kept", "kept"]);
    assert!(names().contains(&mine.to_owned()));
    assert_eq!(names().len(), 4);
    let in_files = std::fs::read_dir(site.dir.path().join("files")).expect("read");
    let mut in_files = in_files.map(|entry| entry.expect("read").file_name());
    assert!(!in_files.any(|name| name.to_string_lossy().starts_with(WORK)));
    let work = std::fs::read_dir(site.dir.path().join("backup-work")).expect("made");
    assert_eq!(work.count(), 0, "nothing half written stays");
}

/// The directory named for the work is not made when it is not there: its disk may be missing.
#[corlith_db::test]
async fn a_directory_to_work_in_is_not_made_when_it_is_named(db: Db) {
    let bucket = Bucket::default();
    let answers = axum::Router::new()
        .fallback(bucket_answers)
        .with_state(Arc::clone(&bucket));
    let endpoint = serve(answers).await;
    let elsewhere = tempfile::tempdir().expect("a directory");
    let work = elsewhere.path().join("work");
    let named = work.clone();
    let site = Site::with(db, |settings| {
        into_bucket(settings, endpoint);
        settings.backup.schedule.work_dir = Some(named);
    })
    .await;
    let why = failed(site.run().await);
    assert!(why.contains("mount"), "{why}");
    assert!(!work.exists());
    std::fs::create_dir(&work).expect("made");
    site.run().await.expect("made");
    assert_eq!(bucket.lock().expect("lock").len(), 1);
    assert_eq!(std::fs::read_dir(&work).expect("read").count(), 0);
}

/// A bucket whose files cannot be read back while `shut`; it says so when one is asked for.
#[derive(Clone, Default)]
struct Unread {
    bucket: Bucket,
    shut: Arc<std::sync::atomic::AtomicBool>,
    /// Hold the question open instead of refusing it, once.
    hold: Arc<std::sync::atomic::AtomicBool>,
    asked: Arc<tokio::sync::Notify>,
}

async fn unread_answers(Shared(unread): Shared<Unread>, request: Request) -> Response {
    use std::sync::atomic::Ordering;
    let reads = request.method() == Method::GET && request.headers().contains_key(header::RANGE);
    if reads && unread.hold.swap(false, Ordering::SeqCst) {
        unread.asked.notify_one();
        std::future::pending::<()>().await;
    }
    if reads && unread.shut.load(Ordering::SeqCst) {
        return StatusCode::FORBIDDEN.into_response();
    }
    bucket_answers(Shared(unread.bucket), request).await
}

impl Unread {
    async fn site(&self, db: Db) -> Site {
        let answers = axum::Router::new()
            .fallback(unread_answers)
            .with_state(self.clone());
        let endpoint = serve(answers).await;
        Site::with(db, |settings| into_bucket(settings, endpoint)).await
    }

    fn files(&self) -> usize {
        self.bucket.lock().expect("lock").len()
    }
}

/// A run that is stopped when its file is in the bucket and does not count yet takes it back
/// (seventy-ninth review BT4).
#[corlith_db::test]
async fn a_run_stopped_after_it_sent_its_backup_takes_it_back(db: Db) {
    use std::sync::atomic::Ordering;
    let unread = Unread::default();
    let site = unread.site(db).await;
    unread.hold.store(true, Ordering::SeqCst);
    let stopped = run(
        site.ctx(),
        false,
        Uuid::now_v7(),
        true,
        unread.asked.notified(),
    )
    .await;
    assert!(matches!(stopped, Err(JobError::Defer(_))), "{stopped:?}");
    assert_eq!(site.states().await, ["stopped"]);
    assert_eq!(unread.files(), 0, "nobody would ever delete it");
}

/// A run that is stopped just after its record says that its backup counts, before it heard so: the
/// file stays, and the run is good (seventy-ninth review BT15).
#[corlith_db::test]
async fn a_backup_whose_record_was_written_is_not_taken_back(db: Db) {
    use std::sync::atomic::Ordering;
    let unread = Unread::default();
    let site = unread.site(db).await;
    unread.hold.store(true, Ordering::SeqCst);
    let ctx = site.ctx();
    // It waits for its file to be read back; meanwhile the record is written.
    let written = async {
        unread.asked.notified().await;
        let running: Vec<(Uuid,)> = ctx
            .db
            .fetch_all(&Query::select().column("id").from(RUNS_TABLE).to_owned())
            .await
            .expect("read");
        assert!(records::keep(ctx, running[0].0).await.expect("kept"));
    };
    let ended = run(ctx, false, Uuid::now_v7(), true, written).await;
    assert!(ended.is_ok(), "{ended:?}");
    assert_eq!(site.states().await, ["kept"]);
    assert_eq!(unread.files(), 1, "the record says that it is there");
    assert_eq!(site.health().await, Health::Good);
}

/// One that was taken for dead, and whose backup another run counts, leaves the file.
#[corlith_db::test]
async fn a_backup_another_run_counted_is_not_taken_back(db: Db) {
    let site = Site::new(db).await;
    site.run().await.expect("made");
    let place = Place::of(&site.ctx().settings).expect("a place");
    let run = records::kept(site.ctx(), &site.plan().await.place).await;
    let run = run.expect("read").remove(0);
    let proof = Mutex::new(run.proof);
    let taken = take_back(site.ctx(), run.id, &place, &run.name, &proof, &Stop::Lost).await;
    assert!(matches!(taken, Taken::Counts(_)), "{taken:?}");
    assert!(site.names().contains(&run.name));
}

/// An attempt whose file was in its place when it was stopped made the backup of its job: the next
/// attempt counts it, deletes what is too old, and writes no other beside it (seventy-ninth review
/// BT17).
#[corlith_db::test]
async fn an_attempt_finds_the_backup_of_the_one_before(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    site.run().await.expect("made");
    site.clock.advance(DAY);
    let file = site.dir.path().join("whole");
    std::fs::write(&file, vec![3; 300_000]).expect("written");
    let proof = proof_of(&file).expect("read");
    let job = Uuid::now_v7();
    let (_, placed) = site.killed(job, Some(&proof)).await;
    std::fs::rename(&file, site.backups().join(&placed)).expect("placed");
    // Writing it had taken hours.
    site.clock.advance(Duration::from_secs(3 * 60 * 60));
    site.attempt(job, true).await.expect("made before");
    assert_eq!(site.states().await, ["deleted", "kept", "stopped"]);
    assert_eq!(site.names(), BTreeSet::from([placed]));
    assert_eq!(site.health().await, Health::Good);
    site.next().await.expect("made");
    assert_eq!(site.names().len(), 1, "the next one takes its place");
}

/// One whose file could neither be read back nor taken back is looked at again by the next run,
/// which counts it.
#[corlith_db::test]
async fn a_backup_that_could_not_be_read_back_is_counted_by_the_next_run(db: Db) {
    use std::sync::atomic::Ordering;
    let unread = Unread::default();
    let site = unread.site(db).await;
    unread.shut.store(true, Ordering::SeqCst);
    failed(site.run().await);
    assert_eq!(site.states().await, ["failed"]);
    assert_eq!(unread.files(), 1);
    unread.shut.store(false, Ordering::SeqCst);
    site.next().await.expect("made");
    assert_eq!(site.states().await, ["kept", "kept"]);
    assert_eq!(unread.files(), 2);
    site.next().await.expect("made");
    assert_eq!(unread.files(), 2, "and it goes when its time has come");
}

#[corlith_db::test]
async fn a_bucket_that_does_not_delete_is_noticed(db: Db) {
    let bucket = Bucket::default();
    let answers = axum::Router::new()
        .fallback(async |bucket: Shared<Bucket>, request: Request| {
            if request.method() == Method::POST {
                return StatusCode::NOT_FOUND.into_response();
            }
            bucket_answers(bucket, request).await
        })
        .with_state(bucket);
    let endpoint = serve(answers).await;
    let site = Site::with(db, |settings| {
        into_bucket(settings, endpoint);
        settings.backup.schedule.keep = Some(1);
    })
    .await;
    site.run().await.expect("made");
    site.next().await.expect("made");
    assert_eq!(site.states().await, ["kept", "kept"], "it is still there");
    let report = report(site.ctx()).await.expect("reported").expect("on");
    assert_eq!(report.health, Health::Good);
    assert!(report.note.expect("said").contains("still has"));
}

#[corlith_db::test]
async fn an_error_of_the_bucket_never_shows_its_credentials(db: Db) {
    let answers = axum::Router::new().fallback(async || {
        let body = "<Error><AWSAccessKeyId>AKIDEXAMPLE</AWSAccessKeyId>very-secret</Error>";
        (StatusCode::FORBIDDEN, body)
    });
    let endpoint = serve(answers).await;
    let site = Site::with(db, |settings| into_bucket(settings, endpoint)).await;
    let why = failed(site.run().await);
    let report = report(site.ctx()).await.expect("reported").expect("on");
    let shown = format!("{why} {report:?} {report}");
    assert!(
        !shown.contains("AKIDEXAMPLE") && !shown.contains("very-secret"),
        "{shown}"
    );
    let words = scrubbed(
        &site.ctx().settings,
        "AKIDEXAMPLE signed with very-secret: see media.s3.region",
    );
    assert_eq!(
        words,
        "[redacted] signed with [redacted]: see backup.schedule.bucket.region"
    );
}

/// However often people ask, the backups the schedule made stay, and those asked for are held to the
/// same number by themselves (eightieth review BU10).
#[corlith_db::test]
async fn those_asked_for_do_not_push_the_scheduled_ones_out(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(2)).await;
    let ctx = site.ctx();
    for _ in 0..2 {
        site.run().await.expect("made");
        site.clock.advance(DAY);
    }
    let scheduled = site.names();
    assert_eq!(scheduled.len(), 2);
    for _ in 0..3 {
        start_backup(ctx, &Actor::testing_operator())
            .await
            .expect("asked");
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("jobs run");
        site.clock
            .advance(TimeDelta::hours(1).to_std().expect("positive"));
    }
    let there = site.names();
    assert_eq!(there.len(), 4, "two of each: {there:?}");
    assert!(
        scheduled.iter().all(|name| there.contains(name)),
        "{there:?}"
    );

    // The next scheduled one makes the oldest scheduled one go, and none that was asked for.
    site.clock.advance(DAY);
    site.run().await.expect("made");
    let after = site.names();
    assert_eq!(after.len(), 4, "{after:?}");
    assert_eq!(after.intersection(&scheduled).count(), 1);
}

/// One asked for is the schedule's own job: made however lately the last one was, one at a time,
/// by an administrator who confirmed it or by the operator, and recorded.
#[corlith_db::test]
async fn one_can_be_asked_for_now(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let operator = Actor::testing_operator();
    let work = || async {
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("jobs run")
    };
    site.run().await.expect("made");

    start_backup(ctx, &operator).await.expect("asked");
    let twice = start_backup(ctx, &operator).await;
    assert!(matches!(twice, Err(Error::Conflict(_))), "{twice:?}");
    work().await;
    assert_eq!(
        site.states().await,
        ["kept", "kept"],
        "beside one of a moment ago"
    );

    // While one is at work none is asked for; a dead one is in nobody's way.
    site.clock.advance(DAY);
    site.killed(Uuid::now_v7(), None).await;
    let beside = start_backup(ctx, &operator).await;
    assert!(matches!(beside, Err(Error::Conflict(_))), "{beside:?}");
    site.clock.advance(STALE.to_std().expect("positive") * 2);
    start_backup(ctx, &operator).await.expect("asked");

    let asked = governance::AuditQuery {
        action: Some("backup.start".to_owned()),
        ..governance::AuditQuery::default()
    };
    let audit = governance::audit_log(ctx, &asked).await.expect("read");
    assert_eq!(audit.total, 2, "what was refused is not recorded");
}

#[corlith_db::test]
async fn none_is_asked_for_without_a_schedule_or_in_a_preview(db: Db) {
    let operator = Actor::testing_operator();
    let off = Site::with(db.clone(), |settings| settings.backup.schedule.when = None).await;
    let refused = start_backup(off.ctx(), &operator).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    let preview = Site::with(db, |settings| {
        settings.preview.name = Some("trial".to_owned());
    })
    .await;
    let refused = start_backup(preview.ctx(), &operator).await;
    assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
}

/// A request the queue refuses leaves no record of a backup that was started (eightieth review
/// BU11).
#[corlith_db::test]
async fn a_backup_the_queue_refuses_is_not_recorded(db: Db) {
    let site = Site::with(db, |settings| settings.jobs.max_payload_bytes = 1).await;
    let refused = start_backup(site.ctx(), &Actor::testing_operator()).await;
    assert!(matches!(refused, Err(Error::Validation(_))), "{refused:?}");
    let asked = governance::AuditQuery {
        action: Some("backup.start".to_owned()),
        ..governance::AuditQuery::default()
    };
    let audit = governance::audit_log(site.ctx(), &asked).await;
    assert_eq!(audit.expect("read").total, 0);
}

/// Every run is listed, whatever came of it, newest first; one whose server stopped is a failure
/// before the next run says so.
#[corlith_db::test]
async fn every_run_is_listed_with_what_became_of_it(db: Db) {
    let site = Site::with(db, |settings| settings.backup.schedule.keep = Some(1)).await;
    let ctx = site.ctx();
    assert_eq!(records::records(ctx).await.expect("read"), []);
    site.run().await.expect("made");
    start_backup(ctx, &Actor::testing_operator())
        .await
        .expect("asked");
    site.clock.advance(Duration::from_secs(60));
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("jobs run");
    site.next().await.expect("made");
    site.clock.advance(DAY);
    site.killed(Uuid::now_v7(), None).await;
    let listed = records::records(ctx).await.expect("read");
    assert_eq!(listed[0].state, "running");
    site.clock
        .advance((STALE + TimeDelta::minutes(1)).to_std().expect("positive"));
    let listed = records::records(ctx).await.expect("read");
    let told: Vec<(&str, bool)> = listed
        .iter()
        .map(|record| (record.state.as_str(), record.asked))
        .collect();
    assert_eq!(
        told,
        [
            ("failed", false),
            ("kept", false),
            ("kept", true),
            ("deleted", false)
        ]
    );
    assert!(listed[0].error.as_deref().expect("why").contains("stopped"));
    assert_eq!(listed[0].bytes, None);
    let kept = &listed[1];
    assert!(kept.bytes.expect("size") > 0 && kept.encrypted);
    assert!(kept.ended_at.is_some() && kept.place.starts_with("dir:"));
    assert_eq!(kept.error, None);
}

/// An administrator who turned the mail about failures off is left out while another is told; when
/// all turned it off, all are told.
#[corlith_db::test]
async fn a_failed_backup_is_told_to_somebody_whatever_was_turned_off(db: Db) {
    let site = Site::new(db).await;
    let ctx = site.ctx();
    let mut admins = Vec::new();
    for name in ["ada", "bea"] {
        let change = UserChange {
            username: name.to_owned(),
            email: format!("{name}@example.org"),
            password: Some("correct horse battery staple".to_owned()),
            status: UserStatus::Active,
            roles: vec!["administrator".to_owned()],
        };
        let user = governance::create_user(ctx, &Actor::testing_operator(), change).await;
        admins.push(user.expect("user").id);
    }
    let away = site.dir.path().join("away");
    std::fs::rename(site.backups(), &away).expect("renamed");
    let told = async || {
        site.clock.advance(DAY * 2);
        failed(site.run().await);
        InlineRunner::new(ctx.jobs.jobs().clone())
            .run_due()
            .await
            .expect("jobs run");
        let mut sent: Vec<String> = site
            .mail
            .take()
            .iter()
            .flat_map(|email| email.to.iter().map(|to| to.canonical()))
            .collect();
        sent.sort();
        sent
    };
    assert_eq!(told().await, ["ada@example.org", "bea@example.org"]);
    // Sensitive jobs, as every mail to an account: once sent, no address is left in the queue.
    let filter = corlith_kernel::jobs::JobFilter {
        queue: Some("mail".to_owned()),
        ..Default::default()
    };
    let jobs = ctx.jobs.jobs().list(&filter).await.expect("lists");
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().all(|job| job.payload_erased), "{jobs:?}");
    records::choose_mail(ctx, admins[0], false)
        .await
        .expect("chosen");
    assert!(!records::mail_to_all(ctx).await.expect("read"));
    assert_eq!(told().await, ["bea@example.org"]);
    records::choose_mail(ctx, admins[1], false)
        .await
        .expect("chosen");
    assert!(records::mail_to_all(ctx).await.expect("read"));
    assert_eq!(told().await, ["ada@example.org", "bea@example.org"]);
    records::choose_mail(ctx, admins[0], true)
        .await
        .expect("chosen");
    assert_eq!(told().await, ["ada@example.org"]);
}
