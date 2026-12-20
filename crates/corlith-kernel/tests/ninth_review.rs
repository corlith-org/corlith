//! Exploit tests for the ninth security review, kernel side, on every backend: format
//! widening by filter order and by delete-then-recreate, and grants of deleted formats (Z5);
//! format permissions on another instance (Z6); the cost of rendering on cached pages (Z7,
//! a measurement); and reset-link audit records hidden in the summary (Z8). Each performs the
//! attack and asserts that it fails; the test names carry the finding id.

use std::net::{IpAddr, Ipv6Addr};
use std::sync::Arc;
use std::time::Instant;

use corlith_auth::{NewRole, NewUser, User};
use corlith_core::settings::Registration;
use corlith_core::{Error, Identifier};
use corlith_db::Db;
use corlith_entity::FormattedText;
use corlith_jobs::testing::InlineRunner;
use corlith_kernel::config_transfer::Documents;
use corlith_kernel::governance::{self, Actor, AuditQuery};
use corlith_kernel::text::TEXT_ADMINISTER;
use corlith_kernel::{App, AppBuilder, AppContext};
use corlith_mail::testing::MemoryTransport;
use corlith_text::{FilterConfig, Limits, RawHtml, TextFormat};
use serde_json::Value;

const PASSWORD: &str = "correct horse battery staple";

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

async fn role(ctx: &AppContext, name: &str, permissions: &[&str]) {
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        NewRole {
            name: name.to_owned(),
            label: name.to_owned(),
            position: 0,
            is_admin: false,
        },
    )
    .await
    .expect("role");
    ctx.roles
        .set_permissions(
            &corlith_auth::testing::authorized(),
            name,
            permissions.iter().copied(),
        )
        .await
        .expect("grants");
}

async fn user(ctx: &AppContext, username: &str, roles: &[&str]) -> User {
    let user = ctx
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new(username, format!("{username}@example.com"), PASSWORD),
        )
        .await
        .expect("user");
    ctx.users
        .assign_roles(
            &corlith_auth::testing::authorized(),
            user.id,
            roles.iter().copied(),
        )
        .await
        .expect("roles");
    user
}

fn documents(entries: &[(String, Value)]) -> Documents {
    let dir = tempfile::tempdir().expect("dir");
    for (name, value) in entries {
        std::fs::write(
            dir.path().join(format!("{name}.yml")),
            serde_yaml_ng::to_string(value).expect("yaml"),
        )
        .expect("written");
    }
    Documents::from_dir(dir.path()).expect("documents")
}

/// The stored formats, with `name` replaced by `value` (or left out when `None`).
async fn formats_with(ctx: &AppContext, name: &str, value: Option<Value>) -> Documents {
    let mut all: Vec<(String, Value)> = ctx
        .config
        .list("text.format.")
        .await
        .expect("stored")
        .into_iter()
        .filter(|(stored, _)| stored != name)
        .collect();
    if let Some(value) = value {
        all.push((name.to_owned(), value));
    }
    documents(&all)
}

fn doc(format: &TextFormat) -> Value {
    serde_json::to_value(format).expect("json")
}

async fn grants_of(ctx: &AppContext, role: &str) -> Vec<String> {
    ctx.roles
        .permissions_of(role)
        .await
        .expect("grants")
        .into_iter()
        .collect()
}

// ---------------------------------------------------------------------------------------
// Z5

/// Z5 (a): a limited `text.administer` actor moves `escape_text` before `markdown` in a format
/// that escaped Markdown's output. Every filter is still there; authors would get Markdown's
/// links and images. It must be refused.
#[corlith_db::test]
async fn z5_moving_escape_text_before_markdown_needs_full_authority(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "typesetter", &["admin.access", TEXT_ADMINISTER]).await;
    let typesetter = Actor::unattended(user(ctx, "tess", &["typesetter"]).await.id);
    let markdown = FilterConfig::Markdown {
        raw_html: RawHtml::Escape,
        tables: false,
        strikethrough: false,
    };
    let mut quoted = TextFormat::markdown().expect("built in");
    quoted.name = Identifier::new("quoted").expect("name");
    quoted.label = "Quoted Markdown".into();
    quoted.filters = vec![markdown.clone(), FilterConfig::EscapeText];
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        formats_with(ctx, "text.format.quoted", Some(doc(&quoted))).await,
        false,
    )
    .await
    .expect("an administrator adds it");
    let mut reordered = quoted.clone();
    reordered.filters = vec![FilterConfig::EscapeText, markdown];
    let refused = governance::import_config(
        ctx,
        &typesetter,
        formats_with(ctx, "text.format.quoted", Some(doc(&reordered))).await,
        false,
    )
    .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "Z5: a limited actor reordered the filters: {refused:?}"
    );
    // Through the admin's save, too.
    let refused = corlith_kernel::text::save_format(ctx, &typesetter, reordered).await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "Z5: {refused:?}"
    );
}

