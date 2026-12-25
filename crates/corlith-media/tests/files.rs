//! File and image fields on real entities: validation, usage tracking through the entity
//! hooks, and garbage collection.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use corlith_core::{Error, HookBus, Identifier};
use corlith_db::Db;
use corlith_db::sea_query::Query;
use corlith_entity::{
    Cardinality, ConfigStore, EntityData, EntityService, EntityTypeRegistry, FieldDefinition,
    FieldTypeRegistry, NewEntity, RevisionMeta, Subtype, SubtypeStore,
};
use corlith_media::{FileField, FileStatus, Storage, UploadPolicy, Visibility};
use serde_json::{Map, Value, json};
use uuid::Uuid;

fn name(value: &str) -> Identifier {
    Identifier::new(value).expect("valid")
}

struct Site {
    env: Env,
    entities: EntityService,
}

async fn site(db: Db) -> Site {
    db.migrate(corlith_entity::SCHEMA)
        .await
        .expect("entity schema");
    let env = env(db.clone()).await;
    let field_types = FieldTypeRegistry::new();
    for field_type in FileField::all() {
        field_types
            .register("media", field_type)
            .expect("registered");
    }
    let hooks = Arc::new(HookBus::new());
    let subtypes = SubtypeStore::new(
        ConfigStore::new(db.clone()),
        Arc::new(EntityTypeRegistry::new()),
        Arc::new(field_types),
    );
    let recorder = corlith_media::hooks::register(&hooks, &env.files, &subtypes);
    // What each write names is recorded in its own transaction.
    let entities = EntityService::with_storage(
        Arc::new(corlith_entity::DbEntityStorage::recorded(db, recorder)),
        Arc::clone(&hooks),
        subtypes.clone(),
    );
    let gallery = Subtype::new(name("media"), name("gallery"), "Gallery")
        .with_field(
            FieldDefinition::new(name("cover"), "Cover", name("image")).settings(
                json!({"allowed_types": ["image/png"], "max_width": 50, "max_size": 100_000}),
            ),
        )
        .with_field(
            FieldDefinition::new(name("photos"), "Photos", name("image"))
                .cardinality(Cardinality::Unlimited)
                .settings(json!({"alt_required": false})),
        )
        .with_field(
            FieldDefinition::new(name("attachment"), "Attachment", name("file"))
                .settings(json!({"allowed_types": ["application/pdf"]})),
        )
        .with_field(FieldDefinition::new(
            name("caption"),
            "Caption",
            name("text"),
        ));
    subtypes.create(gallery).await.expect("subtype");
    Site { env, entities }
}

fn data(owner: Option<Uuid>, fields: Value) -> EntityData {
    let fields: Map<String, Value> = fields.as_object().cloned().unwrap_or_default();
    EntityData {
        title: "Gallery".to_owned(),
        status: true,
        owner_id: owner,
        language: "en".to_owned(),
        fields,
    }
}

fn field_errors(error: &Error, field: &str) -> Vec<String> {
    match error {
        Error::Validation(errors) => errors
            .get(&format!("fields.{field}"))
            .iter()
            .map(ToString::to_string)
            .collect(),
        other => panic!("expected validation errors, got {other}"),
    }
}

