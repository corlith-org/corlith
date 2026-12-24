//! A deploy (ARCHITECTURE "Maintenance and deploys") on a site with a module of its own: the
//! order of its steps, what a failing one leaves behind, that a second run goes on where the
//! first stopped, whose maintenance it turns off, one at a time, and its gate checks.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use corlith_auth::{NewRole, NewUser};
use corlith_core::{Error, Result};
use corlith_db::Db;
use corlith_db::schema::{Migration, Step};
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::deploy::{
    self, Begin, Options, Phase, SITE_DEPLOY, State, StepOutcome, StepState, UpgradeStep, Warmed,
};
use corlith_kernel::governance::operations::{maintenance_off, maintenance_on};
use corlith_kernel::governance::{self, Actor, AuditQuery, Bearer, Origin, Source};
use corlith_kernel::maintenance::DEFAULT_RETRY_AFTER;
use corlith_kernel::{App, AppBuilder, AppContext, Module};
use serde_json::{Value, json};

/// What the module's step and warming saw, and how the step is to go.
#[derive(Default)]
struct Notes {
    seen: Mutex<Vec<String>>,
    runs: AtomicUsize,
    fails: AtomicBool,
    unfinished: AtomicBool,
}

impl Notes {
    fn note(&self, what: String) {
        self.seen.lock().expect("notes").push(what);
    }

    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().expect("notes"))
    }
}

/// A module whose later version has a step for the sites that had the earlier one.
struct Garden {
    notes: Arc<Notes>,
    later: bool,
    /// A migration that cannot be applied.
    broken: bool,
}

const BROKEN: &[Migration] = &[Migration::new(
    "garden",
    "0001_broken",
    &[Step::DropTable("no_such_table")],
)];

#[async_trait]
impl Module for Garden {
    fn name(&self) -> &'static str {
        "garden"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    fn migrations(&self) -> &'static [Migration] {
        if self.broken { BROKEN } else { &[] }
    }

    fn upgrade_steps(&self) -> Vec<UpgradeStep> {
        if !self.later {
            return Vec::new();
        }
        let notes = Arc::clone(&self.notes);
        vec![UpgradeStep::new(
            "count_beds",
            "Count the beds.",
            move |ctx: AppContext| {
                let notes = Arc::clone(&notes);
                async move {
                    let site = ctx.config.get("system.site").await?;
                    let now = format!(
                        "step: maintenance {}, site {}",
                        ctx.maintenance.now().await.is_some(),
                        site.map_or(Value::Null, |site| site["name"].clone())
                    );
                    notes.note(now);
                    notes.runs.fetch_add(1, Ordering::SeqCst);
                    if notes.fails.load(Ordering::SeqCst) {
                        return Err(Error::storage("the beds are flooded"));
                    }
                    Ok(if notes.unfinished.load(Ordering::SeqCst) {
                        StepOutcome::Unfinished("one bed is hidden".to_owned())
                    } else {
                        StepOutcome::Done("3 beds".to_owned())
                    })
                }
            },
        )]
    }

    async fn warm(&self, ctx: &AppContext) -> Result<Warmed> {
        let on = ctx.maintenance.now().await.is_some();
        self.notes.note(format!("warm: maintenance {on}"));
        Err(Error::storage("too cold"))
    }
}

/// A module a later version brings, which stores a menu when it is installed.
struct Orchard {
    /// Whether its installation fails once the menu is stored.
    fails: bool,
}

const MENU: &str = "menu.orchard";

#[async_trait]
impl Module for Orchard {
    fn name(&self) -> &'static str {
        "orchard"
    }

    fn version(&self) -> &'static str {
        "1.0.0"
    }

    async fn install(&self, ctx: &AppContext) -> Result<()> {
        if ctx.config.get(MENU).await?.is_none() {
            let operator = Actor::testing_operator();
            corlith_kernel::paths::create_menu(ctx, &operator, "orchard", "Orchard").await?;
        }
        if self.fails {
            return Err(Error::storage("the ladder is too short"));
        }
        Ok(())
    }
}

const STEP: &str = "garden.count_beds";

fn builder(db: &Db, notes: &Arc<Notes>, later: bool, broken: bool) -> AppBuilder {
    AppBuilder::testing(db.clone()).module(Garden {
        notes: Arc::clone(notes),
        later,
        broken,
    })
}

/// The site with the module's earlier version installed, then its later one started.
async fn site(db: &Db) -> (App, Arc<Notes>) {
    let notes = Arc::new(Notes::default());
    builder(db, &notes, false, false)
        .build()
        .await
        .expect("the earlier version");
    let app = builder(db, &notes, true, false)
        .build()
        .await
        .expect("the later version");
    (app, notes)
}

