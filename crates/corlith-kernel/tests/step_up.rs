//! Third review T16: step-up failures are counted atomically across server instances.

use corlith_auth::NewUser;
use corlith_db::Db;
use corlith_kernel::step_up::{self, MAX_FAILURES, StepUp};
use corlith_kernel::{App, AppBuilder};

async fn app(db: Db) -> App {
    AppBuilder::testing(db).build().await.expect("builds")
}

/// Two instances, many concurrent wrong guesses: no more than the budget is ever
/// checked, and the right password is then refused too until the window passes.
#[corlith_db::test]
async fn t16_concurrent_step_ups_never_exceed_the_budget(db: Db) {
    let first = app(db.clone()).await;
    let second = app(db).await;
    let user = first
        .context()
        .users
        .create(
            &corlith_auth::testing::authorized(),
            NewUser::new("root", "root@example.com", "the real passphrase"),
        )
        .await
        .expect("user");
    let contexts = [first.context().clone(), second.context().clone()];
    let mut attempts = tokio::task::JoinSet::new();
    for i in 0..16 {
        let ctx = contexts[i % 2].clone();
        attempts
            .spawn(async move { step_up::confirm_password(&ctx, user.id, "a wrong guess").await });
    }
    let outcomes = attempts.join_all().await;
    let checked = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Ok(StepUp::WrongPassword)))
        .count();
    assert!(checked <= MAX_FAILURES, "{checked} guesses were checked");
    // Then one guess after another, alternating instances: the total checked stays within
    // the budget, and then even the right password is refused.
    let mut total = checked;
    for i in 0.. {
        match step_up::confirm_password(&contexts[i % 2], user.id, "a wrong guess").await {
            Ok(StepUp::WrongPassword) => total += 1,
            Ok(StepUp::Throttled(_)) => break,
            other => panic!("{other:?}"),
        }
        assert!(total <= MAX_FAILURES, "{total} guesses were checked");
    }
    assert!(matches!(
        step_up::confirm_password(&contexts[1], user.id, "the real passphrase").await,
        Ok(StepUp::Throttled(_))
    ));
}
