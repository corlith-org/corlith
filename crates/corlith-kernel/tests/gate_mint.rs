//! Fourth review F8: no process-wide mint to claim. A mint made by other code cannot lock
//! the gate out (the gate's mint is made when the application is built and owned by it),
//! and its witnesses are refused by the application's own user and role services.

use corlith_core::Error;
use corlith_db::Db;
use corlith_kernel::AppBuilder;
use corlith_kernel::governance::{self, Actor};

/// F8 exploit (first written against the process-wide `GateMint::claim`, which locked the
/// gate out when claimed first): other code minting before the application is built.
#[corlith_db::test]
async fn f8_claiming_the_mint_first_cannot_lock_the_gate_out(db: Db) {
    let stolen = corlith_auth::GateMint::new();
    let app = AppBuilder::testing(db)
        .build()
        .await
        .expect("F8: claiming the mint first locked the authority gate out");
    let ctx = app.context();
    governance::create_role(
        ctx,
        &Actor::testing_operator(),
        corlith_auth::NewRole {
            name: "editor".into(),
            label: "Editor".into(),
            ..corlith_auth::NewRole::default()
        },
    )
    .await
    .expect("the gate changes authority");
    // A foreign mint's witness does not work on the application's services, and their
    // binding cannot be replaced.
    let refused = ctx.roles.delete(&stolen.witness(), "editor").await;
    assert!(
        matches!(refused, Err(Error::AccessDenied(_))),
        "{refused:?}"
    );
    assert!(ctx.roles.clone().bound_to(&stolen).is_err());
    assert!(ctx.users.clone().bound_to(&stolen).is_err());
    assert!(ctx.roles.get("editor").await.is_ok());
}
