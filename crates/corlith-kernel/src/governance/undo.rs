//! **Undo from the audit log** (ARCHITECTURE "The approval inbox and undo"): a recorded change
//! taken back from what its record holds, and from nothing stored besides. [`WAYS`] says of every
//! action how, or why not.
//!
//! An undo is a change like any other: made by the person who asks for it, through the function
//! that makes the change by hand, with its permission, its checks and its record. It always takes
//! the step-up. That nothing changed since is compared by that function under its lock
//! ([`Way::Document`]: [`crate::config_transfer::EditChange::Restore`]). Beside the record of the
//! change itself, in the same transaction, [`actions::AUDIT_UNDO`] names the record undone
//! ([`undone`]).

use std::collections::BTreeMap;
use std::sync::Mutex;

use corlith_auth::UserStatus;
use corlith_core::{Error, Message, Result, Text, msg};
use corlith_entity::config_translation::overlay_target;
use serde_json::{Value, json};
use uuid::Uuid;

use super::audit::AuditAction;
use super::{
    Actor, AuditEntry, ImportScope, Target, accounts, actions, agents, audit_entry_for,
    require_now, require_step_up, said,
};
use crate::config_transfer::{Documents, Edit, EditChange};
use crate::context::AppContext;
use crate::items;
use crate::language::configuration;
use crate::tools::Invoker;

/// Who reads the audit log (declared by the administration module).
const AUDIT_VIEW: &str = "audit.view";

tokio::task_local! {
    /// The record being undone and its action, until the change's own record took it.
    static UNDOING: Mutex<Option<(Uuid, String)>>;
}

/// The record that the change being recorded undoes, once: what `GovernanceLock::record` writes
/// [`actions::AUDIT_UNDO`] with, beside the change's own record.
pub(super) fn undone() -> Option<(Uuid, String)> {
    UNDOING
        .try_with(|undoing| {
            undoing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        })
        .ok()
        .flatten()
}

/// How the records of an action are undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// The target is a stored document, and the record holds it before and after.
    Document,
    /// A menu made or deleted: the record holds it once, as `menu`.
    Made,
    Removed,
    Grants,
    Status,
    Publication,
    /// Not at all.
    Never(Never),
}

/// Why a change is not undone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Never {
    /// What was deleted is kept nowhere.
    Deleted,
    /// Passwords, tokens, sessions, keys.
    Credential,
    /// The record does not hold what was there before.
    NotKept,
    /// It is changed back where it is changed.
    OwnPage,
    /// It records that something happened or ran.
    Event,
    /// A content type: changing it back could drop values.
    Structure,
    /// An item's own history is where it is put back.
    History,
    /// An action this version does not know.
    Unknown,
}

impl Never {
    fn why(self) -> Message {
        match self {
            Self::Deleted => msg!("kernel-undo-deleted"),
            Self::Credential => msg!("kernel-undo-credential"),
            Self::NotKept => msg!("kernel-undo-not-kept"),
            Self::OwnPage => msg!("kernel-undo-own-page"),
            Self::Event => msg!("kernel-undo-event"),
            Self::Structure => msg!("kernel-undo-structure"),
            Self::History => msg!("kernel-undo-history"),
            Self::Unknown => msg!("kernel-undo-unknown"),
        }
    }
}

use Never::{Credential, Deleted, Event, History, NotKept, OwnPage, Structure};
use Way::{Document, Grants, Made, Publication, Removed, Status};