#[corlith_db::test]
async fn references_make_files_permanent_and_garbage_is_collected(db: Db) {
    let site = site(db).await;
    let env = &site.env;
    let owner = Some(Uuid::now_v7());
    let upload = |name: &'static str, bytes: Vec<u8>| {
        let media = env.media.clone();
        async move {
            media
                .upload(
                    &request(name, None, owner),
                    &bytes[..],
                    &UploadPolicy {
                        duplicates: corlith_media::DuplicatePolicy::Allow,
                        ..UploadPolicy::default()
                    },
                )
                .await
                .expect("stored")
                .file
        }
    };
    let cover = upload("cover.png", png(40, 20)).await;
    let photo_a = upload("a.jpg", jpeg(10, 10)).await;
    let photo_b = upload("b.webp", webp(10, 10)).await;
    let orphan = upload("orphan.png", png(5, 5)).await;

    let entity = site
        .entities
        .create(
            NewEntity::new(
                name("media"),
                name("gallery"),
                data(
                    owner,
                    json!({
                        "cover": {"file_id": cover.id, "alt": "  Cover  "},
                        "photos": [{"file_id": photo_a.id}, {"file_id": photo_b.id, "alt": "B"}],
                    }),
                ),
            ),
            RevisionMeta::new(owner, "create"),
        )
        .await
        .expect("saved");
    assert_eq!(entity.fields["cover"]["alt"], "Cover", "alt text trimmed");
    for id in [cover.id, photo_a.id, photo_b.id] {
        assert_eq!(
            env.files.get(id).await.expect("exists").status,
            FileStatus::Permanent
        );
    }
    let refs = env.files.references(photo_b.id).await.expect("references");
    let shown: Vec<_> = refs.iter().filter(|r| r.shows()).collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].entity_id, entity.id);
    assert_eq!(shown[0].field_name, "photos");
    assert_eq!(shown[0].entity_type, "media");
    // The revision the save wrote holds what it names (thirty-second review Y1).
    assert_eq!(
        refs.iter()
            .filter(|r| !r.shows())
            .map(|r| (r.entity_type.as_str(), r.entity_id, r.field_name.as_str()))
            .collect::<Vec<_>>(),
        [(
            corlith_media::REVISION_HOLDER,
            entity.revision_id,
            corlith_media::REVISION
        )]
    );

    // Dropping a photo: no field shows it any more, and it is kept for the revision that still
    // names it (it can be restored: thirty-first review X3); the others stay as they were.
    let updated = site
        .entities
        .update(
            entity.id,
            entity.revision_id,
            data(
                owner,
                json!({
                    "cover": {"file_id": cover.id, "alt": "Cover"},
                    "photos": [{"file_id": photo_a.id}],
                }),
            ),
            RevisionMeta::new(owner, "drop b"),
        )
        .await
        .expect("saved");
    assert_eq!(
        env.files.get(photo_b.id).await.expect("exists").status,
        FileStatus::Permanent
    );
    let kept = env.files.references(photo_b.id).await.expect("references");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].field_name, corlith_media::REVISION);
    assert_eq!(
        kept[0].entity_id, entity.revision_id,
        "the earlier revision holds it"
    );
    assert!(!kept[0].shows());
    assert_eq!(
        env.files.get(photo_a.id).await.expect("exists").status,
        FileStatus::Permanent
    );

    // Garbage collection waits for the grace period, then removes unreferenced
    // temporary files with their bytes; referenced files are never touched.
    let grace = Duration::from_secs(3600);
    let report = env
        .files
        .collect_garbage(&env.storages, grace, 100)
        .await
        .expect("collected");
    assert_eq!(report.files, 0);
    env.clock.advance(grace + Duration::from_secs(1));
    let report = env
        .files
        .collect_garbage(&env.storages, grace, 100)
        .await
        .expect("collected");
    assert_eq!(
        report.files, 1,
        "the orphan; photo b is kept for its revision"
    );
    assert_eq!(report.pending_objects, 0);
    assert_eq!(report.bytes, orphan.size);
    assert!(env.files.get(photo_b.id).await.is_ok());
    for gone in [&orphan] {
        assert!(matches!(
            env.files.get(gone.id).await,
            Err(Error::NotFound(_))
        ));
        assert!(!env.local.exists(&gone.storage_key).await.expect("checked"));
    }
    assert!(env.files.get(cover.id).await.is_ok());

    // Deleting the entity releases everything it referenced.
    site.entities.delete(updated.id).await.expect("deleted");
    assert_eq!(
        env.files.get(cover.id).await.expect("exists").status,
        FileStatus::Temporary
    );
    assert!(
        env.files
            .references(cover.id)
            .await
            .expect("references")
            .is_empty()
    );
    env.clock.advance(grace + Duration::from_secs(1));
    let report = env
        .files
        .collect_garbage(&env.storages, grace, 1)
        .await
        .expect("collected");
    assert_eq!(report.files, 1, "batches are bounded");
    let report = env
        .files
        .collect_garbage(&env.storages, grace, 100)
        .await
        .expect("collected");
    assert_eq!(report.files, 2, "the cover, photo a and photo b in all");
    assert_eq!(env.files.usage(owner).await.expect("usage").files, 0);
}

