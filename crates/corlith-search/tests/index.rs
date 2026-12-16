//! The index on every database backend (`TEST_DATABASE_URL`): each database's own facility and
//! the term table propose the same rows for the same terms — every row whose words hold each
//! term as the start of a word, in the scope asked for — and forget what they are told to.

use std::collections::BTreeSet;

use corlith_core::MachineName;
use corlith_db::{Backend, Db, Timestamp};
use corlith_search::document::Source;
use corlith_search::index::{self, Candidates, NativeIndex, Scope, SearchIndex, TermIndex};
use corlith_search::{Document, SCHEMA, Terms};
use uuid::Uuid;

fn name(value: &str) -> MachineName {
    MachineName::new(value).expect("name")
}

fn document(id: Uuid, subtype: &str, langcode: &str, title: &str, body: &str) -> Document {
    Document::new(
        Source {
            entity_id: id,
            item_id: id,
            entity_type: name("content"),
            subtype: name(subtype),
            langcode: langcode.to_owned(),
            revision_id: id,
            source_revision: None,
            fields: vec![name("body")],
        },
        title,
        body,
    )
}

async fn proposed(
    db: &Db,
    index: &dyn SearchIndex,
    query: &str,
    langcodes: Option<&[String]>,
    open: &[&str],
    title_only: &[&str],
) -> BTreeSet<Uuid> {
    let open: Vec<String> = open.iter().map(|s| (*s).to_owned()).collect();
    let title_only: Vec<String> = title_only.iter().map(|s| (*s).to_owned()).collect();
    let scope = Scope {
        entity_type: "content",
        langcodes,
        open: &open,
        title_only: &title_only,
    };
    let Candidates::Rows(statement) = index
        .candidates(db, &Terms::parse(query), &scope)
        .await
        .expect("candidates")
    else {
        panic!("a database index proposes a statement");
    };
    let rows: Vec<(Uuid, Uuid)> = db.fetch_all(statement.as_ref()).await.expect("runs");
    rows.into_iter().map(|(id, _)| id).collect()
}

/// The same answers from `index`, whichever it is.
async fn semantics(db: &Db, index: &dyn SearchIndex) {
    let [a, b, c, d, e] = [(); 5].map(|()| Uuid::now_v7());
    for doc in [
        document(
            a,
            "article",
            "en",
            "Garden tools",
            "Spades and rakes for the allotment.",
        ),
        document(
            b,
            "article",
            "en",
            "Kitchen notes",
            "Gardening in winter; the toolshed.",
        ),
        document(
            c,
            "page",
            "en",
            "Secret garden",
            "Hidden text about orchids.",
        ),
        document(
            d,
            "article",
            "fr",
            "Outils de jardin",
            "Bêches et râteaux. Garden.",
        ),
        document(
            e,
            "article",
            "en",
            "Crème brûlée",
            "Ünïcödé façade in ÉCLAIR shops.",
        ),
    ] {
        index.store(db, &doc).await.expect("stored");
    }
    let en = vec!["en".to_owned()];
    let set = |ids: &[Uuid]| ids.iter().copied().collect::<BTreeSet<_>>();
    // Every term must start a word; anywhere in title or body for open subtypes.
    assert_eq!(
        proposed(db, index, "garden", Some(&en), &["article", "page"], &[]).await,
        set(&[a, b, c])
    );
    assert_eq!(
        proposed(db, index, "garden tool", Some(&en), &["article"], &[]).await,
        set(&[a, b])
    );
    assert_eq!(
        proposed(
            db,
            index,
            "garden orchid",
            Some(&en),
            &["article", "page"],
            &[]
        )
        .await,
        set(&[c])
    );
    // A word is not found by its middle or end.
    assert!(
        proposed(db, index, "arden", Some(&en), &["article", "page"], &[])
            .await
            .is_empty()
    );
    // Title-only subtypes are matched on their title alone.
    assert!(
        proposed(db, index, "orchids", Some(&en), &["article"], &["page"])
            .await
            .is_empty()
    );
    assert_eq!(
        proposed(db, index, "secret", Some(&en), &["article"], &["page"]).await,
        set(&[c])
    );
    // Subtypes outside the scope and other languages are not proposed.
    assert_eq!(
        proposed(db, index, "garden", Some(&en), &["article"], &[]).await,
        set(&[a, b])
    );
    assert_eq!(
        proposed(db, index, "garden", None, &["article"], &[]).await,
        set(&[a, b, d])
    );
    // Folding: case and accents do not matter, on either side.
    assert_eq!(
        proposed(
            db,
            index,
            "UNICODE eclair FACADE",
            Some(&en),
            &["article"],
            &[]
        )
        .await,
        set(&[e])
    );
    assert_eq!(
        proposed(db, index, "creme brulee", Some(&en), &["article"], &[]).await,
        set(&[e])
    );
    let fr = vec!["fr".to_owned()];
    assert_eq!(
        proposed(db, index, "beches rat", Some(&fr), &["article"], &[]).await,
        set(&[d])
    );
    // Replacing a document replaces its words.
    index
        .store(
            db,
            &document(a, "article", "en", "Lawn mowers", "Nothing else."),
        )
        .await
        .expect("replaced");
    assert_eq!(
        proposed(db, index, "garden", Some(&en), &["article"], &[]).await,
        set(&[b])
    );
    assert_eq!(
        proposed(db, index, "mower", Some(&en), &["article"], &[]).await,
        set(&[a])
    );
    // Removed documents are gone.
    index.remove(db, &[a, b]).await.expect("removed");
    assert!(
        proposed(db, index, "garden mower", Some(&en), &["article"], &[])
            .await
            .is_empty()
    );
    assert_eq!(index::count(db).await.expect("count"), 3);
    let stored = index::documents(db, &[c, e]).await.expect("read");
    assert_eq!(stored.len(), 2);
    assert!(
        stored
            .iter()
            .any(|s| s.title == "Secret garden" && s.title_terms == "secret garden")
    );
    // What a rebuild did not write is found by its time.
    let later = Timestamp::now();
    index
        .store(
            db,
            &document(c, "page", "en", "Secret garden", "Rewritten."),
        )
        .await
        .expect("rewritten");
    let old = index::written_before(db, later, 10).await.expect("old");
    assert_eq!(old.iter().copied().collect::<BTreeSet<_>>(), set(&[d, e]));
}

