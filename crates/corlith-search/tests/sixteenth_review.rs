//! Exploit tests for the sixteenth security review, search crate, on every backend.

use corlith_core::MachineName;
use corlith_db::Db;
use corlith_search::document::Source;
use corlith_search::index::{Candidates, NativeIndex, Scope, SearchIndex, TermIndex};
use corlith_search::{Document, SCHEMA, Terms};
use uuid::Uuid;

async fn migrated(db: Db) -> Db {
    db.migrate(SCHEMA).await.expect("search schema");
    db
}

/// G17: "letters" that are symbols (U+1F150 and its neighbours, enclosed alphanumerics) passed
/// the word check, but the databases' full-text parsers read them as separators; the query they
/// built could be refused, a 500 for any visitor. Every query answers (maybe nothing).
#[corlith_db::test]
async fn g17_symbol_letters_never_fail_a_query(db: Db) {
    let db = migrated(db).await;
    let id = Uuid::now_v7();
    let name = |value: &str| MachineName::new(value).expect("name");
    let document = Document::new(
        Source {
            entity_id: id,
            item_id: id,
            entity_type: name("content"),
            subtype: name("article"),
            langcode: "en".to_owned(),
            revision_id: id,
            source_revision: None,
            fields: vec![name("body")],
        },
        "Garden tools",
        "Spades and rakes.",
    );
    let open = vec!["article".to_owned()];
    let scope = Scope {
        entity_type: "content",
        langcodes: None,
        open: &open,
        title_only: &[],
    };
    for index in [
        Box::new(NativeIndex {
            backend: db.backend(),
        }) as Box<dyn SearchIndex>,
        Box::new(TermIndex),
    ] {
        index.store(&db, &document).await.expect("stored");
        for query in [
            "\u{1F150}\u{1F151}\u{1F152}",
            "\u{1F130}\u{1F131}\u{1F132} garden",
            "\u{24B6}\u{24B7}\u{24B8}",
            "gar\u{1F170}\u{1F171}\u{1F172}den",
            "\u{2160}\u{2161}\u{2162}",
            "\u{00B2}\u{00B3}\u{00B9}",
            "\u{3007}\u{3007}\u{3007}",
        ] {
            let terms = Terms::parse(query);
            // A query with no words is answered "nothing" before any index is asked.
            if terms.is_empty() {
                continue;
            }
            let candidates = index
                .candidates(&db, &terms, &scope)
                .await
                .unwrap_or_else(|error| panic!("{query:?}: {error}"));
            if let Candidates::Rows(statement) = candidates {
                let rows: Result<Vec<(Uuid, Uuid)>, _> = db.fetch_all(statement.as_ref()).await;
                assert!(rows.is_ok(), "{query:?}: {rows:?}");
            }
        }
    }
}