#[corlith_db::test]
async fn file_fields_validate_against_the_stored_files(db: Db) {
    let site = site(db).await;
    let env = &site.env;
    let alice = Some(Uuid::now_v7());
    let mallory = Some(Uuid::now_v7());
    let policy = UploadPolicy::default();
    let small_png = env
        .media
        .upload(&request("s.png", None, alice), &png(20, 20)[..], &policy)
        .await
        .expect("stored")
        .file;
    let wide_png = env
        .media
        .upload(&request("w.png", None, alice), &png(60, 10)[..], &policy)
        .await
        .expect("stored")
        .file;
    let a_jpeg = env
        .media
        .upload(&request("j.jpg", None, alice), &jpeg(10, 10)[..], &policy)
        .await
        .expect("stored")
        .file;
    let a_pdf = env
        .media
        .upload(&request("d.pdf", None, alice), &b"%PDF-1.7\n"[..], &policy)
        .await
        .expect("stored")
        .file;
    let alices_secret = env
        .media
        .upload(&request("x.png", None, alice), &png(21, 21)[..], &policy)
        .await
        .expect("stored")
        .file;

    let create = |owner: Option<Uuid>, fields: Value| {
        site.entities.create(
            NewEntity::new(name("media"), name("gallery"), data(owner, fields)),
            RevisionMeta::new(owner, "create"),
        )
    };
    // Missing files, wrong types, sizes and dimensions.
    let error = create(
        alice,
        json!({"cover": {"file_id": Uuid::now_v7(), "alt": "x"}}),
    )
    .await
    .expect_err("missing");
    assert!(field_errors(&error, "cover")[0].contains("does not exist"));
    let error = create(alice, json!({"cover": {"file_id": a_jpeg.id, "alt": "x"}}))
        .await
        .expect_err("type");
    assert!(field_errors(&error, "cover")[0].contains("image/jpeg"));
    let error = create(
        alice,
        json!({"cover": {"file_id": wide_png.id, "alt": "x"}}),
    )
    .await
    .expect_err("width");
    assert!(field_errors(&error, "cover")[0].contains("larger"));
    let error = create(alice, json!({"attachment": {"file_id": small_png.id}}))
        .await
        .expect_err("type");
    assert!(field_errors(&error, "attachment")[0].contains("image/png"));
    let error = create(alice, json!({"photos": [{"file_id": a_pdf.id}]}))
        .await
        .expect_err("not an image");
    assert!(field_errors(&error, "photos")[0].contains("application/pdf"));
    // The field type's own checks still apply (alt text).
    let error = create(alice, json!({"cover": {"file_id": small_png.id}}))
        .await
        .expect_err("alt");
    assert!(!field_errors(&error, "cover").is_empty());

    // Someone else's upload cannot be attached.
    let error = create(
        mallory,
        json!({"cover": {"file_id": alices_secret.id, "alt": "mine now"}}),
    )
    .await
    .expect_err("foreign file");
    assert!(field_errors(&error, "cover")[0].contains("someone else"));
    let error = create(
        None,
        json!({"cover": {"file_id": alices_secret.id, "alt": "x"}}),
    )
    .await
    .expect_err("foreign file");
    assert!(field_errors(&error, "cover")[0].contains("someone else"));

    // Alice can, and an entity keeps a permanent file it already used even when edited
    // by its new owner.
    let entity = create(alice, json!({"cover": {"file_id": small_png.id, "alt": "ok"}, "attachment": {"file_id": a_pdf.id}}))
        .await
        .expect("saved");
    let moved = site
        .entities
        .update(
            entity.id,
            entity.revision_id,
            data(
                mallory,
                json!({"cover": {"file_id": small_png.id, "alt": "still ok"}}),
            ),
            RevisionMeta::new(mallory, "reassign"),
        )
        .await
        .expect("kept its own file");
    // But mallory cannot add another of alice's files to it.
    let error = site
        .entities
        .update(
            moved.id,
            moved.revision_id,
            data(mallory, json!({"cover": {"file_id": small_png.id, "alt": "x"}, "photos": [{"file_id": alices_secret.id}]})),
            RevisionMeta::new(mallory, "steal"),
        )
        .await
        .expect_err("foreign file");
    assert!(field_errors(&error, "photos")[0].contains("someone else"));
    // A subtype without file fields is not affected.
    let _ = create(alice, json!({"caption": "no files"}))
        .await
        .expect("saved");
}