/// Every audit action and how its records are undone (a test fails for one that is missing).
const WAYS: &[(AuditAction, Way)] = &[
    (actions::USER_CREATE, Way::Never(OwnPage)),
    (actions::USER_UPDATE, Way::Never(OwnPage)),
    (actions::USER_STATUS, Status),
    (actions::USER_PASSWORD, Way::Never(Credential)),
    (actions::USER_DELETE, Way::Never(Deleted)),
    (actions::USER_ROLE_LEND, Way::Never(OwnPage)),
    (actions::USER_ROLE_END, Way::Never(OwnPage)),
    (actions::USER_VERIFY_EMAIL, Way::Never(Event)),
    (actions::USER_PASSWORD_RESET, Way::Never(Credential)),
    (actions::USER_VERIFICATION_LINK, Way::Never(Event)),
    (actions::USER_RESET_LINK, Way::Never(Event)),
    (actions::USER_ADDRESS_LINK, Way::Never(Event)),
    (actions::USER_ADDRESS, Way::Never(Credential)),
    (actions::USER_SESSIONS_END, Way::Never(Credential)),
    (actions::USER_SIGN_IN_LINK, Way::Never(Credential)),
    (actions::USER_SIGN_IN_LINK_USED, Way::Never(Event)),
    (actions::USER_SELF_SERVICE_SUMMARY, Way::Never(Event)),
    (actions::USER_SIGN_UP, Way::Never(Event)),
    (actions::USER_SIGN_UPS_PRUNED, Way::Never(Deleted)),
    (actions::USER_RESEND_VERIFICATION, Way::Never(Event)),
    (actions::USER_CARD, Way::Never(OwnPage)),
    (actions::TWO_STEP_BEGIN, Way::Never(Credential)),
    (actions::TWO_STEP_ENROL, Way::Never(Credential)),
    (actions::TWO_STEP_CANCEL, Way::Never(Credential)),
    (actions::TWO_STEP_RECOVERY_CODES, Way::Never(Credential)),
    (actions::TWO_STEP_REMOVE, Way::Never(Credential)),
    (actions::TWO_STEP_RESET, Way::Never(Credential)),
    (actions::TWO_STEP_RECOVERY_CODE_USED, Way::Never(Credential)),
    (actions::TWO_STEP_ENROLMENT_CODE, Way::Never(Credential)),
    (actions::TWO_STEP_FAILED, Way::Never(Event)),
    (actions::API_TOKEN_CREATE, Way::Never(OwnPage)),
    (actions::API_TOKEN_REVOKE, Way::Never(Credential)),
    (actions::AGENT_CREATE, Way::Never(OwnPage)),
    (actions::AGENT_BUDGETS, Way::Never(OwnPage)),
    (actions::AGENT_PAUSE, Way::Never(OwnPage)),
    (actions::AGENT_RESUME, Way::Never(OwnPage)),
    (actions::AGENT_DELETE, Way::Never(Deleted)),
    (actions::AGENT_PAUSE_ALL, Way::Never(OwnPage)),
    (actions::AGENT_RESUME_ALL, Way::Never(OwnPage)),
    (actions::AGENT_BUDGET_EXHAUSTED, Way::Never(Event)),
    (actions::APPROVAL_ASK, Way::Never(Event)),
    (actions::APPROVAL_APPROVE, Way::Never(Event)),
    (actions::APPROVAL_REFUSE, Way::Never(Event)),
    (actions::APPROVAL_OUTCOME, Way::Never(Event)),
    (actions::APPROVAL_END, Way::Never(Event)),
    (actions::APPROVAL_ENABLE, Way::Never(OwnPage)),
    (actions::APPROVAL_DISABLE, Way::Never(OwnPage)),
    // What the steps changed is recorded beside these, and undone there where it can be.
    (actions::ASSISTANT_RUN, Way::Never(Event)),
    (actions::ASSISTANT_OUTCOME, Way::Never(Event)),
    // The record beside it, of the change that was made, is the one to undo.
    (actions::AUDIT_UNDO, Way::Never(Event)),
    (actions::ROLE_CREATE, Way::Never(OwnPage)),
    (actions::ROLE_UPDATE, Way::Never(OwnPage)),
    (actions::ROLE_DELETE, Way::Never(Deleted)),
    (actions::ROLE_GRANTS, Grants),
    (actions::ROLE_GRANTS_FORBIDDEN, Way::Never(Event)),
    (actions::ROLE_GRANTS_MOVE, Way::Never(Event)),
    (actions::ROLE_GRANTS_RETIRE, Way::Never(Event)),
    (actions::ROLE_TWO_STEP, Way::Never(OwnPage)),
    (actions::SITE_KEY_RESET, Way::Never(Credential)),
    (actions::SITE_SETUP, Way::Never(Event)),
    (actions::FILE_USES_MARK, Way::Never(Event)),
    (actions::MAINTENANCE_SET, Way::Never(OwnPage)),
    (actions::DEPLOY_RUN, Way::Never(Event)),
    (actions::DEPLOY_STEP, Way::Never(OwnPage)),
    (actions::CONFIG_IMPORT, Way::Never(NotKept)),
    (actions::CONFIG_TRANSLATION_UPDATE, Document),
    // No import takes the interface's wording, so none puts it back.
    (actions::INTERFACE_OVERRIDES_UPDATE, Way::Never(OwnPage)),
    (actions::LANGUAGE_SETTINGS_UPDATE, Document),
    (actions::CARD_SETTINGS_UPDATE, Document),
    (actions::EDITORIAL_SETTINGS_UPDATE, Document),
    (actions::SEARCH_SETTINGS_UPDATE, Document),
    (actions::SEARCH_REBUILD, Way::Never(Event)),
    // A format counts its changes, and what is made with it is kept by that count: an older
    // document must not bring an older count back.
    (actions::TEXT_FORMAT_UPDATE, Way::Never(OwnPage)),
    (actions::TEXT_FORMAT_INSTALL, Way::Never(OwnPage)),
    // The record names the theme only, not the whole document.
    (actions::THEME_ACTIVATE, Way::Never(OwnPage)),
    (actions::THEME_SETTINGS_UPDATE, Document),
    (actions::THEME_PLACEMENTS_UPDATE, Document),
    (actions::DESIGN_SITE_UPDATE, Document),
    (actions::PLACEMENTS_TRANSLATION_UPDATE, Document),
    (actions::LISTING_UPDATE, Document),
    (actions::LISTING_DELETE, Document),
    (actions::SUBTYPE_CREATE, Way::Never(Structure)),
    (actions::SUBTYPE_UPDATE, Way::Never(Structure)),
    (actions::SUBTYPE_DELETE, Way::Never(Structure)),
    (actions::SUBTYPE_RENAME, Way::Never(Structure)),
    (actions::PRESENTATION_UPDATE, Document),
    (actions::ENTRY_FORM_UPDATE, Document),
    (actions::PRESENTATION_RESET, Document),
    (actions::ENTRY_FORM_RESET, Document),
    (actions::STAGE_SET_UPDATE, Document),
    (actions::STAGE_SET_DELETE, Document),
    (actions::CONTENT_STAGE_MOVE, Way::Never(History)),
    (actions::CONTENT_SCHEDULE_SET, Way::Never(OwnPage)),
    (actions::CONTENT_PREVIEW_LINK, Way::Never(Event)),
    (actions::CONTENT_SCHEDULE_CANCEL, Way::Never(OwnPage)),
    (actions::CONTENT_SCHEDULE_RUN, Way::Never(History)),
    (actions::CONTENT_SCHEDULE_SKIP, Way::Never(Event)),
    (actions::CONTENT_DELETE, Way::Never(Deleted)),
    (actions::CONTENT_REVISIONS_TRIM, Way::Never(Deleted)),
    (actions::CONTENT_PUBLISH, Publication),
    (actions::CONTENT_UNPUBLISH, Publication),
    (actions::CONTENT_HEADS, Way::Never(Event)),
    (actions::CONTENT_KEY_RELEASE, Way::Never(Event)),
    (actions::CONTENT_IMPORT, Way::Never(History)),
    (actions::CONTENT_EXPORT, Way::Never(Event)),
    (actions::PREVIEW_PROMOTE, Way::Never(History)),
    (actions::PREVIEW_ADOPT, Way::Never(Event)),
    (actions::IMPORT_RUN, Way::Never(OwnPage)),
    (actions::IMPORT_ROLLBACK, Way::Never(Deleted)),
    (actions::CONTENT_RECORD_INVALID, Way::Never(Event)),
    (actions::PLUGIN_INSTALL, Way::Never(OwnPage)),
    (actions::PLUGIN_STAGE, Way::Never(OwnPage)),
    (actions::PLUGIN_INSTALL_REFUSED, Way::Never(Event)),
    (actions::PLUGIN_CATALOGUE, Way::Never(OwnPage)),
    (actions::PLUGIN_ENABLE, Way::Never(OwnPage)),
    (actions::PLUGIN_APPROVE, Way::Never(OwnPage)),
    (actions::PLUGIN_REJECT, Way::Never(OwnPage)),
    (actions::PLUGIN_DISABLE, Way::Never(OwnPage)),
    (actions::PLUGIN_UNINSTALL, Way::Never(Deleted)),
    (actions::PLUGIN_RECOVER, Way::Never(OwnPage)),
    (actions::PLUGIN_ACTIVATE, Way::Never(OwnPage)),
    (actions::PLUGIN_ROLLBACK, Way::Never(OwnPage)),
    (actions::PLUGIN_SETTINGS, Way::Never(OwnPage)),
    (actions::PLUGIN_KEY_REVOKED, Way::Never(Credential)),
    (actions::PLUGIN_PROBATION_FAILED, Way::Never(Event)),
    (actions::PLUGIN_PROMOTE_SOAKED, Way::Never(OwnPage)),
    (actions::PLUGIN_UNAUTHENTICATED_LEDGER, Way::Never(Event)),
    (actions::PLUGIN_ADOPT_LEDGER_KEY, Way::Never(Event)),
    (actions::JOB_RETRY, Way::Never(Event)),
    (actions::JOB_CANCEL, Way::Never(OwnPage)),
    (actions::JOB_PURGE, Way::Never(Deleted)),
    (actions::JOB_RUN_DUE, Way::Never(Event)),
    (actions::JOB_QUEUE_PAUSE, Way::Never(OwnPage)),
    (actions::JOB_QUEUE_RESUME, Way::Never(OwnPage)),
    (actions::CACHE_CLEAR, Way::Never(Event)),
    (actions::CACHE_INVALIDATE, Way::Never(Event)),
    (actions::CACHE_WARM, Way::Never(Event)),
    (actions::STATE_SET, Way::Never(NotKept)),
    (actions::STATE_DELETE, Way::Never(NotKept)),
    (actions::MAIL_SUPPRESS, Way::Never(OwnPage)),
    (actions::MAIL_UNSUPPRESS, Way::Never(OwnPage)),
    (actions::MAIL_TEST, Way::Never(Event)),
    (actions::MAIL_SENDER_ADD, Way::Never(OwnPage)),
    (actions::MAIL_SENDER_CONFIRM, Way::Never(OwnPage)),
    (actions::MAIL_SENDER_REMOVE, Way::Never(OwnPage)),
    (actions::MEDIA_UPLOAD, Way::Never(OwnPage)),
    (actions::MEDIA_FILMS_UPDATE, Document),
    (actions::MEDIA_RENDITIONS_UPDATE, Document),
    (actions::MEDIA_RENDITIONS_FLUSH, Way::Never(Event)),
    (actions::MEDIA_RENDITIONS_BUILD, Way::Never(Event)),
    (actions::FAILURE_DETAIL, Way::Never(Event)),
    (actions::MEDIA_DELETE, Way::Never(Deleted)),
    (actions::PERSONAL_EXPORT, Way::Never(Event)),
    (actions::PERSONAL_ERASE, Way::Never(Deleted)),
    (actions::BACKUP_CREATE, Way::Never(Event)),
    (actions::BACKUP_START, Way::Never(Event)),
    (actions::BACKUP_SANITISE, Way::Never(Event)),
    (actions::BACKUP_RESTORE, Way::Never(Event)),
    (actions::MEDIA_PURGE, Way::Never(Deleted)),
    (actions::ALIAS_UPDATE, Way::Never(OwnPage)),
    (actions::ALIAS_DELETE, Way::Never(OwnPage)),
    (actions::ALIAS_REGENERATE, Way::Never(Event)),
    (actions::ALIAS_FOLLOW, Way::Never(Event)),
    (actions::ALIAS_EVICT, Way::Never(Event)),
    (actions::PATTERN_UPDATE, Document),
    (actions::PATHS_SETTINGS_UPDATE, Document),
    (actions::REDIRECT_CREATE, Way::Never(OwnPage)),
    (actions::REDIRECT_UPDATE, Way::Never(OwnPage)),
    (actions::REDIRECT_DELETE, Way::Never(OwnPage)),
    (actions::REDIRECT_PRUNE, Way::Never(Deleted)),
    (actions::MENU_CREATE, Made),
    (actions::MENU_UPDATE, Document),
    (actions::MENU_DELETE, Removed),
    (actions::MENU_INSTALL, Made),
    (actions::MENU_TRANSLATION_UPDATE, Document),
    // Of a document nobody classified: there is none, so none could be tried.
    (
        actions::CONFIG_TRANSLATION_UNCLASSIFIED,
        Way::Never(OwnPage),
    ),
];

