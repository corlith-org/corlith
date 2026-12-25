//! The media library as plugins reach it (`media:read`, `media:public`,
//! `media:write`, interface 0.3).
//!
//! * **What a plugin sees**: the library's public files, and the private ones it saved itself.
//!   Another private file does not exist for it. With `media:public` alone no private file does,
//!   and no public one that belongs to what a visitor who is not signed in may not see
//!   ([`crate::media::MediaService::is_closed_to`]): a picture of a draft says what is coming. That
//!   there is one is not told either, in no cursor and by no page that is empty for it.
//! * **What it saves** goes through the library's own upload — the type decided from the bytes,
//!   the site's limits, scanners and stripping of metadata — owned by no account, counted against
//!   the plugin's share (`plugins.quotas.max_media_bytes`) and audited as the plugin's.
//!   `plugin_media` remembers it, and holds it against the collection of unused files.
//! * **What it changes** is only its own: the name of a file it saved, and its own description of
//!   any file it sees (the library itself has none).

use std::time::Duration;

use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result};
use corlith_db::schema::{Column, Index, Migration, Step, Table, Type};
use corlith_db::sea_query::{Cond, Expr, ExprTrait, Func, LikeExpr, Order, Query};
use corlith_db::{Db, Tx, upsert};
use corlith_media::{ClientKey, FileRecord, UploadRequest, Visibility};
use corlith_plugin::services::{
    MediaItem, MediaKind, MediaPage, MediaPatch, MediaQuery, NewMedia, ServiceError,
};
use corlith_plugin::{MediaReach, ServiceResult};
use serde_json::json;
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, actions, record_media_phase};
use crate::plugin_services::{PLUGIN_SERVICES_MODULE, transact};

const LOCK_WAIT: Duration = Duration::from_secs(10);
const DEFAULT_LIMIT: u32 = 50;
const FILES: &str = "files";
pub(crate) const PLUGIN_MEDIA: &str = "plugin_media";

/// What each plugin says of files, and which it saved.
const TABLE: Table = Table::new(PLUGIN_MEDIA)
    .columns(&[
        Column::new("plugin", Type::Text { max: Some(64) }),
        Column::new("file_id", Type::Uuid),
        Column::new("saved", Type::Bool),
        Column::new("alt", Type::Text { max: None }),
        // Of a file it saved, else 0.
        Column::new("bytes", Type::BigInt),
    ])
    .primary_key(&["plugin", "file_id"]);

pub(crate) const MIGRATION: Migration = Migration::new(
    PLUGIN_SERVICES_MODULE,
    "0003_media",
    &[
        Step::CreateTable(TABLE),
        Step::CreateIndex(Index::new(
            "plugin_media_file_idx",
            PLUGIN_MEDIA,
            &["file_id"],
        )),
    ],
);

/// What `file_references` calls a file `plugin` saved.
pub(crate) fn holder(plugin: &Identifier, file: Uuid) -> String {
    format!("plugin_media:{plugin}:{file}")
}

fn kind_of(mime: &str) -> MediaKind {
    match mime.split('/').next() {
        Some("image") => MediaKind::Image,
        Some("video") => MediaKind::Video,
        Some("audio") => MediaKind::Audio,
        _ => MediaKind::Document,
    }
}

/// What `plugin` keeps of a file.
#[derive(Default)]
struct Note {
    saved: bool,
    alt: String,
}

async fn note(db: &Db, plugin: &Identifier, file: Uuid) -> Result<Note> {
    let row: Option<(bool, String)> = db
        .fetch_optional(
            &Query::select()
                .columns(["saved", "alt"])
                .from(PLUGIN_MEDIA)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("file_id").eq(file))
                .to_owned(),
        )
        .await?;
    Ok(row.map_or_else(Note::default, |(saved, alt)| Note { saved, alt }))
}

fn item(ctx: &AppContext, file: &FileRecord, note: Note) -> MediaItem {
    let private = file.visibility == Visibility::Private;
    MediaItem {
        id: file.id.to_string(),
        name: file.filename.clone(),
        kind: kind_of(&file.mime),
        mime: file.mime.clone(),
        bytes: file.size,
        alt: note.alt,
        width: file.width,
        height: file.height,
        url: (!private).then(|| ctx.media.view(file).url),
        private,
    }
}