/// Z5 (b), (c): a limited actor deletes `basic` through one import and recreates it, with
/// filters added and ceiling limits, through another. The recreation must be refused, and the
/// deleted format's grants must be gone (not revived by a later recreation).
#[corlith_db::test]
async fn z5_delete_then_recreate_does_not_launder_a_widening_and_grants_are_retired(db: Db) {
    let app = app(db).await;
    let ctx = app.context();
    role(ctx, "typesetter", &["admin.access", TEXT_ADMINISTER]).await;
    let typesetter = Actor::unattended(user(ctx, "tess", &["typesetter"]).await.id);
    assert!(
        grants_of(ctx, "authenticated")
            .await
            .contains(&"text.format.basic.use".to_owned())
    );
    governance::import_config(
        ctx,
        &typesetter,
        formats_with(ctx, "text.format.basic", None).await,
        false,
    )
    .await
    .expect("deleting is narrowing");
    assert!(
        !grants_of(ctx, "authenticated")
            .await
            .contains(&"text.format.basic.use".to_owned()),
        "Z5: the deleted format's grant survived"
    );
    // Within basic HTML, so judging it by that alone let it through: only its limits are
    // raised to the ceiling (a render-cost attack with Z7).
    let mut recreated = TextFormat::basic().expect("built in");
    recreated.limits = Limits::CEILING;
    let refused = governance::import_config(
        ctx,
        &typesetter,
        formats_with(ctx, "text.format.basic", Some(doc(&recreated))).await,
        false,
    )
    .await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "Z5: a limited actor recreated a deleted format wider: {refused:?}"
    );
    // An administrator may recreate it; it starts with no grants.
    governance::import_config(
        ctx,
        &Actor::testing_operator(),
        formats_with(ctx, "text.format.basic", Some(doc(&recreated))).await,
        false,
    )
    .await
    .expect("an administrator recreates it");
    assert!(
        !grants_of(ctx, "authenticated")
            .await
            .contains(&"text.format.basic.use".to_owned()),
        "Z5: the old grant revived with the recreated format"
    );
}

// ---------------------------------------------------------------------------------------
// Z6

/// Z6: a full administrator widens `basic` on instance A (it becomes restricted there). On
/// instance B, which declared it unrestricted, granting it to `anonymous` must be refused.
#[corlith_db::test]
async fn z6_another_instance_refuses_grants_a_format_change_made_restricted(db: Db) {
    let one = app(db.clone()).await;
    let two = app(db).await;
    // B has declared the formats as they were.
    assert!(
        !two.context()
            .permissions
            .get("text.format.basic.use")
            .expect("declared")
            .restricted
    );
    let mut wider = TextFormat::basic().expect("built in");
    wider.policy = corlith_text::Policy::rich();
    corlith_kernel::text::save_format(one.context(), &Actor::testing_operator(), wider)
        .await
        .expect("an administrator widens it");
    for role in ["anonymous"] {
        let refused = governance::grant(
            two.context(),
            &Actor::testing_operator(),
            role,
            "text.format.basic.use",
            true,
        )
        .await;
        assert!(
            refused.is_err(),
            "Z6: instance B granted a restricted format to `{role}`"
        );
        assert!(
            !grants_of(two.context(), role)
                .await
                .contains(&"text.format.basic.use".to_owned())
        );
    }
    // A limited role administrator on B may not grant it at all now.
    role(
        two.context(),
        "granter",
        &["admin.access", "role.administer", "text.format.basic.use"],
    )
    .await;
    let granter = Actor::unattended(user(two.context(), "gina", &["granter"]).await.id);
    role(two.context(), "editors", &[]).await;
    let refused = governance::save_grants(
        two.context(),
        &granter,
        [(
            "editors".to_owned(),
            vec!["text.format.basic.use".to_owned()],
        )]
        .into(),
        true,
        &[],
    )
    .await;
    assert!(
        refused.is_err(),
        "Z6: a limited actor on B granted a format A made restricted"
    );
}

// ---------------------------------------------------------------------------------------
// Z7