/// The names of the actions undone by putting a stored document back.
pub fn document_actions() -> impl Iterator<Item = &'static str> {
    WAYS.iter()
        .filter(|(_, way)| matches!(way, Document | Made | Removed))
        .map(|(action, _)| action.name())
}

/// What undoing a record does: the change, with what must still be there for it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum How {
    /// Store `value` as document `name` (`None`: delete it) while it is `expected`.
    Document {
        name: String,
        expected: Option<Value>,
        value: Option<Value>,
        /// The translations that went with the document, to put back with it.
        translations: BTreeMap<String, Value>,
        /// The action and the summary of the change by hand.
        record: (AuditAction, Value),
    },
    /// Grant and take from `role`, while it holds what is taken and none of what is granted.
    Grants {
        role: String,
        grant: Vec<String>,
        revoke: Vec<String>,
    },
    /// Give account `id` status `to` while it has status `from`.
    Status {
        id: Uuid,
        from: UserStatus,
        to: UserStatus,
    },
    /// Publish or unpublish `item` while it is at `revision`.
    Publication {
        item: Uuid,
        revision: Uuid,
        publish: bool,
    },
}

impl How {
    /// The import that puts a document back.
    fn scope(&self) -> Option<ImportScope> {
        match self {
            Self::Document {
                name,
                expected,
                value,
                translations,
                record,
            } => Some(ImportScope::Edit(Edit {
                name: name.clone(),
                change: EditChange::Restore {
                    expected: expected.clone(),
                    value: value.clone(),
                    translations: translations.clone(),
                    record: record.clone(),
                },
            })),
            _ => None,
        }
    }
}

