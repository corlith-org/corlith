//! Working copies: the server-side autosave of an edit in progress (see the module
//! documentation). Every function here takes the principal the copy belongs to and touches
//! only that account's copies: there is no way to read or write another account's.

use std::collections::BTreeSet;

use chrono::{DateTime, TimeDelta, Utc};
use corlith_auth::Principal;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_db::Timestamp;
use corlith_db::sea_query::{Expr, ExprTrait, Order, Query};
use corlith_db::sqlx::types::Json;
use corlith_entity::{Entity, MAX_TITLE_CHARS, Subtype};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{
    MAX_PER_ACCOUNT, MAX_WORKING_COPY_BYTES, RETENTION_DAYS, WORKING_COPIES, db_now, throttled,
};
use crate::access::{EntityEdit, Operation, Target};
use crate::context::AppContext;

/// What a working copy is of: an existing item, or a new item of a content type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Item {
        entity_type: Identifier,
        id: Uuid,
    },
    New {
        entity_type: Identifier,
        subtype: Identifier,
    },
}

impl Subject {
    /// The stored key (`item:<id>` or `new:<type>.<subtype>`).
    fn key(&self) -> String {
        match self {
            Self::Item { id, .. } => format!("item:{}", id.hyphenated()),
            Self::New {
                entity_type,
                subtype,
            } => format!("new:{entity_type}.{subtype}"),
        }
    }
}

/// The values of an edit in progress: as the content form sends them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub published: bool,
    #[serde(default)]
    pub fields: Map<String, Value>,
}

impl Draft {
    /// Whether it says what `item` says already.
    pub fn says_what(&self, item: &Entity) -> bool {
        self.title == item.title
            && self.published == item.status
            && self.fields.iter().all(|(name, value)| {
                item.fields.get(name.as_str()).unwrap_or(&Value::Null) == value
            })
    }
}

/// One account's working copy.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WorkingCopy {
    pub id: Uuid,
    pub entity_type: String,
    pub subtype: String,
    pub entity_id: Option<Uuid>,
    /// The revision of the item the edit started from.
    pub base_revision: Option<Uuid>,
    /// The entry form it was made in.
    pub entry_form: String,
    pub draft: Draft,
    pub updated_at: DateTime<Utc>,
    /// The item has a newer revision than the one the edit started from.
    pub conflict: bool,
}

/// The answer to an autosave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Saved {
    pub id: Uuid,
    pub saved_at: DateTime<Utc>,
    /// The item changed since the revision the edit started from.
    pub conflict: bool,
}

/// The content type of `subject` and its stored item, after checking `principal` may edit
/// the item (or create one of the type): what may be autosaved or previewed. Anything else
/// is not found or refused exactly as the edit form would be.
async fn authorize(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
) -> Result<(Subtype, Option<Entity>)> {
    match subject {
        Subject::Item { entity_type, id } => {
            let stored = ctx
                .entity_access
                .load(principal, *id, Operation::Update)
                .await?;
            if &stored.entity_type != entity_type {
                return Err(Error::not_found("page"));
            }
            let subtype = ctx
                .subtypes
                .get(&stored.entity_type, &stored.subtype)
                .await?;
            Ok((subtype, Some(stored)))
        }
        Subject::New {
            entity_type,
            subtype,
        } => {
            let subtype = ctx.subtypes.get(entity_type, subtype).await?;
            ctx.entity_access
                .authorize(
                    principal,
                    Operation::Create,
                    &Target::new_entity(&subtype.entity_type, &subtype.name),
                )
                .await?;
            Ok((subtype, None))
        }
    }
}

fn account(principal: &Principal) -> Result<Uuid> {
    principal.user_id().ok_or(Error::Unauthenticated)
}