fn options() -> Options {
    Options {
        retry_after: DEFAULT_RETRY_AFTER,
        ..Options::default()
    }
}

/// The configuration as it is, with the site's name changed.
async fn renamed(ctx: &AppContext, name: &str) -> Documents {
    let mut documents =
        corlith_kernel::config_transfer::export_documents(ctx, &Actor::testing_operator())
            .await
            .expect("exported");
    documents.insert(
        "system.site".to_owned(),
        json!({ "name": name, "front_page_subtype": "" }),
    );
    Documents::from_values(documents).expect("documents")
}

async fn step(ctx: &AppContext) -> StepState {
    deploy::steps(ctx)
        .await
        .expect("steps")
        .into_iter()
        .find(|step| step.name == STEP)
        .expect("the step")
        .state
}

/// The summaries recorded under `action`, oldest first.
async fn records(ctx: &AppContext, action: &str) -> Vec<Value> {
    let mut found: Vec<Value> = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some(action.to_owned()),
            limit: 100,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries
    .into_iter()
    .map(|entry| entry.summary)
    .collect();
    found.reverse();
    found
}

#[corlith_db::test]
async fn a_deploy_does_its_steps_in_order(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    assert_eq!(step(ctx).await, StepState::Waiting);
    let report = deploy::run(
        ctx,
        &Actor::testing_operator(),
        Options {
            documents: Some(renamed(ctx, "Deployed").await),
            ..options()
        },
    )
    .await
    .expect("deployed");
    assert_eq!(
        report.done.iter().map(|done| done.step).collect::<Vec<_>>(),
        Phase::ALL
    );
    // The step saw the imported configuration, and warming came after it, both in maintenance.
    assert_eq!(
        notes.seen(),
        [
            "step: maintenance true, site \"Deployed\"",
            "warm: maintenance true"
        ]
    );
    // A page that could not be warmed stops nothing.
    assert!(!report.maintenance);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(report.warnings[0].contains("too cold"));
    assert_eq!(ctx.maintenance.now().await, None);
    assert_eq!(step(ctx).await, StepState::Done);
    let last = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_eq!((last.run, last.state), (report.run, State::Done));

    let phases: Vec<Value> = records(ctx, "deploy.run")
        .await
        .iter()
        .map(|summary| summary["phase"].clone())
        .collect();
    assert_eq!(phases, ["attempted", "completed"]);
    assert_eq!(
        records(ctx, "deploy.step").await,
        [json!({ "done": true, "how": "ran" })]
    );

    // Again: what is done is not done twice.
    deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect("again");
    assert_eq!(notes.runs.load(Ordering::SeqCst), 1);
}

#[corlith_db::test]
async fn a_failing_step_leaves_maintenance_on_and_the_next_deploy_goes_on(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    notes.fails.store(true, Ordering::SeqCst);
    let error = deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect_err("fails")
        .to_string();
    for told in ["flooded", STEP, "one-time steps", "maintenance stays on"] {
        assert!(error.contains(told), "{told}: {error}");
    }
    assert!(
        notes.seen().iter().all(|seen| !seen.starts_with("warm")),
        "nothing after the step"
    );
    assert!(ctx.maintenance.now().await.is_some());
    assert_eq!(step(ctx).await, StepState::Waiting);
    let last = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_eq!(
        (last.state, last.phase),
        (State::Failed, Phase::OneTimeSteps)
    );
    let recorded = records(ctx, "deploy.run").await;
    let failed = recorded.last().expect("a record");
    assert_eq!(
        (&failed["phase"], &failed["step"]),
        (&json!("failed"), &json!("one_time_steps"))
    );
    assert!(!failed.to_string().contains("flooded"), "{failed}");

    notes.fails.store(false, Ordering::SeqCst);
    let report = deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect("goes on");
    assert!(!report.maintenance, "the failed deploy's maintenance ends");
    assert_eq!(step(ctx).await, StepState::Done);
}

/// The version that brings the orchard, deployed with `documents`.
async fn deploy_orchard(db: &Db, documents: Documents, take_over: bool) -> Result<deploy::Report> {
    let setup = builder(db, &Arc::default(), true, false)
        .module(Orchard { fails: false })
        .deploying(
            Actor::testing_operator(),
            Begin::new(DEFAULT_RETRY_AFTER, take_over),
        )
        .setup()
        .await
        .expect("starts");
    deploy::run(
        setup.context(),
        &Actor::testing_operator(),
        Options {
            documents: Some(documents),
            ..options()
        },
    )
    .await
}