/// A stored value that is there.
fn there(value: &Value) -> Option<Value> {
    (!value.is_null()).then(|| value.clone())
}

/// What the record of the change back says, and under which action: a document put back is
/// recorded as made or changed, one taken away as deleted or reset, as by hand.
fn recorded_as(
    action: &str,
    before: Option<&Value>,
    after: Option<&Value>,
) -> Option<(AuditAction, Value)> {
    let whole = json!({ "before": before, "after": after });
    let named = |name: &str| actions::ALL.iter().copied().find(|a| a.name() == name);
    if [
        actions::MENU_CREATE.name(),
        actions::MENU_DELETE.name(),
        actions::MENU_INSTALL.name(),
    ]
    .contains(&action)
    {
        return Some(match after {
            Some(menu) => (actions::MENU_CREATE, json!({ "menu": menu })),
            None => (actions::MENU_DELETE, json!({ "menu": before })),
        });
    }
    let (made, gone) = match named(action)? {
        actions::LISTING_UPDATE | actions::LISTING_DELETE => {
            (actions::LISTING_UPDATE, actions::LISTING_DELETE)
        }
        actions::STAGE_SET_UPDATE | actions::STAGE_SET_DELETE => {
            (actions::STAGE_SET_UPDATE, actions::STAGE_SET_DELETE)
        }
        actions::PRESENTATION_UPDATE | actions::PRESENTATION_RESET => {
            (actions::PRESENTATION_UPDATE, actions::PRESENTATION_RESET)
        }
        actions::ENTRY_FORM_UPDATE | actions::ENTRY_FORM_RESET => {
            (actions::ENTRY_FORM_UPDATE, actions::ENTRY_FORM_RESET)
        }
        other => (other, other),
    };
    Some((if after.is_some() { made } else { gone }, whole))
}