/// The file `id` names, if `plugin` may see it.
async fn visible(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
) -> Result<Option<(FileRecord, Note)>> {
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(None);
    };
    let Some(file) = ctx.media.files().find(&[id]).await?.pop() else {
        return Ok(None);
    };
    let note = note(&ctx.db, plugin, id).await?;
    let seen = file.visibility == Visibility::Public || note.saved;
    Ok(seen.then_some((file, note)))
}

/// What a call sees of the library.
struct Reader<'a> {
    ctx: &'a AppContext,
    /// Of `media:public`: whoever is not signed in, read once for the call.
    anybody: Option<Principal>,
}

impl<'a> Reader<'a> {
    async fn new(ctx: &'a AppContext, reach: MediaReach) -> Result<Self> {
        let anybody = match reach {
            MediaReach::Seen => None,
            MediaReach::Public => Some(ctx.access.principal_for_session(None, 0).await?),
        };
        Ok(Self { ctx, anybody })
    }

    /// Whether `file`, which the plugin may see by `media:read`, is within its reach.
    async fn sees(&self, file: &FileRecord) -> Result<bool> {
        let Some(anybody) = &self.anybody else {
            return Ok(true);
        };
        if file.visibility != Visibility::Public {
            return Ok(false);
        }
        // Nor what a plugin closed and the visitor of this request has a pass for.
        let closed = self.ctx.media.is_closed_to(self.ctx, anybody, file.id);
        Ok(!crate::plugin_visitors::as_stranger(closed).await?)
    }
}

pub(crate) async fn get(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    reach: MediaReach,
) -> ServiceResult<Option<MediaItem>> {
    let Some((file, note)) = visible(ctx, plugin, id).await? else {
        return Ok(None);
    };
    let sees = Reader::new(ctx, reach).await?.sees(&file).await?;
    Ok(sees.then(|| item(ctx, &file, note)))
}

/// How many files one query looks at for those within reach, more than a page can hold.
const MOST_LOOKED_AT: usize = 300;
/// What part of the time a call may take one query looks for them, as a divisor.
const PART_OF_A_CALL: u64 = 4;
/// Every cursor of `media:public` starts so.
const SEALED: &str = "on.";
const CURSOR_LABEL: &[u8] = b"corlith plugin media cursor";

/// What a sealed cursor is bound to: it goes on with the query it came from, and says nothing.
fn cursor_scope(plugin: &Identifier, query: &MediaQuery) -> Result<Vec<u8>> {
    serde_json::to_vec(&(plugin, &query.search, &query.kind)).map_err(Error::internal)
}

async fn seal_cursor(
    ctx: &AppContext,
    plugin: &Identifier,
    query: &MediaQuery,
    after: Uuid,
) -> Result<String> {
    let key = crate::plugin_secrets::key(ctx).await?;
    let scope = cursor_scope(plugin, query)?;
    let sealed = key.seal(CURSOR_LABEL, &scope, after.as_bytes())?;
    Ok(format!("{SEALED}{}", hex::encode(sealed)))
}

/// The id a query goes on after. With `media:public` only a sealed one: whoever could name a place
/// to go on from would find the id of a closed file by trying, as what lies below it can show.
async fn read_cursor(
    ctx: &AppContext,
    plugin: &Identifier,
    query: &MediaQuery,
    cursor: &str,
    reach: MediaReach,
) -> ServiceResult<Uuid> {
    let known = match cursor.strip_prefix(SEALED).map(hex::decode) {
        None if reach == MediaReach::Public => None,
        None => Uuid::parse_str(cursor).ok(),
        Some(Err(_)) => None,
        Some(Ok(sealed)) => {
            let key = crate::plugin_secrets::key(ctx).await?;
            key.open(CURSOR_LABEL, &cursor_scope(plugin, query)?, &sealed)
                .and_then(|id| Uuid::from_slice(&id).ok())
        }
    };
    known.ok_or_else(|| ServiceError::invalid("the cursor is not one this host made"))
}