/// Exploit (sixty-eighth review BI7): files exported before the upgrade know nothing of what the
/// new version's modules store when they are installed, and the same deploy deleted it. It is
/// kept and named; the next deploy of the same files, which installs nothing, does as they say.
#[corlith_db::test]
async fn bi7_what_a_deploy_installs_outlives_its_import(db: Db) {
    let (app, _notes) = site(&db).await;
    let ctx = app.context();
    let files = renamed(ctx, "Deployed").await;
    let report = deploy_orchard(&db, files.clone(), false)
        .await
        .expect("deployed");
    let site = ctx.config.get("system.site").await.expect("read");
    assert_eq!(site.expect("imported")["name"], "Deployed");
    assert!(ctx.config.get(MENU).await.expect("read").is_some());
    let named = |report: &deploy::Report| {
        report
            .warnings
            .iter()
            .filter(|warning| warning.contains(MENU) && warning.contains("config export"))
            .count()
    };
    assert_eq!(named(&report), 1, "{:?}", report.warnings);
    // Seventieth review BK4: the import's record names it too.
    let kept = async || {
        let imports = records(ctx, "config.import").await;
        imports.last().expect("an import")["kept"].clone()
    };
    assert_eq!(kept().await, json!([MENU]));
    let last = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert!(last.installed.is_empty(), "{last:?}");

    let report = deploy_orchard(&db, files, false).await.expect("again");
    assert_eq!(named(&report), 0, "{:?}", report.warnings);
    assert_eq!(kept().await, Value::Null);
    assert_eq!(ctx.config.get(MENU).await.expect("read"), None);
}

/// The same when the deploy that installed it did not end: one whose installation failed half
/// way, then one whose files were refused, then one that was killed.
#[corlith_db::test]
async fn bi7_what_a_stopped_deploy_installed_is_still_known(db: Db) {
    let (app, _notes) = site(&db).await;
    let ctx = app.context();
    let files = renamed(ctx, "Deployed").await;
    let operator = Actor::testing_operator();
    builder(&db, &Arc::default(), true, false)
        .module(Orchard { fails: true })
        .deploying(operator.clone(), Begin::new(DEFAULT_RETRY_AFTER, false))
        .setup()
        .await
        .expect_err("not installed");
    assert!(ctx.config.get(MENU).await.expect("read").is_some());
    let mut refused = files.clone().into_values();
    refused.insert("no.such_document".to_owned(), json!({}));
    let refused = Documents::from_values(refused).expect("documents");
    deploy_orchard(&db, refused, false)
        .await
        .expect_err("refused");
    builder(&db, &Arc::default(), true, false)
        .module(Orchard { fails: false })
        .deploying(operator, Begin::new(DEFAULT_RETRY_AFTER, false))
        .setup()
        .await
        .expect("begun, and killed");
    deploy_orchard(&db, files, true).await.expect("deployed");
    assert!(ctx.config.get(MENU).await.expect("read").is_some());
}

/// Sixty-eighth review BI13: a person who turns maintenance off while a deploy runs opens a
/// half-changed site. The deploy says so, when it ends well and when it stops.
#[corlith_db::test]
async fn bi13_a_deploy_says_that_somebody_opened_the_site(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    let actor = Actor::testing_operator();
    let begun = async || {
        builder(&db, &notes, true, false)
            .deploying(actor.clone(), Begin::new(DEFAULT_RETRY_AFTER, false))
            .setup()
            .await
            .expect("begun")
    };
    let setup = begun().await;
    maintenance_off(ctx, &actor).await.expect("opened");
    notes.fails.store(true, Ordering::SeqCst);
    let error = deploy::run(setup.context(), &actor, options())
        .await
        .expect_err("fails")
        .to_string();
    assert!(error.contains("maintenance is off"), "{error}");
    assert!(!error.contains("stays on"), "{error}");

    notes.fails.store(false, Ordering::SeqCst);
    let setup = begun().await;
    maintenance_off(ctx, &actor).await.expect("opened");
    let report = deploy::run(setup.context(), &actor, options())
        .await
        .expect("deployed");
    assert!(!report.maintenance);
    let said = |report: &deploy::Report| {
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("turned maintenance off"))
    };
    assert!(said(&report), "{:?}", report.warnings);
    let report = deploy::run(ctx, &actor, options()).await.expect("again");
    assert!(!said(&report), "{:?}", report.warnings);
}