/// Whether `patterns`, recorded as saved, were empty: such a document is deleted, not stored.
fn no_patterns(patterns: &Value) -> bool {
    ["alias", "title", "description"]
        .iter()
        .all(|part| patterns[*part].as_str().is_none_or(str::is_empty))
}

/// How the change `entry` records is undone, or why it is not.
fn how(entry: &AuditEntry) -> std::result::Result<How, Message> {
    let way = WAYS
        .iter()
        .find(|(action, _)| action.name() == entry.action)
        .map_or(Way::Never(Never::Unknown), |(_, way)| *way);
    let summary = &entry.summary;
    let not_kept = || Never::NotKept.why();
    let ids = |list: &Value| -> Vec<String> {
        list.as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| id.as_str().map(str::to_owned))
            .collect()
    };
    let id = |value: &Value| value.as_str().and_then(|id| Uuid::try_parse(id).ok());
    let document = |before: Option<Value>, after: Option<Value>| {
        // Undone: what was after is taken for what was before.
        let record =
            recorded_as(&entry.action, after.as_ref(), before.as_ref()).ok_or_else(not_kept)?;
        if entry.target_kind != "config" || before == after {
            return Err(not_kept());
        }
        Ok(How::Document {
            name: entry.target.clone(),
            translations: if after.is_none() {
                configuration::recorded(summary)
            } else {
                BTreeMap::new()
            },
            expected: after,
            value: before,
            record,
        })
    };
    match way {
        Way::Never(never) => Err(never.why()),
        Way::Document => {
            // A record without either member says less than an undo needs.
            if summary.get("before").is_none() {
                return Err(not_kept());
            }
            let after = there(&summary["after"]).filter(|after| {
                entry.action != actions::PATTERN_UPDATE.name() || !no_patterns(after)
            });
            document(there(&summary["before"]), after)
        }
        Way::Made => document(None, Some(there(&summary["menu"]).ok_or_else(not_kept)?)),
        Way::Removed => document(Some(there(&summary["menu"]).ok_or_else(not_kept)?), None),
        Way::Grants => {
            let (granted, revoked) = (ids(&summary["granted"]), ids(&summary["revoked"]));
            if granted.is_empty() && revoked.is_empty() {
                return Err(not_kept());
            }
            Ok(How::Grants {
                role: entry.target.clone(),
                grant: revoked,
                revoke: granted,
            })
        }
        Way::Status => {
            let status = |value: &Value| {
                value
                    .as_str()
                    .and_then(|text| UserStatus::try_from(text.to_owned()).ok())
            };
            // The target is `name (id)`.
            let account = entry
                .target
                .rsplit_once('(')
                .and_then(|(_, id)| Uuid::try_parse(id.trim_end_matches(')')).ok());
            match (
                account,
                status(&summary["before"]),
                status(&summary["after"]),
            ) {
                (Some(id), Some(to), Some(from)) if from != to => Ok(How::Status { id, from, to }),
                _ => Err(not_kept()),
            }
        }
        Way::Publication => match (id(&summary["item"]), id(&summary["revision"])) {
            (Some(item), Some(revision)) => Ok(How::Publication {
                item,
                revision,
                publish: entry.action == actions::CONTENT_UNPUBLISH.name(),
            }),
            _ => Err(not_kept()),
        },
    }
}

