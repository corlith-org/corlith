//! Eighty-fourth review, part 1: a choice of update emails that whoever typed the address made.

mod common;

use std::collections::BTreeSet;

use common::{Harness, migrate};
use corlith_auth::{NewRole, NewUser, SCHEMA, UserStatus};
use corlith_db::Db;
use corlith_db::sea_query::{Expr, ExprTrait, Query};
use uuid::Uuid;

async fn wants(db: &Db, id: Uuid) -> (bool, bool) {
    let row = Query::select()
        .column("updates_opt_in")
        .expr(Expr::col("updates_opt_in_at").is_not_null())
        .from("users")
        .and_where(Expr::col("id").eq(id))
        .to_owned();
    db.fetch_one(&row).await.expect("reads")
}

/// What an earlier version stored for accounts that never confirmed their address goes with the
/// update, whatever their status by then; a confirmed account keeps its choice.
#[corlith_db::test]
async fn the_choice_of_whoever_never_confirmed_is_cleared(db: Db) {
    let (last, before) = SCHEMA.split_last().expect("migrations");
    assert_eq!(last.name, "0009_updates_of_the_confirmed");
    db.migrate(before).await.expect("the version before");
    let at = corlith_db::Timestamp::now();
    let mut stored = Vec::new();
    for (name, status, confirmed) in [
        ("waiting", UserStatus::Pending, false),
        ("let_in", UserStatus::Active, false),
        ("confirmed", UserStatus::Active, true),
    ] {
        let id = Uuid::now_v7();
        let insert = Query::insert()
            .into_table("users")
            .columns([
                "id",
                "username",
                "username_folded",
                "email",
                "email_folded",
                "password_hash",
                "status",
                "email_verified_at",
                "updates_opt_in",
                "updates_opt_in_at",
                "created_at",
                "updated_at",
            ])
            .values([
                id.into(),
                name.into(),
                name.into(),
                format!("{name}@example.com").into(),
                format!("{name}@example.com").into(),
                "none".into(),
                status.as_str().into(),
                confirmed.then_some(at).into(),
                true.into(),
                Some(at).into(),
                at.into(),
                at.into(),
            ])
            .expect("a row")
            .to_owned();
        db.execute(&insert).await.expect("stored");
        stored.push((id, confirmed));
    }
    migrate(&db).await;
    for (id, kept) in stored {
        assert_eq!(wants(&db, id).await, (kept, kept));
    }
}

/// Of the changes of status only the one that makes the account active clears it, and only for
/// whoever never confirmed their address.
#[corlith_db::test]
async fn a_confirmed_account_let_in_again_keeps_its_choice(db: Db) {
    let h = Harness::new(db.clone()).await;
    let gate = corlith_auth::testing::authorized();
    let new = NewUser::new("ann", "ann@example.com", common::PASSWORD);
    let ann = h.users.create(&gate, new).await.expect("ann");
    for confirmed in [true, false] {
        let at = confirmed.then(corlith_db::Timestamp::now);
        let chosen = Query::update()
            .table("users")
            .value("updates_opt_in", true)
            .value("updates_opt_in_at", corlith_db::Timestamp::now())
            .value("email_verified_at", at)
            .and_where(Expr::col("id").eq(ann.id))
            .to_owned();
        db.execute(&chosen).await.expect("chosen");
        for status in [UserStatus::Blocked, UserStatus::Active] {
            let change = corlith_auth::UserUpdate {
                status: Some(status),
                ..Default::default()
            };
            let changed = h.users.update(&gate, ann.id, change).await;
            changed.expect("changed");
        }
        assert_eq!(wants(&db, ann.id).await, (confirmed, confirmed));
    }
}