/// A refused import is the deploy's failure, with what was wrong where it was.
#[corlith_db::test]
async fn a_refused_import_stops_the_deploy(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    let documents = Documents::from_values(
        [("no.such_document".to_owned(), json!({}))]
            .into_iter()
            .collect(),
    )
    .expect("documents");
    let error = deploy::run(
        ctx,
        &Actor::testing_operator(),
        Options {
            documents: Some(documents),
            ..options()
        },
    )
    .await
    .expect_err("refused");
    assert!(matches!(error, Error::Validation(_)), "{error}");
    assert!(error.to_string().contains("no.such_document"), "{error}");
    assert_eq!(notes.runs.load(Ordering::SeqCst), 0);
    let last = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_eq!(last.phase, Phase::Configuration);
    assert!(ctx.maintenance.now().await.is_some());
}

/// A step that leaves something is reported and stays waiting; the deploy ends.
#[corlith_db::test]
async fn an_unfinished_step_is_tried_again(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    notes.unfinished.store(true, Ordering::SeqCst);
    let report = deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect("deployed");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("one bed is hidden")),
        "{:?}",
        report.warnings
    );
    assert!(!report.maintenance);
    assert_eq!(step(ctx).await, StepState::Waiting);
}

#[corlith_db::test]
async fn a_persons_maintenance_outlives_a_deploy(db: Db) {
    let (app, _notes) = site(&db).await;
    let ctx = app.context();
    let actor = Actor::testing_operator();
    maintenance_on(ctx, &actor, 60).await.expect("on");
    let report = deploy::run(ctx, &actor, options()).await.expect("deployed");
    assert!(report.maintenance);
    let on = ctx.maintenance.now().await.expect("still on");
    assert_eq!((on.retry_after, on.deploy), (60, None));
    maintenance_off(ctx, &actor).await.expect("off");

    let report = deploy::run(
        ctx,
        &actor,
        Options {
            keep_maintenance: true,
            ..options()
        },
    )
    .await
    .expect("deployed");
    assert!(report.maintenance, "kept as asked");
    assert!(ctx.maintenance.now().await.is_some());
}

/// Begun before the migrations: maintenance is on when they fail, and the failure is recorded.
#[corlith_db::test]
async fn a_failing_migration_is_the_deploys_failure(db: Db) {
    let notes = Arc::new(Notes::default());
    let app = builder(&db, &notes, false, false)
        .build()
        .await
        .expect("the earlier version");
    let ctx = app.context();
    let begin = || Begin::new(DEFAULT_RETRY_AFTER, false);
    let error = builder(&db, &notes, true, true)
        .deploying(Actor::testing_operator(), begin())
        .setup()
        .await
        .expect_err("the migration fails");
    assert!(error.to_string().contains("migrations"), "{error}");
    let last = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_eq!((last.state, last.phase), (State::Failed, Phase::Migrations));
    assert!(ctx.maintenance.now().await.is_some());

    // Put right, the next one goes on and ends it.
    let setup = builder(&db, &notes, true, false)
        .deploying(Actor::testing_operator(), begin())
        .setup()
        .await
        .expect("starts");
    let running = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_eq!(running.state, State::Running, "begun with the build");
    let report = deploy::run(setup.context(), &Actor::testing_operator(), options())
        .await
        .expect("deployed");
    assert_eq!(report.run, running.run, "the same deploy went on");
    assert_eq!(ctx.maintenance.now().await, None);
}

/// One at a time: a second is refused and changes nothing; one taken over from ends without
/// touching the other's record or maintenance.
#[corlith_db::test]
async fn one_deploy_runs_at_a_time(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    let actor = Actor::testing_operator();
    let killed = builder(&db, &notes, true, false)
        .deploying(actor.clone(), Begin::new(DEFAULT_RETRY_AFTER, false))
        .setup()
        .await
        .expect("begun");
    let first = deploy::last(ctx).await.expect("read").expect("a deploy");
    let refused = deploy::run(ctx, &actor, options())
        .await
        .expect_err("refused");
    assert!(matches!(refused, Error::Conflict(_)), "{refused}");
    assert_eq!(
        deploy::last(ctx).await.expect("read").expect("a deploy"),
        first
    );
    let second = builder(&db, &notes, true, false)
        .deploying(actor.clone(), Begin::new(DEFAULT_RETRY_AFTER, true))
        .setup()
        .await
        .expect("taken over");
    let running = deploy::last(ctx).await.expect("read").expect("a deploy");
    assert_ne!(running.run, first.run);
    let report = deploy::run(killed.context(), &actor, options())
        .await
        .expect("ends");
    assert!(report.maintenance, "the other's maintenance stays");
    assert_eq!(
        deploy::last(ctx).await.expect("read").expect("a deploy"),
        running
    );
    let report = deploy::run(second.context(), &actor, options())
        .await
        .expect("ends");
    assert!(!report.maintenance);
}