/// What undoing a record would do, as things stand.
#[derive(Debug, Clone, PartialEq)]
pub struct Undo {
    pub record: AuditEntry,
    /// Whether the kind of change can be undone at all.
    pub possible: bool,
    /// Why it cannot be undone, or what is in the way now.
    pub problem: Option<Text>,
    /// What is there now, and what would be after it (null: nothing).
    pub now: Value,
    pub then: Value,
    /// The languages whose translations come back with a deleted document, by code.
    pub translations: Vec<String>,
    /// What does not come back with it, and why.
    pub left: Vec<String>,
    pub(crate) how: Option<How>,
}

impl Undo {
    /// Whether nothing is in the way.
    pub fn ready(&self) -> bool {
        self.possible && self.problem.is_none()
    }

    /// The change, or the refusal: impossible, or something in the way.
    pub(crate) fn change(&self) -> Result<&How> {
        match (&self.how, &self.problem) {
            (Some(how), None) => Ok(how),
            (_, problem) => Err(Error::conflict(
                problem
                    .clone()
                    .unwrap_or_else(|| Never::Unknown.why().into())
                    .current(),
            )),
        }
    }
}

/// What is there now that undoing `how` replaces, what would be there after it, and whether what
/// the record left is still there. Read for whoever may read the record: the same document, role,
/// account or item, whose every later change is a record of the same readers.
async fn compared(ctx: &AppContext, how: &How) -> Result<(Value, Value, bool)> {
    Ok(match how {
        How::Document {
            name,
            expected,
            value,
            ..
        } => {
            let now = ctx.config.get(name).await?;
            let same = now == *expected;
            (json!(now), json!(value), same)
        }
        How::Grants {
            role,
            grant,
            revoke,
        } => {
            let now: std::collections::BTreeSet<String> = match ctx.roles.permissions_of(role).await
            {
                Ok(held) => held.into_iter().collect(),
                Err(Error::NotFound(_)) => return Ok((Value::Null, Value::Null, false)),
                Err(error) => return Err(error),
            };
            let same = holds_since(&now, grant, revoke);
            let mut then = now.clone();
            then.retain(|permission| !revoke.contains(permission));
            then.extend(grant.iter().cloned());
            (json!(now), json!(then), same)
        }
        How::Status { id, from, to } => match ctx.users.get(*id).await {
            Ok(user) => (json!(user.status), json!(to), user.status == *from),
            Err(Error::NotFound(_)) => (Value::Null, json!(to), false),
            Err(error) => return Err(error),
        },
        How::Publication {
            item,
            revision,
            publish,
        } => match ctx.entities.get_raw(*item).await {
            Ok(stored) => (
                json!({ "published": stored.status }),
                json!({ "published": publish }),
                stored.revision_id == *revision && stored.status != *publish,
            ),
            Err(Error::NotFound(_)) => (Value::Null, Value::Null, false),
            Err(error) => return Err(error),
        },
    })
}

/// Whether a role holding `now` still holds everything `revoke` would take and nothing of what
/// `grant` would give: what its record left.
pub(super) fn holds_since(
    now: &std::collections::BTreeSet<String>,
    grant: &[String],
    revoke: &[String],
) -> bool {
    revoke.iter().all(|permission| now.contains(permission))
        && !grant.iter().any(|permission| now.contains(permission))
}

/// Something else is there than what the record left.
pub(crate) fn changed_since() -> Error {
    Error::conflict(Text::from(msg!("kernel-undo-changed-since")).current())
}

/// What undoing record `id` would do, for a reader of the log. Nothing is decided by it: who may
/// make the change, and that nothing changed, is decided by the change ([`undo`]).
pub async fn look(ctx: &AppContext, reader: &Invoker, id: Uuid) -> Result<Undo> {
    require_now(ctx, reader.actor(), AUDIT_VIEW).await?;
    let record = audit_entry_for(ctx, reader.principal(), id).await?;
    let mut found = Undo {
        possible: false,
        problem: None,
        now: Value::Null,
        then: Value::Null,
        translations: Vec::new(),
        left: Vec::new(),
        how: None,
        record,
    };
    if found.record.redacted {
        found.problem = Some(msg!("kernel-undo-hidden").into());
        return Ok(found);
    }
    match how(&found.record) {
        Err(why) => found.problem = Some(why.into()),
        Ok(how) => {
            let (now, then, same) = compared(ctx, &how).await?;
            found.possible = true;
            found.now = now;
            found.then = then;
            if same {
                (found.translations, found.left) = translations(ctx, reader, &how).await?;
                found
                    .left
                    .extend(configuration::unrecorded(&found.record.summary));
            } else {
                found.problem = Some(msg!("kernel-undo-changed-since").into());
            }
            found.how = Some(how);
        }
    }
    Ok(found)
}

