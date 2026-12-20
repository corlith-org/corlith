//! Thirty-third review Z5: two saves naming the same new (temporary) file at once. Each adds
//! its reference — on MySQL and MariaDB the foreign key takes a shared lock on the file's row
//! — and then makes the file permanent, which needs the row exclusively. Held between the two
//! steps until both have added their reference, the saves deadlocked and the database aborted
//! one. The file's row is now locked first, in id order, so the second save waits for the
//! first instead. (Its own binary: the hold is process-wide.)

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use corlith_db::{Backend, Db};
use corlith_media::FileStatus;
use uuid::Uuid;

/// The holds are process-wide: one test at a time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A barrier for `parties` that meet inside their write transactions. SQLite has one writer:
/// a save's `BEGIN IMMEDIATE` waits until the save holding the write lock commits, so no two
/// of them are ever inside at once and the parties cannot meet. Each would instead wait out
/// its hold with the write lock taken, while the others wait for it within SQLite's busy
/// timeout — a hold of the test's making that a later writer could outlast and then fail with
/// "database is locked". There the barrier has one party: nobody waits, and the saves run one
/// after another, as SQLite runs them anyway.
fn meeting(db: &Db, parties: usize) -> Arc<tokio::sync::Barrier> {
    let parties = match db.backend() {
        Backend::Sqlite => 1,
        _ => parties,
    };
    Arc::new(tokio::sync::Barrier::new(parties))
}

#[corlith_db::test]
async fn z5_two_saves_naming_one_new_file_at_once_both_succeed(db: Db) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let env = env(db).await;
    let file = env
        .media
        .upload(
            &request("photo.png", None, Some(Uuid::now_v7())),
            &png(4, 4)[..],
            &images_only(),
        )
        .await
        .expect("uploaded")
        .file;
    assert_eq!(file.status, FileStatus::Temporary);
    // Both recordings wait, after adding their reference, until the other has added its own
    // (or two seconds have passed).
    corlith_media::files::testing::hold_after_references(Some((
        meeting(&env.db, 2),
        Duration::from_secs(2),
    )));
    let save = |holder: &'static str| {
        let (db, files) = (env.db.clone(), env.files.clone());
        tokio::spawn(async move {
            let mut tx = db.begin_write().await?;
            files.record_held_in(&mut tx, holder, &[file.id]).await?;
            tx.commit().await
        })
    };
    let (first, second) = (save("config:first"), save("config:second"));
    let first = first.await.expect("joined");
    let second = second.await.expect("joined");
    corlith_media::files::testing::hold_after_references(None);
    assert!(
        first.is_ok() && second.is_ok(),
        "a save failed: {first:?} {second:?}"
    );
    assert_eq!(env.files.references(file.id).await.expect("read").len(), 2);
    assert_eq!(
        env.files.get(file.id).await.expect("read").status,
        FileStatus::Permanent
    );
}

/// Thirty-fourth review AA5: two saves name a file that a third save releases to temporary
/// between the moment the two read its status and the moment they add their references. Before,
/// only the files read as temporary were locked: both saves skipped the lock, each took the
/// foreign key's shared lock (the reference) and each then waited for the other to update the
/// file to permanent, a deadlock on MySQL and MariaDB. Every named file's row is now locked
/// before its reference is added. (Discriminates on MySQL and MariaDB; PostgreSQL's foreign key
/// lock does not conflict with the update, and SQLite has one writer.)
#[corlith_db::test]
async fn aa5_a_file_released_between_the_read_and_the_lock_does_not_deadlock(db: Db) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let env = env(db).await;
    let file = env
        .media
        .upload(
            &request("photo.png", None, Some(Uuid::now_v7())),
            &png(5, 5)[..],
            &images_only(),
        )
        .await
        .expect("uploaded")
        .file;
    let mut tx = env.db.begin_write().await.expect("began");
    env.files
        .record_held_in(&mut tx, "config:keeper", &[file.id])
        .await
        .expect("recorded");
    tx.commit().await.expect("committed");
    assert_eq!(
        env.files.get(file.id).await.expect("read").status,
        FileStatus::Permanent
    );
    let (arrive, release) = (meeting(&env.db, 3), meeting(&env.db, 3));
    let wait = Duration::from_secs(2);
    corlith_media::files::testing::hold_after_files_locked(Some((
        Arc::clone(&arrive),
        Arc::clone(&release),
        wait,
    )));
    let save = |holder: &'static str| {
        let (db, files) = (env.db.clone(), env.files.clone());
        tokio::spawn(async move {
            let mut tx = db.begin_write().await?;
            files.record_held_in(&mut tx, holder, &[file.id]).await?;
            tx.commit().await
        })
    };
    let (first, second) = (save("config:first"), save("config:second"));
    let _ = tokio::time::timeout(wait, arrive.wait()).await;
    // The keeper lets go of the file: it becomes temporary (unless a save holds it). Naming
    // nothing, it reads no file and is not held.
    let mut tx = env.db.begin_write().await.expect("began");
    env.files
        .record_held_in(&mut tx, "config:keeper", &[])
        .await
        .expect("released");
    tx.commit().await.expect("committed");
    let _ = tokio::time::timeout(wait, release.wait()).await;
    let first = first.await.expect("joined");
    let second = second.await.expect("joined");
    corlith_media::files::testing::hold_after_files_locked(None);
    assert!(
        first.is_ok() && second.is_ok(),
        "a save failed: {first:?} {second:?}"
    );
    assert_eq!(env.files.references(file.id).await.expect("read").len(), 2);
    assert_eq!(
        env.files.get(file.id).await.expect("read").status,
        FileStatus::Permanent
    );
}