/// A module installed new has nothing to upgrade; a step whose name is malformed does not start.
#[corlith_db::test]
async fn a_new_modules_steps_are_done(db: Db) {
    let notes = Arc::new(Notes::default());
    let app = builder(&db, &notes, true, false)
        .build()
        .await
        .expect("installed");
    assert_eq!(step(app.context()).await, StepState::Done);
    deploy::run(app.context(), &Actor::testing_operator(), options())
        .await
        .expect("deployed");
    assert_eq!(notes.runs.load(Ordering::SeqCst), 0);
}

async fn holder(ctx: &AppContext, permission: &str, stepped_up: bool) -> Actor {
    let name = format!(
        "{}{}",
        permission.replace('.', "_"),
        if stepped_up { "" } else { "_unconfirmed" }
    );
    ctx.roles
        .create(
            &corlith_auth::testing::authorized(),
            NewRole {
                name: name.clone(),
                label: name.clone(),
                ..NewRole::default()
            },
        )
        .await
        .expect("role");
    ctx.roles
        .set_permissions(&corlith_auth::testing::authorized(), &name, [permission])
        .await
        .expect("grant");
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(
                &name,
                format!("{name}@example.com"),
                "correct horse battery",
            ),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            [name.as_str()],
        )
        .await
        .expect("roles");
    let principal = ctx
        .access
        .principal_for(Some(user.id))
        .await
        .expect("principal");
    Actor::for_request(
        &principal,
        Origin::testing(Bearer::Session, stepped_up).with_session("0123456789abcdef".to_owned()),
        Source::Admin,
    )
}

/// A deploy, and marking a step, ask for the permission and the step-up; what is refused changes
/// nothing.
#[corlith_db::test]
async fn deploying_and_marking_are_gated(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    let other = holder(ctx, "site.status", true).await;
    let not_confirmed = holder(ctx, SITE_DEPLOY, false).await;
    for (who, actor) in [("without it", &other), ("not confirmed", &not_confirmed)] {
        deploy::run(ctx, actor, options())
            .await
            .map(|_| ())
            .expect_err(who);
        for undo in [false, true] {
            mark(ctx, actor, undo).await.expect_err(who);
        }
    }
    assert_eq!(notes.runs.load(Ordering::SeqCst), 0);
    assert_eq!(deploy::last(ctx).await.expect("read"), None);
    assert_eq!(ctx.maintenance.now().await, None);
    assert_eq!(step(ctx).await, StepState::Waiting);
    assert!(records(ctx, "deploy.step").await.is_empty());
}

/// Marking through its tool, as an account.
async fn mark(ctx: &AppContext, actor: &Actor, undo: bool) -> Result<Value> {
    use corlith_kernel::tools::{self, Flags, Front, Invoker};
    let mut principal = ctx.access.principal_for(actor.user_id()).await?;
    // Past the executor's permission check, to the tool's own (the gate's is tested beside it).
    principal.is_admin = true;
    tools::run(
        ctx,
        &Invoker::of(principal, actor.clone(), Front::Cli),
        "deploy.mark",
        json!({ "step": STEP, "undo": undo }),
        Flags::default(),
    )
    .await
    .map(|ran| ran.output)
}

#[corlith_db::test]
async fn a_step_is_marked_and_unmarked_on_record(db: Db) {
    let (app, notes) = site(&db).await;
    let ctx = app.context();
    let holder = holder(ctx, SITE_DEPLOY, true).await;
    let marked = mark(ctx, &holder, false).await.expect("marked");
    assert_eq!(
        (&marked["done"], &marked["changed"]),
        (&json!(true), &json!(true))
    );
    let again = mark(ctx, &holder, false).await.expect("marked");
    assert_eq!(again["changed"], false);
    deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect("deployed");
    assert_eq!(notes.runs.load(Ordering::SeqCst), 0, "marked: not run");
    mark(ctx, &holder, true).await.expect("unmarked");
    deploy::run(ctx, &Actor::testing_operator(), options())
        .await
        .expect("deployed");
    assert_eq!(notes.runs.load(Ordering::SeqCst), 1, "to be done again");
    assert_eq!(
        records(ctx, "deploy.step").await,
        [
            json!({ "done": true, "how": "marked" }),
            json!({ "done": false }),
            json!({ "done": true, "how": "ran" }),
        ]
    );
}