/// `draft` held to what entry form `form` offers `principal` now (other fields dropped: a
/// field the form does not offer, a hidden one included, is never stored), and the problems
/// a save of it by `principal` would meet now: the save's own checks, the author rules
/// included (formats, files, compositions, embedded items: [`EntityAccess::check_draft`]),
/// without the `required` rule (an edit in progress may be incomplete), nor the one that a picture
/// has a description ([`crate::composition::described`]): saving the item holds to both. This is the one check
/// of unsaved values, used before a copy is stored, restored into the form or previewed
/// (twelfth review C1): nothing is stored or shown from unsaved data that the same author
/// could not save.
///
/// [`EntityAccess::check_draft`]: crate::access::EntityAccess::check_draft
async fn checked(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    form: &str,
    mut draft: Draft,
) -> Result<(Draft, ValidationErrors)> {
    let offer = ctx.display.offer(principal, subtype, stored, form).await?;
    let offered: BTreeSet<String> = offer.fields().into_iter().collect();
    draft.fields.retain(|name, _| offered.contains(name));
    let mut errors = ctx
        .entity_access
        .check_draft(
            principal,
            subtype,
            stored,
            EntityEdit {
                title: draft.title.clone(),
                published: draft.published,
                fields: crate::composition::described(subtype, &draft.fields),
            },
        )
        .await?;
    if draft.title.chars().count() > MAX_TITLE_CHARS || draft.title.chars().any(char::is_control) {
        errors.add(
            "title",
            msg!("kernel-editorial-title-form", max = MAX_TITLE_CHARS),
        );
    }
    let bytes = serde_json::to_vec(&draft).map_err(Error::internal)?.len();
    if bytes > MAX_WORKING_COPY_BYTES {
        errors.add(
            "working_copy",
            msg!(
                "kernel-editorial-copy-too-large",
                max = MAX_WORKING_COPY_BYTES
            ),
        );
    }
    Ok((draft, errors))
}

/// A stored copy's `draft`, held to the offer and the checks as they are *now* ([`checked`]):
/// a field that no longer passes (the author lost a format, a file, sight of an embedded item,
/// or the field) is left out; `None` when what remains still does not pass.
async fn usable(
    ctx: &AppContext,
    principal: &Principal,
    subtype: &Subtype,
    stored: Option<&Entity>,
    form: &str,
    draft: Draft,
) -> Result<Option<Draft>> {
    let (mut draft, errors) = checked(ctx, principal, subtype, stored, form, draft).await?;
    if errors.is_empty() {
        return Ok(Some(draft));
    }
    draft
        .fields
        .retain(|name, _| errors.get(&format!("fields.{name}")).is_empty());
    let (draft, errors) = checked(ctx, principal, subtype, stored, form, draft).await?;
    Ok(errors.is_empty().then_some(draft))
}

/// The answer to a window that has not seen the account's last copy.
fn elsewhere() -> Error {
    Error::invalid("saved_at", msg!("kernel-editorial-copy-elsewhere"))
}

/// Count one filling in of the designer's canvas against `principal`'s account, as often as it
/// may autosave; refused when it asks too often.
pub fn admit_canvas(ctx: &AppContext, principal: &Principal) -> Result<()> {
    let account = account(principal)?;
    if ctx.editorial.canvas.admit(account, ctx.clock.monotonic()) {
        Ok(())
    } else {
        Err(Error::invalid("parts", throttled()))
    }
}

/// When `principal`'s copy of `subject` was last saved, also one [`find`] does not return because
/// it no longer passes its checks; `None` without a copy. What a window has to say it has seen
/// ([`save`], [`discard_seen`]).
pub async fn last_saved(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
) -> Result<Option<DateTime<Utc>>> {
    let account = account(principal)?;
    let row: Option<(Timestamp,)> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .column("updated_at")
                .from(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("subject").eq(subject.key()))
                .to_owned(),
        )
        .await?;
    Ok(row.map(|(at,)| at.as_datetime()))
}