/// Thirty-fifth review AB4 (exploit): a recording locked the files it names, in id order, and
/// then, separately, the files it releases, in id order — two orders, not one. One holder that
/// stops naming the first file and names the second, saved beside another doing the reverse,
/// each locked its named file and then waited for the other's released one: a deadlock on
/// MySQL, MariaDB and PostgreSQL, failing one write (a configuration document or a redirect is
/// not run again). The files a recording changes or depends on are now locked in one pass, in
/// one order. (SQLite has one writer.)
#[corlith_db::test]
async fn ab4_two_holders_swapping_files_do_not_deadlock(db: Db) {
    let _serial = ONE_AT_A_TIME.lock().await;
    let env = env(db).await;
    let mut files = Vec::new();
    for shade in [6, 7] {
        files.push(
            env.media
                .upload(
                    &request("photo.png", None, Some(Uuid::now_v7())),
                    &png(shade, shade)[..],
                    &images_only(),
                )
                .await
                .expect("uploaded")
                .file
                .id,
        );
    }
    files.sort_unstable();
    let (low, high) = (files[0], files[1]);
    for (holder, file) in [("config:first", low), ("config:second", high)] {
        let mut tx = env.db.begin_write().await.expect("began");
        env.files
            .record_held_in(&mut tx, holder, &[file])
            .await
            .expect("recorded");
        tx.commit().await.expect("committed");
    }
    // Each recording waits, once it has locked what it locks first, for the other (or two
    // seconds).
    let wait = Duration::from_secs(2);
    corlith_media::files::testing::hold_after_files_locked(Some((
        meeting(&env.db, 2),
        meeting(&env.db, 2),
        wait,
    )));
    let save = |holder: &'static str, file: Uuid| {
        let (db, files) = (env.db.clone(), env.files.clone());
        tokio::spawn(async move {
            let mut tx = db.begin_write().await?;
            files.record_held_in(&mut tx, holder, &[file]).await?;
            tx.commit().await
        })
    };
    let (first, second) = (save("config:first", high), save("config:second", low));
    let first = first.await.expect("joined");
    let second = second.await.expect("joined");
    corlith_media::files::testing::hold_after_files_locked(None);
    assert!(
        first.is_ok() && second.is_ok(),
        "a recording failed: {first:?} {second:?}"
    );
    for file in [low, high] {
        assert_eq!(
            env.files.get(file).await.expect("read").status,
            FileStatus::Permanent
        );
    }
}

/// AB4 (cost): a text naming thousands of existing files — their ids are public in their
/// addresses — locked every one of their rows exclusively on every save. Now a save locks and
/// writes only what changes: the first recording of such a text stays within a bound, and saving
/// it again unchanged is quick and writes nothing.
#[corlith_db::test]
async fn ab4_a_text_naming_thousands_of_files_saves_within_a_bound(db: Db) {
    use corlith_db::sea_query::Query;
    let _serial = ONE_AT_A_TIME.lock().await;
    let env = env(db).await;
    let owner = Uuid::now_v7();
    let now = corlith_db::Timestamp::now();
    let ids: Vec<Uuid> = (0..5_000).map(|_| Uuid::now_v7()).collect();
    for chunk in ids.chunks(500) {
        let mut insert = Query::insert();
        insert.into_table("files").columns([
            "id",
            "backend",
            "storage_key",
            "size",
            "sha256",
            "mime",
            "filename",
            "owner_id",
            "visibility",
            "status",
            "created_at",
            "updated_at",
        ]);
        for id in chunk {
            insert.values_panic([
                (*id).into(),
                "local".into(),
                corlith_media::StorageKey::original(*id).as_str().into(),
                1_i64.into(),
                "0".repeat(64).into(),
                "image/png".into(),
                "a.png".into(),
                owner.into(),
                "public".into(),
                "permanent".into(),
                now.into(),
                now.into(),
            ]);
        }
        env.db.execute(&insert).await.expect("files");
    }
    let save = || async {
        let started = std::time::Instant::now();
        let mut tx = env.db.begin_write().await.expect("began");
        env.files
            .record_held_in(&mut tx, "config:long", &ids)
            .await
            .expect("recorded");
        tx.commit().await.expect("committed");
        started.elapsed()
    };
    let first = save().await;
    let again = save().await;
    assert!(
        first < Duration::from_secs(60),
        "the first save took {first:?}"
    );
    assert!(
        again < Duration::from_secs(5),
        "saving it again unchanged took {again:?}"
    );
    assert_eq!(env.files.references(ids[0]).await.expect("read").len(), 1);
}