/// The languages of the overlays `names`, by code.
fn languages<'a>(names: impl Iterator<Item = &'a String>) -> Vec<String> {
    names
        .filter_map(|name| overlay_target(name))
        .map(|(key, _)| key.replace('_', "-"))
        .collect()
}

/// Of the translations undoing `how` puts back, the languages of those `reader` may, and why each
/// other one stays out.
async fn translations(
    ctx: &AppContext,
    reader: &Invoker,
    how: &How,
) -> Result<(Vec<String>, Vec<String>)> {
    let How::Document {
        name,
        value: Some(value),
        translations,
        ..
    } = how
    else {
        return Ok((Vec::new(), Vec::new()));
    };
    if translations.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let authority = super::authority_now(ctx, reader.actor()).await?;
    let mut after = ctx.config.list("").await?;
    after.insert(name.clone(), value.clone());
    let (kept, left) = configuration::restorable(ctx, &authority, translations, &after)?;
    Ok((languages(kept.keys()), left.into_values().collect()))
}

/// Item `id` as `invoker` would publish or unpublish it, at revision `revision`.
async fn publication(
    ctx: &AppContext,
    invoker: &Invoker,
    item: Uuid,
    revision: Uuid,
    publish: bool,
) -> Result<items::Save> {
    let stored = ctx.entities.get_raw(item).await?;
    let principal = invoker.principal();
    let subtype = items::visible_type(
        ctx,
        principal,
        stored.entity_type.as_str(),
        stored.subtype.as_str(),
    )
    .await?;
    let save = items::published_item(ctx, principal, &subtype, item, publish).await?;
    if save.expected != Some(revision) || save.changes.is_empty() {
        return Err(changed_since());
    }
    Ok(save)
}

/// Make the checks of undoing as `how` says, as `invoker`, and keep nothing.
pub(crate) async fn rehearse(ctx: &AppContext, invoker: &Invoker, how: &How) -> Result<()> {
    let actor = invoker.actor();
    require_step_up(actor)?;
    if let Some(scope) = how.scope() {
        return super::preview_import_in(ctx, actor, Documents::default(), &scope)
            .await
            .map(drop);
    }
    match how {
        How::Publication {
            item,
            revision,
            publish,
        } => publication(ctx, invoker, *item, *revision, *publish)
            .await
            .map(drop),
        _ => accounts::rehearse(ctx, actor, accounts::Change::Undo(how)).await,
    }
}

/// Undo a change of grants or of an account's status through its own function.
pub(super) async fn carry_out(ctx: &AppContext, actor: &Actor, how: &How) -> Result<()> {
    require_step_up(actor)?;
    match how {
        How::Grants {
            role,
            grant,
            revoke,
        } => super::change_grants_held(ctx, actor, role, grant, revoke, false, true)
            .await
            .map(drop),
        How::Status { id, from, to } => {
            super::change_user_status(ctx, actor, *id, *to, Some(*from))
                .await
                .map(drop)
        }
        How::Document { .. } | How::Publication { .. } => {
            Err(Error::internal("not a change of grants or of a status"))
        }
    }
}