/// Autosave `draft` (made in entry form `form`, from `base_revision` of the item) as
/// `principal`'s working copy of `subject`: authorized as an edit (or a create), held to the
/// form and checked (see [`checked`]), rate-limited per account, at most
/// [`MAX_PER_ACCOUNT`] copies per account (the least recently saved is dropped). The item is
/// never changed. `conflict` reports that the item has a newer revision than `base_revision`.
///
/// `seen` is when the copy was saved that the window has seen last. A copy saved since, by another
/// window of the account, is not written over (a problem keyed `saved_at`), unless it says just
/// this: then an answer was lost on its way. Without a copy anything may be saved.
pub async fn save(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
    form: &str,
    base_revision: Option<Uuid>,
    seen: Option<DateTime<Utc>>,
    draft: Draft,
) -> Result<Saved> {
    let account = account(principal)?;
    let (subtype, stored) = authorize(ctx, principal, subject).await?;
    if !ctx.editorial.autosave.admit(account, ctx.clock.monotonic()) {
        return Err(Error::invalid("working_copy", throttled()));
    }
    let form = Identifier::new(form)
        .map_err(|_| Error::invalid("entry_form", msg!("kernel-editorial-not-a-name")))?;
    let (draft, errors) = checked(
        ctx,
        principal,
        &subtype,
        stored.as_ref(),
        form.as_str(),
        draft,
    )
    .await?;
    errors.into_result()?;
    let conflict = stored
        .as_ref()
        .is_some_and(|stored| base_revision != Some(stored.latest_revision_id()));
    let base_revision = stored.as_ref().and(base_revision);
    let data = serde_json::to_value(&draft).map_err(Error::internal)?;
    let bytes = i64::try_from(serde_json::to_vec(&draft).map_err(Error::internal)?.len())
        .unwrap_or(i64::MAX);
    let key = subject.key();
    let now = Timestamp::now();
    // What the copy names (a file uploaded for it) is recorded with it: no file it names is
    // collected while it is kept (thirty-first review X3).
    let named = ctx.media.namer().named(&data);
    // The write runs again if it loses a lock conflict (thirty-fifth review AB4): it reads
    // what it changes and commits nothing until the end, so a second run is the same write.
    let (id, saved_at) = ctx
        .db
        .retry_transient(|| async {
            let data = data.clone();
            let mut tx = ctx.db.begin_write().await?;
            let existing: Option<(Uuid, Timestamp, Json<Value>)> = tx
                .fetch_optional(
                    &Query::select()
                        .columns(["id", "updated_at", "data"])
                        .from(WORKING_COPIES)
                        .and_where(Expr::col("account_id").eq(account))
                        .and_where(Expr::col("subject").eq(key.as_str()))
                        .to_owned(),
                )
                .await?;
            let id = match existing {
                Some((id, at, kept)) => {
                    if seen != Some(at.as_datetime()) {
                        return if kept.0 == data {
                            Ok((id, at.as_datetime()))
                        } else {
                            Err(elsewhere())
                        };
                    }
                    let written = tx
                        .execute(
                            &Query::update()
                                .table(WORKING_COPIES)
                                .value("data", data)
                                .value("bytes", bytes)
                                .value("base_revision", base_revision)
                                .value("entry_form", form.as_str())
                                .value("updated_at", now)
                                .and_where(Expr::col("id").eq(id))
                                // Another may have come first since it was read.
                                .and_where(Expr::col("updated_at").eq(at))
                                .to_owned(),
                        )
                        .await?;
                    if written == 0 {
                        return Err(elsewhere());
                    }
                    id
                }
                None => {
                    // Room for one more: the least recently saved copies of this account go first.
                    let held: Vec<(Uuid,)> = tx
                        .fetch_all(
                            &Query::select()
                                .column("id")
                                .from(WORKING_COPIES)
                                .and_where(Expr::col("account_id").eq(account))
                                .order_by("updated_at", Order::Asc)
                                .order_by("id", Order::Asc)
                                .to_owned(),
                        )
                        .await?;
                    let held_count = i64::try_from(held.len()).unwrap_or(i64::MAX);
                    let excess = usize::try_from(held_count - MAX_PER_ACCOUNT + 1).unwrap_or(0);
                    if excess > 0 {
                        tx.execute(
                            &Query::delete()
                                .from_table(WORKING_COPIES)
                                .and_where(
                                    Expr::col("id")
                                        .is_in(held.iter().take(excess).map(|(id,)| *id)),
                                )
                                .to_owned(),
                        )
                        .await?;
                    }
                    let id = Uuid::now_v7();
                    tx.execute(
                        &Query::insert()
                            .into_table(WORKING_COPIES)
                            .columns([
                                "id",
                                "account_id",
                                "subject",
                                "entity_type",
                                "subtype",
                                "entity_id",
                                "base_revision",
                                "entry_form",
                                "data",
                                "bytes",
                                "created_at",
                                "updated_at",
                            ])
                            .values([
                                id.into(),
                                account.into(),
                                key.as_str().into(),
                                subtype.entity_type.as_str().into(),
                                subtype.name.as_str().into(),
                                stored.as_ref().map(|stored| stored.id).into(),
                                base_revision.into(),
                                form.as_str().into(),
                                data.into(),
                                bytes.into(),
                                now.into(),
                                now.into(),
                            ])
                            .map_err(Error::internal)?
                            .to_owned(),
                    )
                    .await?;
                    id
                }
            };
            ctx.media
                .files()
                .record_draft_in(&mut tx, &crate::file_uses::working_copy_holder(id), &named)
                .await?;
            tx.commit().await?;
            Ok((id, now.as_datetime()))
        })
        .await?;
    Ok(Saved {
        id,
        saved_at,
        conflict,
    })
}

