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

#[corlith_db::test]
async fn z5_two_saves_naming_one_new_file_at_once_both_succeed(db: Db) {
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
