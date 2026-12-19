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
use corlith_db::Db;
use corlith_media::FileStatus;
use uuid::Uuid;

/// The holds are process-wide: one test at a time.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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
        Arc::new(tokio::sync::Barrier::new(2)),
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
    let (arrive, release) = (
        Arc::new(tokio::sync::Barrier::new(3)),
        Arc::new(tokio::sync::Barrier::new(3)),
    );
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