/// Newest first. The cursor is the id of the last file given (ids ascend with time), and only there
/// when another follows. With `media:public` it is sealed, and closed files are passed over; after
/// [`MOST_LOOKED_AT`] or a [`PART_OF_A_CALL`] the page ends with what it has, and a cursor that says
/// no more than that it goes on.
pub(crate) async fn query(
    ctx: &AppContext,
    plugin: &Identifier,
    query: &MediaQuery,
    reach: MediaReach,
) -> ServiceResult<MediaPage> {
    let mut seen = Cond::any().add(Expr::col("visibility").eq(Visibility::Public.as_str()));
    if reach == MediaReach::Seen {
        seen = seen.add(
            Expr::col("id").in_subquery(
                Query::select()
                    .column("file_id")
                    .from(PLUGIN_MEDIA)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .and_where(Expr::col("saved").eq(true))
                    .to_owned(),
            ),
        );
    }
    let mut select = Query::select();
    select
        .column("id")
        .from(FILES)
        .and_where(Expr::col("storing_since").is_null())
        .cond_where(seen);
    if let Some(search) = query.search.as_deref().filter(|search| !search.is_empty()) {
        let escaped: String = search
            .to_lowercase()
            .chars()
            .flat_map(|c| {
                matches!(c, '%' | '_' | '!')
                    .then_some('!')
                    .into_iter()
                    .chain([c])
            })
            .collect();
        select.and_where(
            Expr::expr(Func::lower(Expr::col("filename")))
                .like(LikeExpr::new(format!("%{escaped}%")).escape('!')),
        );
    }
    let mime = |prefix: &str| Expr::col("mime").like(format!("{prefix}/%"));
    match query.kind {
        Some(MediaKind::Image) => {
            select.and_where(mime("image"));
        }
        Some(MediaKind::Video) => {
            select.and_where(mime("video"));
        }
        Some(MediaKind::Audio) => {
            select.and_where(mime("audio"));
        }
        Some(MediaKind::Document) => {
            for prefix in ["image", "video", "audio"] {
                select.and_where(mime(prefix).not());
            }
        }
        None => {}
    }
    let limit = usize::try_from(query.limit.unwrap_or(DEFAULT_LIMIT)).unwrap_or(usize::MAX);
    let mut after = match &query.cursor {
        Some(cursor) => Some(read_cursor(ctx, plugin, query, cursor, reach).await?),
        None => None,
    };
    let reader = Reader::new(ctx, reach).await?;
    let started = ctx.clock.monotonic();
    let most_time = Duration::from_millis(ctx.settings.plugins.call_timeout_ms / PART_OF_A_CALL);
    let mut looked_at = 0;
    let mut found: Vec<FileRecord> = Vec::new();
    'looking: loop {
        // One more than fits says whether there is another page.
        let portion = limit
            .saturating_add(1)
            .min(MOST_LOOKED_AT.saturating_sub(looked_at));
        if portion == 0 {
            break;
        }
        let mut next = select.clone();
        if let Some(after) = after {
            next.and_where(Expr::col("id").lt(after));
        }
        next.order_by("id", Order::Desc)
            .limit(u64::try_from(portion).unwrap_or(u64::MAX));
        let ids: Vec<(Uuid,)> = ctx.db.fetch_all(&next).await?;
        let ids: Vec<Uuid> = ids.into_iter().map(|(id,)| id).collect();
        let ended = ids.len() < portion;
        looked_at += ids.len();
        let mut files = ctx.media.files().find(&ids).await?;
        files.sort_by_key(|file| std::cmp::Reverse(file.id));
        for file in files {
            let id = file.id;
            if reader.sees(&file).await? {
                found.push(file);
            }
            if found.len() > limit {
                break 'looking;
            }
            after = Some(id);
            // One at least is looked at, so whoever goes on gets on. Also after the last one there
            // is: that nothing follows would tell of a closed file that does.
            let late = ctx.clock.monotonic().saturating_sub(started) >= most_time;
            if reach == MediaReach::Public && late {
                break 'looking;
            }
        }
        if ended {
            after = None;
            break;
        }
        // Also past what was deleted meanwhile.
        after = ids.last().copied().or(after);
    }
    let more = found.len() > limit;
    found.truncate(limit);
    let goes_on = if more {
        found.last().map(|last| last.id)
    } else {
        after
    };
    let next = match (goes_on, reach) {
        (Some(after), MediaReach::Public) => Some(seal_cursor(ctx, plugin, query, after).await?),
        (Some(after), MediaReach::Seen) => Some(after.to_string()),
        (None, _) => None,
    };
    let mut items = Vec::with_capacity(found.len());
    for file in found {
        let note = note(&ctx.db, plugin, file.id).await?;
        items.push(item(ctx, &file, note));
    }
    Ok(MediaPage { items, next })
}

