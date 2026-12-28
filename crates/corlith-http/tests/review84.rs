//! Eighty-fourth review, part 1: a server process of the version before `user_id` was a column of
//! the session table writes to that table beside one of this version (a rolling upgrade).

use corlith_db::sea_query::{Expr, ExprTrait, Query, TableRef};
use corlith_db::{Backend, Db};
use corlith_http::session::{self, SESSION_TABLE};
use serde_json::{Value, json};
use tower_sessions::SessionStore;
use tower_sessions::cookie::time::{Duration, OffsetDateTime};
use tower_sessions::session::{Id, Record};
use uuid::Uuid;

fn table(db: &Db) -> TableRef {
    match db.backend() {
        Backend::Postgres => ("tower_sessions", "session").into(),
        _ => SESSION_TABLE.into(),
    }
}

fn record(data: Value) -> Record {
    Record {
        id: Id::default(),
        data: serde_json::from_value(data).expect("a map"),
        expiry_date: OffsetDateTime::now_utc() + Duration::minutes(5),
    }
}

async fn data_of(db: &Db, id: &Id) -> Vec<u8> {
    let select = Query::select()
        .column("data")
        .from(table(db))
        .and_where(Expr::col("id").eq(session::stored_id(id).to_string()))
        .to_owned();
    let (data,): (Vec<u8>,) = db.fetch_one(&select).await.expect("reads");
    data
}

async fn found(db: &Db, user: Uuid) -> usize {
    let (found, complete) = session::stored_sessions(db, user, "marker", 100)
        .await
        .expect("looked");
    assert!(complete);
    found.len()
}

/// What the older process writes: the row without the column. A row it makes says nothing (`NULL`)
/// and is found; one it changes keeps what the newer process wrote there.
async fn older_writes(db: &Db, id: &Id, user: Uuid, new_row: bool) {
    // The bytes of a session that `user` is signed in on, as the store encodes them.
    let store = session::store_for(db).await.expect("store");
    let mut like = record(json!({ "corlith.user_id": user }));
    if new_row {
        like.id = *id;
    }
    store.create(&mut like).await.expect("creates");
    let mut write = Query::update();
    write.table(table(db));
    if new_row {
        // An INSERT of the three columns it knows leaves `NULL` in the fourth.
        write.value("user_id", None::<String>);
    } else {
        write.value("data", data_of(db, &like.id).await);
    }
    write.and_where(Expr::col("id").eq(session::stored_id(id).to_string()));
    db.execute(&write).await.expect("writes");
    if !new_row {
        store.delete(&like.id).await.expect("deletes");
    }
}

#[corlith_db::test]
async fn a_session_an_older_process_made_is_found_and_ended(db: Db) {
    session::store_for(&db).await.expect("store");
    let (ann, id) = (Uuid::now_v7(), Id::default());
    older_writes(&db, &id, ann, true).await;
    assert_eq!(found(&db, ann).await, 1);
    let key = session::stored_id(&id).to_string();
    assert!(session::end_stored(&db, ann, &key).await.expect("ends"));
    assert_eq!(found(&db, ann).await, 0);
}

/// Another's name left in the column shows nobody a session that is not theirs, and lets nobody
/// end it.
#[corlith_db::test]
async fn a_stale_owner_gives_nobody_anothers_session(db: Db) {
    let store = session::store_for(&db).await.expect("store");
    let (ann, bob) = (Uuid::now_v7(), Uuid::now_v7());
    let mut row = record(json!({ "corlith.user_id": bob }));
    store.create(&mut row).await.expect("creates");
    older_writes(&db, &row.id, ann, false).await;
    assert_eq!(found(&db, bob).await, 0, "ann's session under bob's name");
    let key = session::stored_id(&row.id).to_string();
    assert!(!session::end_stored(&db, bob, &key).await.expect("refuses"));
    // Printed, not asserted: ann does not see it either until the newer process saves it.
    eprintln!("REVIEW84A stale: ann sees {}", found(&db, ann).await);
}