#[corlith_db::test]
async fn reference_sync_ignores_unknown_files_and_is_idempotent(db: Db) {
    let site = site(db).await;
    let env = &site.env;
    let file = env
        .media
        .upload(
            &request("a.txt", None, None),
            &b"a"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored")
        .file;
    let entity = Uuid::now_v7();
    let refs = [
        (name("attachment"), file.id),
        (name("attachment"), file.id),
        (name("other"), Uuid::now_v7()),
    ];
    for _ in 0..2 {
        env.files
            .sync_references(&name("content"), entity, &refs)
            .await
            .expect("synced");
    }
    assert_eq!(env.files.references(file.id).await.expect("refs").len(), 1);
    assert_eq!(
        env.files.get(file.id).await.expect("exists").status,
        FileStatus::Permanent
    );
    env.files
        .sync_references(&name("content"), entity, &[])
        .await
        .expect("synced");
    assert_eq!(
        env.files.get(file.id).await.expect("exists").status,
        FileStatus::Temporary
    );
    // Deleting a file that does not exist reports it.
    assert!(
        env.files
            .delete(Uuid::now_v7(), &env.storages)
            .await
            .expect("ran")
            .is_none()
    );
    assert!(env.files.find(&[]).await.expect("empty").is_empty());
    // A file referenced elsewhere is not garbage even when temporary and old.
    let other = Uuid::now_v7();
    env.files
        .sync_references(&name("content"), other, &[(name("attachment"), file.id)])
        .await
        .expect("synced");
    env.clock.advance(Duration::from_secs(10));
    let report = env
        .files
        .collect_garbage(&env.storages, Duration::from_secs(1), 10)
        .await
        .expect("ran");
    assert_eq!(report.files, 0);
    assert!(serde_json::to_value(env.files.get(file.id).await.expect("exists")).expect("serializes")["storage_key"].is_string());
}

#[corlith_db::test]
async fn settings_build_the_services(db: Db) {
    db.migrate(corlith_media::SCHEMA).await.expect("schema");
    let dir = tempfile::tempdir().expect("temp dir");
    let clock: Arc<dyn corlith_cache::Clock> = corlith_cache::ManualClock::fixed();
    let settings: corlith_media::MediaSettings = serde_json::from_value(json!({
        "local_root": dir.path().join("files"),
        "temp_dir": dir.path(),
        "s3": {
            "endpoint": "https://s3.example.com", "region": "eu", "bucket": "b",
            "access_key_id": "a", "secret_access_key": "s"
        },
        "private_backend": "s3",
        "renditions": [{"name": "thumb", "operations": [{"op": "scale", "width": 10}]}],
        "quotas": {"user_bytes": 1000},
    }))
    .expect("parses");
    assert_eq!(settings.gc_grace(), Duration::from_secs(6 * 3600));
    let media = settings
        .build(db.clone(), Arc::clone(&clock), &KEY)
        .expect("built");
    assert!(media.derivatives.rendition("thumb").is_some());
    let file = media
        .service
        .upload(
            &request("a.txt", None, None),
            &b"hello"[..],
            &UploadPolicy::default(),
        )
        .await
        .expect("stored");
    assert_eq!(file.file.backend, "local");
    let response = media
        .server
        .serve(
            file.file.id,
            &axum::http::Method::GET,
            &axum::http::HeaderMap::new(),
            None,
        )
        .await
        .expect("served");
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    // Refused configurations.
    assert!(
        settings
            .build(db.clone(), Arc::clone(&clock), &[1; 8])
            .is_err(),
        "short key"
    );
    let none = corlith_media::MediaSettings {
        image_work: corlith_media::ImageWorkLimits {
            running: 0,
            ..corlith_media::ImageWorkLimits::default()
        },
        ..settings.clone()
    };
    assert!(none.build(db.clone(), Arc::clone(&clock), &KEY).is_err());
    let forever = corlith_media::MediaSettings {
        signed_url_max_secs: 0,
        ..settings.clone()
    };
    assert!(forever.build(db.clone(), Arc::clone(&clock), &KEY).is_err());
    let unknown = corlith_media::MediaSettings {
        public_backend: "ftp".into(),
        ..settings.clone()
    };
    assert!(unknown.build(db.clone(), Arc::clone(&clock), &KEY).is_err());
    let bad_policy = corlith_media::MediaSettings {
        upload: UploadPolicy {
            allowed_types: vec!["text/html".into()],
            ..UploadPolicy::default()
        },
        ..settings.clone()
    };
    assert!(
        bad_policy
            .build(db.clone(), Arc::clone(&clock), &KEY)
            .is_err()
    );
    assert!(corlith_media::MediaSettings::default().local_root.is_some());
    assert!(
        serde_json::from_value::<corlith_media::MediaSettings>(json!({"surprise": 1})).is_err()
    );
}

#[corlith_db::test]
async fn library_listing_usage_and_deletion_only_when_unreferenced(db: Db) {
    let site = site(db).await;
    let env = &site.env;
    let id = Uuid::now_v7();
    let owner = Some(id);
    let other = Some(Uuid::now_v7());
    let policy = UploadPolicy {
        duplicates: corlith_media::DuplicatePolicy::Allow,
        ..UploadPolicy::default()
    };
    let mut uploaded = Vec::new();
    for (index, who) in [owner, owner, other].into_iter().enumerate() {
        env.clock.advance(Duration::from_secs(1));
        let file = env
            .media
            .upload(
                &request(&format!("p{index}.png"), None, who),
                &png(4, 4)[..],
                &policy,
            )
            .await
            .expect("stored")
            .file;
        uploaded.push(file);
    }
    // Newest first, paged, filtered by owner.
    let all = env.files.list(None, 0, 2).await.expect("listed");
    assert_eq!(all.total, 3);
    assert_eq!(
        all.files.iter().map(|f| f.id).collect::<Vec<_>>(),
        [uploaded[2].id, uploaded[1].id]
    );
    let rest = env.files.list(None, 2, 2).await.expect("listed");
    assert_eq!(
        rest.files.iter().map(|f| f.id).collect::<Vec<_>>(),
        [uploaded[0].id]
    );
    let mine = env.files.list(owner, 0, 10).await.expect("listed");
    assert_eq!(mine.total, 2);
    // And by whom they are shown to, counted and paged alike.
    let (shown, hidden) = match uploaded[0].visibility {
        Visibility::Public => (Visibility::Public, Visibility::Private),
        Visibility::Private => (Visibility::Private, Visibility::Public),
    };
    for (visibility, total) in [(None, 2), (Some(shown), 2), (Some(hidden), 0)] {
        let found = env
            .files
            .owned(id, visibility, 0, 10)
            .await
            .expect("listed");
        assert_eq!(found.total, total, "{visibility:?}");
        assert_eq!(found.files.len() as u64, total, "{visibility:?}");
    }

    // A referenced file is not deleted; its usage is counted.
    let entity = site
        .entities
        .create(
            NewEntity::new(
                name("media"),
                name("gallery"),
                data(owner, json!({"photos": [{"file_id": uploaded[0].id}]})),
            ),
            RevisionMeta::new(owner, "create"),
        )
        .await
        .expect("saved");
    let counts = env
        .files
        .reference_counts(&[uploaded[0].id, uploaded[1].id])
        .await
        .expect("counted");
    assert_eq!(counts.get(&uploaded[0].id), Some(&1));
    assert_eq!(counts.get(&uploaded[1].id), None);
    // Which of them a field of such an item shows: not what a value only names.
    env.files
        .db()
        .execute(
            &Query::insert()
                .into_table("file_references")
                .columns(["file_id", "entity_id", "entity_type", "field_name"])
                .values_panic([
                    uploaded[1].id.into(),
                    entity.id.into(),
                    "media".into(),
                    corlith_media::NAMED.into(),
                ])
                .to_owned(),
        )
        .await
        .expect("named");
    let ids = [uploaded[0].id, uploaded[1].id];
    let shown = |entity_type: &'static str| env.files.shown_by(&ids, entity_type);
    assert_eq!(
        shown("media").await.expect("read"),
        [uploaded[0].id].into_iter().collect()
    );
    assert!(shown("content").await.expect("read").is_empty());
    let refused = env
        .files
        .delete_unreferenced(uploaded[0].id, &env.storages)
        .await
        .expect_err("in use");
    assert!(matches!(refused, Error::Conflict(_)), "{refused:?}");
    assert!(env.files.get(uploaded[0].id).await.is_ok());

    // Released by a save just now: still refused for a short while (the save's reference
    // may be about to be recorded), then deleted with its bytes.
    site.entities.delete(entity.id).await.expect("deleted");
    assert!(matches!(
        env.files
            .delete_unreferenced(uploaded[0].id, &env.storages)
            .await,
        Err(Error::Conflict(_))
    ));
    env.clock
        .advance(corlith_media::files::RECENT_CLAIM + Duration::from_secs(1));
    assert!(
        env.files
            .delete_unreferenced(uploaded[0].id, &env.storages)
            .await
            .expect("deleted")
    );
    assert!(
        !env.local
            .exists(&uploaded[0].storage_key)
            .await
            .expect("checked")
    );

    // A file nothing ever claimed is deleted at once; a missing one is `false`.
    assert!(
        env.files
            .delete_unreferenced(uploaded[1].id, &env.storages)
            .await
            .expect("deleted")
    );
    assert!(
        !env.files
            .delete_unreferenced(uploaded[1].id, &env.storages)
            .await
            .expect("gone")
    );
    assert_eq!(env.files.usage(owner).await.expect("usage").files, 0);
}