/// Accounts made at random, read together and alone: the rule is written twice, since one account by
/// itself takes fewer statements, and this holds the two together (eighty-fifth review).
#[corlith_db::test]
async fn cb_principals_are_the_same_together_and_alone(db: Db) {
    let h = Harness::new(db.clone()).await;
    let gate = corlith_auth::testing::authorized();
    let first = h.user("first").await.id;
    let (hash,): (Option<String>,) = db
        .fetch_one(
            &Query::select()
                .column("password_hash")
                .from("users")
                .and_where(Expr::col("id").eq(first))
                .to_owned(),
        )
        .await
        .expect("hash");
    let names: Vec<String> = (0..12).map(|n| format!("role_{n}")).collect();
    for (n, role) in names.iter().enumerate() {
        let new = NewRole {
            name: role.clone(),
            label: role.clone(),
            is_admin: n % 5 == 4,
            ..NewRole::default()
        };
        h.roles.create(&gate, new).await.expect("role");
        for p in ["content.view", "content.edit", "user.view"]
            .iter()
            .take(if n % 5 == 4 { 0 } else { n % 4 })
        {
            h.roles.grant(&gate, role, p).await.expect("grant");
        }
    }
    let mut x: u32 = 85;
    let mut next = |below: u32| {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (x >> 16) % below
    };
    let now = corlith_db::Timestamp::now();
    let mut ids = vec![first, first, Uuid::nil()];
    for n in 0..700_u32 {
        let id = Uuid::now_v7();
        ids.push(id);
        let status = ["active", "active", "active", "blocked", "pending"][next(5) as usize];
        let insert = Query::insert()
            .into_table("users")
            .columns([
                "id",
                "username",
                "username_folded",
                "email",
                "email_folded",
                "password_hash",
                "status",
                "credential_epoch",
                "created_at",
                "updated_at",
            ])
            .values([
                id.into(),
                format!("u{n}").into(),
                format!("u{n}").into(),
                format!("u{n}@e.org").into(),
                format!("u{n}@e.org").into(),
                hash.clone().into(),
                status.into(),
                i64::from(next(9)).into(),
                now.into(),
                now.into(),
            ])
            .expect("row")
            .to_owned();
        db.execute(&insert).await.expect("user");
        for role in (0..next(4)).map(|_| next(12)).collect::<BTreeSet<_>>() {
            let insert = Query::insert()
                .into_table("user_roles")
                .columns(["user_id", "role"])
                .values([id.into(), names[role as usize].clone().into()])
                .expect("row")
                .to_owned();
            db.execute(&insert).await.expect("held");
        }
        for role in (0..next(3)).map(|_| next(12)).collect::<BTreeSet<_>>() {
            let ends =
                chrono::Utc::now() + chrono::TimeDelta::hours(if next(2) == 0 { 1 } else { -1 });
            let insert = Query::insert()
                .into_table("role_loans")
                .columns(["user_id", "role", "given_by", "ends_at"])
                .values([
                    id.into(),
                    names[role as usize].clone().into(),
                    "plugin:x".into(),
                    corlith_db::Timestamp::saturating(ends).into(),
                ])
                .expect("row")
                .to_owned();
            db.execute(&insert).await.expect("lent");
        }
    }
    let together = h.access.principals(&ids).await.expect("together");
    let mut compared = 0;
    for id in &ids {
        let alone = h.access.principal_for(Some(*id)).await.expect("alone");
        match together.get(id) {
            Some((principal, epoch)) => {
                compared += 1;
                assert_eq!(*principal, alone);
                assert_eq!(*epoch, h.users.credential_epoch(*id).await.expect("epoch"));
            }
            None => assert_eq!(alone.user, None),
        }
    }
    assert!(compared > 300);
    assert!(h.access.principals(&[]).await.expect("none").is_empty());
    // Without the role everybody signed in has.
    db.execute(
        &Query::delete()
            .from_table("roles")
            .and_where(Expr::col("name").eq("authenticated"))
            .to_owned(),
    )
    .await
    .expect("gone");
    let together = h.access.principals(&ids).await.expect("together");
    for (id, (principal, _)) in &together {
        assert_eq!(
            *principal,
            h.access.principal_for(Some(*id)).await.expect("alone")
        );
    }
}