/// The bytes of the files `plugin` saved that still exist.
async fn held(tx: &mut Tx, plugin: &Identifier) -> Result<u64> {
    let sizes: Vec<(i64,)> = tx
        .fetch_all(
            &Query::select()
                .column("bytes")
                .from(PLUGIN_MEDIA)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("saved").eq(true))
                .and_where(
                    Expr::col("file_id")
                        .in_subquery(Query::select().column("id").from(FILES).to_owned()),
                )
                .to_owned(),
        )
        .await?;
    Ok(sizes
        .into_iter()
        .map(|(bytes,)| u64::try_from(bytes).unwrap_or(0))
        .sum())
}

async fn write_note(
    tx: &mut Tx,
    plugin: &Identifier,
    file: Uuid,
    note: &Note,
    bytes: u64,
) -> Result<()> {
    tx.execute(
        &Query::insert()
            .into_table(PLUGIN_MEDIA)
            .columns(["plugin", "file_id", "saved", "alt", "bytes"])
            .values([
                plugin.as_str().into(),
                file.into(),
                note.saved.into(),
                note.alt.as_str().into(),
                i64::try_from(bytes).unwrap_or(i64::MAX).into(),
            ])
            .map_err(Error::internal)?
            .on_conflict(upsert(&["plugin", "file_id"], &["saved", "alt", "bytes"]))
            .to_owned(),
    )
    .await
    .map(drop)
}

/// `sender`: who sent it, of a file that was an upload ([`crate::plugin_visitors::uploads`]).
pub(crate) async fn save(
    ctx: &AppContext,
    plugin: &Identifier,
    new: NewMedia,
    bytes: Vec<u8>,
    sender: Option<&str>,
) -> ServiceResult<MediaItem> {
    let limit = ctx.settings.plugins.quotas.max_media_bytes;
    let full = || ServiceError::limit("the plugin's share of the media library is used up");
    // Before the work of storing it; decided below.
    let sent = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let mut tx = ctx.db.begin_write().await?;
    let before = held(&mut tx, plugin).await?;
    tx.commit().await?;
    if before.saturating_add(sent) > limit {
        return Err(full());
    }
    let request = UploadRequest {
        filename: new.name,
        declared_type: None,
        owner_id: None,
        client: ClientKey::Unknown,
        visibility: if new.private {
            Visibility::Private
        } else {
            Visibility::Public
        },
    };
    let service = &ctx.media.media().service;
    let stored = service
        .upload(&request, bytes.as_slice(), ctx.media.policy())
        .await?
        .file;
    let note = Note {
        saved: true,
        alt: new.alt,
    };
    // Until this commits the file is a temporary one nothing names, which is collected.
    transact(&ctx.db, || async {
        let mut tx = ctx.db.begin_locked_within(LOCK_WAIT).await?;
        crate::plugin_records::lock(&mut tx, plugin).await?;
        if held(&mut tx, plugin).await?.saturating_add(stored.size) > limit {
            return Err(full().into());
        }
        write_note(&mut tx, plugin, stored.id, &note, stored.size).await?;
        if let Some(sender) = sender {
            tx.execute(
                &Query::update()
                    .table(PLUGIN_MEDIA)
                    .value("holder", sender)
                    .and_where(Expr::col("plugin").eq(plugin.as_str()))
                    .and_where(Expr::col("file_id").eq(stored.id))
                    .to_owned(),
            )
            .await?;
        }
        ctx.media
            .files()
            .record_held_in(&mut tx, &holder(plugin, stored.id), &[stored.id])
            .await?;
        tx.commit().await?;
        Ok(())
    })
    .await?;
    record_media_phase(
        ctx,
        &Actor::plugin(plugin.clone()),
        actions::MEDIA_UPLOAD,
        &stored.id.to_string(),
        "completed",
        json!({ "mime": stored.mime, "size": stored.size, "sha256": stored.sha256 }),
    )
    .await?;
    // Ready before the first visitor asks for it.
    ctx.media.queue_renditions(ctx, &stored).await;
    Ok(item(ctx, &stored, note))
}