type Row = (
    Uuid,
    String,
    String,
    Option<Uuid>,
    Option<Uuid>,
    String,
    Json<Value>,
    Timestamp,
);

/// `principal`'s own working copy of `subject`, if they have one and may still edit the item
/// (or create one of the type); `conflict` is decided against the item's current revision.
/// What it holds is held to the form and the checks as they are now ([`usable`]): restoring a
/// copy into the form never brings back a value the author could not save now.
pub async fn find(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
) -> Result<Option<WorkingCopy>> {
    Ok(copy_of(ctx, principal, subject)
        .await?
        .map(|(copy, _, _)| copy))
}

/// [`find`], with the content type and the stored item (`None`: a new one).
async fn copy_of(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
) -> Result<Option<(WorkingCopy, Subtype, Option<Entity>)>> {
    let account = account(principal)?;
    let (subtype, stored) = authorize(ctx, principal, subject).await?;
    let row: Option<Row> = ctx
        .db
        .fetch_optional(
            &Query::select()
                .columns([
                    "id",
                    "entity_type",
                    "subtype",
                    "entity_id",
                    "base_revision",
                    "entry_form",
                    "data",
                    "updated_at",
                ])
                .from(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("subject").eq(subject.key()))
                .to_owned(),
        )
        .await?;
    let Some((
        id,
        entity_type,
        subtype_name,
        entity_id,
        base_revision,
        entry_form,
        data,
        updated_at,
    )) = row
    else {
        return Ok(None);
    };
    let Ok(draft) = serde_json::from_value::<Draft>(data.0) else {
        tracing::warn!(%id, "a stored working copy does not parse; it is ignored");
        return Ok(None);
    };
    let Some(draft) = usable(
        ctx,
        principal,
        &subtype,
        stored.as_ref(),
        &entry_form,
        draft,
    )
    .await?
    else {
        tracing::warn!(%id, "a stored working copy no longer passes its checks; it is ignored");
        return Ok(None);
    };
    let copy = WorkingCopy {
        id,
        entity_type,
        subtype: subtype_name,
        entity_id,
        conflict: stored
            .as_ref()
            .is_some_and(|stored| base_revision != Some(stored.latest_revision_id())),
        base_revision,
        entry_form,
        draft,
        updated_at: updated_at.as_datetime(),
    };
    Ok(Some((copy, subtype, stored)))
}

/// Delete `principal`'s own working copy of `subject` (after a save, or when they discard
/// it). Whether there was one.
pub async fn discard(ctx: &AppContext, principal: &Principal, subject: &Subject) -> Result<bool> {
    let account = account(principal)?;
    let deleted = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("subject").eq(subject.key()))
                .to_owned(),
        )
        .await?;
    Ok(deleted > 0)
}

/// [`discard`] for a window that has seen the copy saved at `seen`: one saved since by another
/// window stays (a problem keyed `saved_at`).
pub async fn discard_seen(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
    seen: Option<DateTime<Utc>>,
) -> Result<bool> {
    let Some(at) = last_saved(ctx, principal, subject).await? else {
        return Ok(false);
    };
    if seen != Some(at) {
        return Err(elsewhere());
    }
    let account = account(principal)?;
    let deleted = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .and_where(Expr::col("subject").eq(subject.key()))
                .and_where(Expr::col("updated_at").eq(Timestamp::saturating(at)))
                .to_owned(),
        )
        .await?;
    if deleted == 0 {
        return Err(elsewhere());
    }
    Ok(true)
}