/// Undo record `id` as `invoker`: what [`look`] says, through the function that makes the change.
pub async fn undo(ctx: &AppContext, invoker: &Invoker, id: Uuid) -> Result<Undo> {
    let actor = invoker.actor();
    require_step_up(actor)?;
    agents::refuse_agent(actor)?;
    if !corlith_tools::Invoker::person_present(invoker) {
        return Err(Error::access_denied(said(msg!(
            "kernel-undo-only-a-person"
        ))));
    }
    let mut found = look(ctx, invoker, id).await?;
    let how = found.change()?.clone();
    let undoing = Mutex::new(Some((id, found.record.action.clone())));
    let made: crate::boxed::Boxed<'_, Result<Option<BTreeMap<String, String>>>> = Box::pin(async {
        if let Some(scope) = how.scope() {
            // What stays out is decided again under the lock, and told as it was decided there.
            return super::import_config_in(ctx, actor, Documents::default(), false, &scope)
                .await
                .map(|summary| Some(summary.left));
        }
        match &how {
            How::Publication {
                item,
                revision,
                publish,
            } => {
                let save = publication(ctx, invoker, *item, *revision, *publish).await?;
                let log = format!("Undid audit record {id}");
                super::authoring(
                    actor,
                    invoker.principal(),
                    ctx.entity_access.update_moving_logged(
                        invoker.principal(),
                        *item,
                        *revision,
                        save.edit,
                        None,
                        &log,
                    ),
                )
                .await?;
                // The publication's own record follows its transaction; this one names what it
                // undid, as the revision's log does already.
                let lock = ctx.governance.lock_for_records().await?;
                if let Some((id, action)) = undone() {
                    let written = lock
                        .record(
                            actor,
                            actions::AUDIT_UNDO,
                            Target::of("audit", id.to_string()),
                            json!({ "undoes": id, "action": action }),
                        )
                        .await;
                    if let Err(error) = written {
                        return Err(lock.abandon(error).await);
                    }
                }
                lock.release().await?;
            }
            _ => carry_out(ctx, actor, &how).await?,
        }
        Ok(None)
    });
    if let Some(left) = UNDOING.scope(undoing, made).await? {
        if let How::Document { translations, .. } = &how {
            found.translations =
                languages(translations.keys().filter(|name| !left.contains_key(*name)));
        }
        found.left = left.into_values().collect();
        found
            .left
            .extend(configuration::unrecorded(&found.record.summary));
    }
    found.now = found.then.clone();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exploit: somebody changes the thing between the look and the undo. Each function compares
    /// under its own lock, whatever the look said.
    #[corlith_db::test]
    async fn the_comparison_is_made_again_under_the_lock(db: corlith_db::Db) {
        let app = crate::AppBuilder::testing(db)
            .build()
            .await
            .expect("builds");
        let ctx = app.context();
        let by = Actor::operator_unchecked();
        let bob = ctx
            .users
            .create(
                &corlith_auth::testing::authorized(),
                corlith_auth::NewUser::new("bob", "bob@example.com", "correct horse battery"),
            )
            .await
            .expect("bob");
        let grants = |grant: &[&str], revoke: &[&str]| How::Grants {
            role: "authenticated".to_owned(),
            grant: grant.iter().map(|id| (*id).to_owned()).collect(),
            revoke: revoke.iter().map(|id| (*id).to_owned()).collect(),
        };
        super::super::change_grants(
            ctx,
            &by,
            "authenticated",
            &["admin.access".to_owned()],
            &[],
            true,
        )
        .await
        .expect("granted");
        for stale in [
            grants(&["admin.access"], &[]),
            grants(&[], &["user.administer"]),
            How::Status {
                id: bob.id,
                from: UserStatus::Blocked,
                to: UserStatus::Active,
            },
        ] {
            let refused = carry_out(ctx, &by, &stale).await;
            assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
        }
        let stale = How::Document {
            name: "menu.main".to_owned(),
            expected: Some(json!({ "somebody": "else's" })),
            value: None,
            translations: BTreeMap::new(),
            record: (actions::MENU_DELETE, json!({})),
        };
        let scope = stale.scope().expect("a document");
        let refused =
            super::super::import_config_in(ctx, &by, Documents::default(), false, &scope).await;
        assert!(matches!(refused, Err(Error::Conflict(_))), "{refused:?}");
    }

    /// Every audit action says how it is undone or why it is not: a new one is decided here.
    #[test]
    fn every_action_says_how_it_is_undone() {
        let listed: Vec<&str> = WAYS.iter().map(|(action, _)| action.name()).collect();
        for action in actions::ALL {
            assert_eq!(
                listed.iter().filter(|name| **name == action.name()).count(),
                1,
                "say once in WAYS how `{}` is undone, or why it is not",
                action.name()
            );
        }
        assert_eq!(listed.len(), actions::ALL.len());
    }

    /// Nothing about a plugin is undone from the log, and no token may ask a person for it: what a
    /// plugin may do, what is kept of it and how it is set are decided on its own page, where all
    /// it asks for is confirmed.
    #[test]
    fn what_a_plugin_may_do_is_changed_on_its_own_page_alone() {
        let of_plugins: Vec<_> = WAYS
            .iter()
            .filter(|(action, _)| action.name().starts_with("plugin."))
            .collect();
        assert!(of_plugins.len() > 10);
        for (action, way) in of_plugins {
            assert!(matches!(way, Way::Never(_)), "{}", action.name());
        }
        for tool in super::super::approvals::ASKABLE {
            assert!(!tool.starts_with("plugin."), "{tool}");
        }
    }
}