async fn migrated(db: Db) -> Db {
    db.migrate(SCHEMA).await.expect("search schema");
    db
}

#[corlith_db::test]
async fn the_databases_own_index_proposes_every_matching_row(db: Db) {
    let db = migrated(db).await;
    let index = NativeIndex {
        backend: db.backend(),
    };
    semantics(&db, &index).await;
}

#[corlith_db::test]
async fn the_term_table_proposes_the_same_rows(db: Db) {
    let db = migrated(db).await;
    semantics(&db, &TermIndex).await;
}

#[corlith_db::test]
async fn the_test_databases_get_their_own_facility(db: Db) {
    let db = migrated(db).await;
    let chosen = index::choose(&db).await.expect("chosen");
    let expected = match db.backend() {
        Backend::Postgres => "postgres-tsvector",
        Backend::MySql | Backend::MariaDb => "mysql-fulltext",
        Backend::Sqlite => "sqlite-fts5",
    };
    assert_eq!(chosen.name(), expected);
}

#[corlith_db::test]
async fn many_documents_and_a_large_one_stay_searchable(db: Db) {
    let db = migrated(db).await;
    for index in [
        Box::new(NativeIndex {
            backend: db.backend(),
        }) as Box<dyn SearchIndex>,
        Box::new(TermIndex),
    ] {
        let big = Uuid::now_v7();
        let body: String = (0..6000).map(|i| format!("word{i} ")).collect();
        index
            .store(
                &db,
                &document(big, "article", "en", "Big", &format!("{body} needle")),
            )
            .await
            .expect("stored");
        // The body is bounded: words past the bound are not indexed anywhere.
        let found = proposed(&db, index.as_ref(), "word00010", None, &["article"], &[]).await;
        assert!(found.is_empty(), "{}: no such word", index.name());
        let found = proposed(&db, index.as_ref(), "word10", None, &["article"], &[]).await;
        assert!(found.contains(&big), "{}", index.name());
        let found = proposed(&db, index.as_ref(), "needle", None, &["article"], &[]).await;
        assert!(found.is_empty(), "{}: past the bound", index.name());
        index.remove(&db, &[big]).await.expect("removed");
    }
}