/// The item `principal`'s working copy of `subject` describes, unsaved: the stored item (or a
/// new one they would own) with the copy's title, status and values, for the live preview.
/// Not found when they have no copy or may no longer edit the item. The copy is held to the
/// form and checked as a save by them would be now ([`find`]), so a preview never shows (or
/// describes the files of) a value they could not save.
pub async fn preview_item(
    ctx: &AppContext,
    principal: &Principal,
    subject: &Subject,
) -> Result<(Entity, Subtype)> {
    let account = account(principal)?;
    if !ctx.editorial.preview.admit(account, ctx.clock.monotonic()) {
        return Err(Error::invalid("preview", throttled()));
    }
    let (copy, subtype, stored) = copy_of(ctx, principal, subject)
        .await?
        .ok_or_else(|| Error::not_found("working copy"))?;
    let mut item = match stored {
        Some(stored) => stored,
        None => crate::display::unsaved_item(&subtype, principal),
    };
    item.title = copy.draft.title;
    item.status = copy.draft.published;
    for (name, value) in copy.draft.fields {
        if Value::is_null(&value) {
            item.fields.remove(&name);
        } else {
            item.fields.insert(name, value);
        }
    }
    Ok((item, subtype))
}

/// Delete every working copy of account `account` (twelfth review C9: an account that is
/// deleted or blocked keeps no unsaved drafts). How many were deleted.
pub async fn discard_account(ctx: &AppContext, account: Uuid) -> Result<u64> {
    ctx.db
        .execute(
            &Query::delete()
                .from_table(WORKING_COPIES)
                .and_where(Expr::col("account_id").eq(account))
                .to_owned(),
        )
        .await
}

/// Delete working copies not saved for [`RETENTION_DAYS`] days, those of accounts that no
/// longer exist, and those of items that no longer exist (the
/// `editorial.prune_working_copies` job). How many were deleted.
pub async fn prune(ctx: &AppContext) -> Result<u64> {
    let now = db_now(&ctx.db).await?;
    let cutoff = Timestamp::saturating(now - TimeDelta::days(RETENTION_DAYS));
    let mut deleted = ctx
        .db
        .execute(
            &Query::delete()
                .from_table(WORKING_COPIES)
                .and_where(Expr::col("updated_at").lt(cutoff))
                .to_owned(),
        )
        .await?;
    deleted += ctx
        .db
        .execute(
            &Query::delete()
                .from_table(WORKING_COPIES)
                .and_where(
                    Expr::col("account_id")
                        .not_in_subquery(Query::select().column("id").from("users").to_owned()),
                )
                .to_owned(),
        )
        .await?;
    let mut after = Uuid::nil();
    loop {
        let batch: Vec<(Uuid,)> = ctx
            .db
            .fetch_all(
                &Query::select()
                    .distinct()
                    .column("entity_id")
                    .from(WORKING_COPIES)
                    .and_where(Expr::col("entity_id").is_not_null())
                    .and_where(Expr::col("entity_id").gt(after))
                    .order_by("entity_id", Order::Asc)
                    .limit(500)
                    .to_owned(),
            )
            .await?;
        let Some((last,)) = batch.last() else {
            break;
        };
        after = *last;
        let ids: Vec<Uuid> = batch.iter().map(|(id,)| *id).collect();
        let existing: BTreeSet<Uuid> = ctx
            .entities
            .get_many_raw(&ids)
            .await?
            .into_iter()
            .map(|entity| entity.id)
            .collect();
        let gone: Vec<Uuid> = ids
            .into_iter()
            .filter(|id| !existing.contains(id))
            .collect();
        if !gone.is_empty() {
            deleted += ctx
                .db
                .execute(
                    &Query::delete()
                        .from_table(WORKING_COPIES)
                        .and_where(Expr::col("entity_id").is_in(gone))
                        .to_owned(),
                )
                .await?;
        }
    }
    Ok(deleted)
}