/// Z7, a measurement: the front page's worth of formatted text (10 items of about 400 KiB of
/// basic HTML each) rendered once, then again as a cached page would (the same text): the
/// second time costs no sanitiser pass in this process, and a second process reads the
/// shared cache through `restore` once, then from its own memory. Times are printed (run with
/// `--nocapture`); the numbers in `docs/ARCHITECTURE.md` come from this test. (Sanitiser
/// passes run on the blocking pool, off the async executor; this test does not measure that.)
#[corlith_db::test]
async fn z7_cached_pages_cost_no_sanitiser_pass(db: Db) {
    let one = app(db.clone()).await;
    let two = app(db).await;
    let texts: Vec<FormattedText> = (0..10)
        .map(|n| {
            let paragraph = format!(
                "<p>Item {n}: <strong>bold</strong> and <em>words</em> {}</p>\n",
                "lorem ipsum dolor sit amet ".repeat(70)
            );
            FormattedText {
                value: paragraph.repeat(400 * 1024 / paragraph.len()),
                format: Identifier::new("basic").expect("name"),
            }
        })
        .collect();
    let page = |ctx: &AppContext| {
        let ctx = ctx.clone();
        let texts = texts.clone();
        async move {
            let started = Instant::now();
            for text in &texts {
                let html = ctx.text.render(text).await;
                assert!(html.as_str().contains("<strong>bold</strong>"));
            }
            started.elapsed()
        }
    };
    let cold = page(one.context()).await;
    let passes = one.context().text.stats().sanitiser_passes;
    let mut warm = Vec::new();
    for _ in 0..20 {
        warm.push(page(one.context()).await);
    }
    let passes_after_warm = one.context().text.stats().sanitiser_passes;
    let other_first = page(two.context()).await;
    let restores = two.context().text.stats().sanitiser_passes;
    let other_again = page(two.context()).await;
    let restores_after = two.context().text.stats().sanitiser_passes;
    warm.sort();
    println!(
        "Z7: render of 10 x {} KiB: cold {cold:?} ({passes} passes); warm median {:?}, max {:?} \
         ({} more passes over 20 pages); other process first {other_first:?} ({restores} \
         passes), then {other_again:?} ({} more)",
        texts[0].value.len() / 1024,
        warm[warm.len() / 2],
        warm[warm.len() - 1],
        passes_after_warm - passes,
        restores_after - restores,
    );
    assert_eq!(passes, 10, "one render each");
    assert_eq!(
        passes_after_warm, passes,
        "Z7: a page served again ran the sanitiser again"
    );
    assert!(restores <= 10, "{restores}");
    assert_eq!(
        restores_after, restores,
        "Z7: read back from the shared cache again"
    );
}

// ---------------------------------------------------------------------------------------
// Z8

async fn open_site(db: Db) -> App {
    AppBuilder::testing(db)
        .mail_transport(Arc::new(MemoryTransport::new()))
        .settings(|settings| settings.accounts.registration = Registration::Open)
        .build()
        .await
        .expect("builds")
}

async fn run_jobs(ctx: &AppContext) {
    InlineRunner::new(ctx.jobs.jobs().clone())
        .run_due()
        .await
        .expect("runs");
}

fn network(n: u16) -> Option<IpAddr> {
    Some(IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, n, 1, 0, 0, 0, 1)))
}

/// Z8: in the first minutes of the hour, more than `SELF_SERVICE_AUDIT_PER_HOUR` reset links
/// are caused for throwaway accounts; then one for the account under attack. Its
/// `user.reset_link` record must still be written on its own, naming the account.
#[corlith_db::test]
async fn z8_a_flood_of_reset_links_cannot_hide_a_targets_record(db: Db) {
    let app = open_site(db).await;
    let ctx = app.context();
    let requests = ctx.mail.requests().expect("sign-up is open");
    let cap = usize::try_from(governance::SELF_SERVICE_AUDIT_PER_HOUR).expect("small");
    for n in 0..=cap {
        let name = format!("throwaway{n}");
        user(ctx, &name, &[]).await;
        requests
            .request_password_reset(
                &format!("{name}@example.com"),
                network(u16::try_from(n).expect("small")),
            )
            .await
            .expect("answered");
        if n % 25 == 24 {
            run_jobs(ctx).await;
        }
    }
    run_jobs(ctx).await;
    let target = user(ctx, "target", &[]).await;
    requests
        .request_password_reset("target@example.com", network(5000))
        .await
        .expect("answered");
    run_jobs(ctx).await;
    let records = governance::audit_log(
        ctx,
        &AuditQuery {
            action: Some("user.reset_link".to_owned()),
            limit: 500,
            ..AuditQuery::default()
        },
    )
    .await
    .expect("log")
    .entries;
    let named = records.iter().any(|entry| {
        let entry = serde_json::to_value(entry).expect("json");
        let named = entry["target"].as_str().unwrap_or_default();
        named.contains(&target.id.to_string())
    });
    assert!(
        named,
        "Z8: the target's reset link was only counted ({} records written one by one)",
        records.len()
    );
    // The summary of what was only counted names accounts to investigate from.
    governance::prune_sign_ups(ctx).await.expect("prunes");
    assert!(
        governance::verify_audit_chain(ctx)
            .await
            .expect("verifies")
            .intact
    );
}