fn extension(name: &str) -> Option<String> {
    corlith_media::filename::extension(name)
}

pub(crate) async fn update(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    patch: MediaPatch,
    reach: MediaReach,
) -> ServiceResult<MediaItem> {
    let (mut file, mut note) = visible(ctx, plugin, id)
        .await?
        .ok_or_else(|| ServiceError::not_found("no such file"))?;
    // What it saved it knows; the answer says the name and address of any other.
    if !note.saved && !Reader::new(ctx, reach).await?.sees(&file).await? {
        return Err(ServiceError::not_found("no such file"));
    }
    let name = patch
        .name
        .map(|name| corlith_media::filename::sanitize(&name))
        .filter(|name| *name != file.filename);
    if let Some(name) = &name {
        if !note.saved {
            return Err(ServiceError::denied(
                "a plugin names only the files it saved",
            ));
        }
        // The type was decided from the bytes; the name keeps saying it.
        if extension(name) != extension(&file.filename) {
            return Err(ServiceError::invalid("the file keeps its extension"));
        }
    }
    if let Some(alt) = patch.alt {
        note.alt = alt;
    }
    let bytes = if note.saved { file.size } else { 0 };
    transact(&ctx.db, || async {
        let mut tx = ctx.db.begin_write().await?;
        write_note(&mut tx, plugin, file.id, &note, bytes).await?;
        if let Some(name) = &name {
            tx.execute(
                &Query::update()
                    .table(FILES)
                    .value("filename", name.as_str())
                    .and_where(Expr::col("id").eq(file.id))
                    .to_owned(),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    })
    .await?;
    if let Some(name) = name {
        file.filename = name;
    }
    Ok(item(ctx, &file, note))
}

/// The file `id` names, if `plugin` may see it.
pub(crate) async fn seen(
    ctx: &AppContext,
    plugin: &Identifier,
    id: &str,
    reach: MediaReach,
) -> Result<Option<FileRecord>> {
    let Some((file, _)) = visible(ctx, plugin, id).await? else {
        return Ok(None);
    };
    let sees = Reader::new(ctx, reach).await?.sees(&file).await?;
    Ok(sees.then_some(file))
}

/// `file`, which a person saved through `plugin`, with the plugin's description of it. The file
/// is theirs: the plugin does not hold it, and sees it again only while it is public.
pub(crate) async fn describe(
    ctx: &AppContext,
    plugin: &Identifier,
    file: &FileRecord,
    alt: String,
) -> ServiceResult<MediaItem> {
    let note = Note { saved: false, alt };
    let mut tx = ctx.db.begin_write().await?;
    write_note(&mut tx, plugin, file.id, &note, 0).await?;
    tx.commit().await?;
    Ok(item(ctx, file, note))
}

/// Forget what `plugin` said of files, and stop holding those it saved: one nothing else uses is
/// collected like any unused file.
pub(crate) async fn forget(ctx: &AppContext, db: &Db, plugin: &Identifier) -> Result<u64> {
    let mut tx = db.begin_write().await?;
    let saved: Vec<(Uuid,)> = tx
        .fetch_all(
            &Query::select()
                .column("file_id")
                .from(PLUGIN_MEDIA)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .and_where(Expr::col("saved").eq(true))
                .to_owned(),
        )
        .await?;
    for (file,) in &saved {
        ctx.media
            .files()
            .record_held_in(&mut tx, &holder(plugin, *file), &[])
            .await?;
    }
    let deleted = tx
        .execute(
            &Query::delete()
                .from_table(PLUGIN_MEDIA)
                .and_where(Expr::col("plugin").eq(plugin.as_str()))
                .to_owned(),
        )
        .await?;
    tx.commit().await?;
    Ok(deleted)
}
