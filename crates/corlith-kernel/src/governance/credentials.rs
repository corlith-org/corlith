//! Whether what somebody did something with still stands, for what goes on after it in their name
//! ([`crate::editorial::share`]): the session or the API token of an account.
//!
//! There is one rule, [`holders`], and it is the one that lets a request in: a session by the
//! credential epoch it was signed in under and by nobody having ended that one session, a token by
//! [`token_stands_for`], which decides for a request of the web API too. So what is ended for
//! requests is ended here at the same moment. It reads any number of credentials with the same few
//! statements.
//!
//! What a change under the gate may have taken from whom is [`Concerned`]: every recorded action
//! that takes something away is in [`TAKES`], with whom it is about ([`Subject`]).

use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use corlith_auth::{AccessService, Principal};
use corlith_core::{PermissionRegistry, Result};
use corlith_db::Db;
use corlith_entity::KvStore;
use corlith_http::session;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{AuditAction, actions, agents, api_tokens};
use crate::api::{Caller, token_stands_for};

/// Credentials read together: a bound on the values of one statement.
const TOGETHER: usize = 500;

/// What an account acted with.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Credential {
    pub(crate) account: Uuid,
    /// The account's credential epoch then: a new password, or signing out everywhere, moves it on.
    pub(crate) epoch: i64,
    /// The API token, if it was one: the account's own, or an agent's.
    pub(crate) token: Option<Uuid>,
    /// The key the session is stored under, if it was one (never what the browser holds).
    pub(crate) session: Option<String>,
}

/// Whom or what a change is about, as far as somebody may act with it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Subject {
    Account(Uuid),
    Token(Uuid),
    Agent(Uuid),
    EveryAgent,
    /// One session, by the key it is stored under.
    Session(String),
}

/// Whose credentials an action may have ended or made less.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    /// Of those its record is about ([`super::Target::about`]).
    Named,
    /// Anybody's.
    Everybody,
}

/// The recorded actions that may take from somebody what they act with, or a permission. Every
/// other one is in the list of this module's test, which fails for an action that is in neither.
const TAKES: &[(AuditAction, Whose)] = &[
    (actions::USER_UPDATE, Whose::Named),
    (actions::USER_STATUS, Whose::Named),
    (actions::USER_PASSWORD, Whose::Named),
    (actions::USER_PASSWORD_RESET, Whose::Named),
    (actions::USER_VERIFY_EMAIL, Whose::Named),
    (actions::USER_ADDRESS, Whose::Named),
    (actions::USER_DELETE, Whose::Named),
    (actions::USER_ROLE_END, Whose::Named),
    (actions::USER_SESSIONS_END, Whose::Named),
    (actions::TWO_STEP_ENROL, Whose::Named),
    (actions::TWO_STEP_RECOVERY_CODES, Whose::Named),
    (actions::TWO_STEP_REMOVE, Whose::Named),
    (actions::TWO_STEP_RESET, Whose::Named),
    (actions::API_TOKEN_REVOKE, Whose::Named),
    (actions::AGENT_PAUSE, Whose::Named),
    (actions::AGENT_DELETE, Whose::Named),
    (actions::AGENT_PAUSE_ALL, Whose::Named),
    (actions::ROLE_UPDATE, Whose::Everybody),
    (actions::ROLE_DELETE, Whose::Everybody),
    (actions::ROLE_GRANTS, Whose::Everybody),
    (actions::ROLE_GRANTS_FORBIDDEN, Whose::Everybody),
    (actions::ROLE_GRANTS_MOVE, Whose::Everybody),
    (actions::ROLE_GRANTS_RETIRE, Whose::Everybody),
    (actions::ROLE_TWO_STEP, Whose::Everybody),
    (actions::CONFIG_IMPORT, Whose::Everybody),
    // Every API token, or every authenticator with the sessions of whoever had one.
    (actions::SITE_KEY_RESET, Whose::Everybody),
];

/// Whose credentials a change may have ended or made less.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Concerned {
    pub(crate) everybody: bool,
    pub(crate) subjects: BTreeSet<Subject>,
}

impl Concerned {
    /// Nobody's.
    pub(crate) fn is_empty(&self) -> bool {
        !self.everybody && self.subjects.is_empty()
    }

    /// `action` was recorded, about `about`. One that names nobody it should name is about
    /// everybody.
    pub(super) fn recorded(&mut self, action: AuditAction, about: &[Subject]) {
        match TAKES.iter().find(|(takes, _)| *takes == action) {
            None => {}
            Some((_, Whose::Named)) if !about.is_empty() => {
                self.subjects.extend(about.iter().cloned());
            }
            Some(_) => self.everybody = true,
        }
    }

    /// The sessions that were ended, by the keys they were stored under.
    pub(crate) fn sessions(&self) -> impl Iterator<Item = &String> {
        self.subjects.iter().filter_map(|subject| match subject {
            Subject::Session(key) => Some(key),
            _ => None,
        })
    }
}

/// Whom token `id` stands for as things are in `db`, when nobody presents it: `None` once a
/// request with it would be refused, since it was revoked, ran out, was made under other
/// credentials, or its agent is paused or gone.
pub(crate) async fn token(
    db: &Db,
    access: &AccessService,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    id: Uuid,
) -> Result<Option<Caller>> {
    let Some(found) = api_tokens::living(db, id, Utc::now()).await? else {
        return Ok(None);
    };
    let Some(caller) = crate::api::token_caller(permissions, db, access, found, None).await? else {
        return Ok(None);
    };
    if let Some(agent) = &caller.agent
        && agents::stopped(kv, db, agent).await?.is_some()
    {
        return Ok(None);
    }
    Ok(Some(caller))
}

/// The account of `credential`, if it still stands ([`holders`]).
pub(crate) async fn holder(
    db: &Db,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    credential: Credential,
    permission: &str,
) -> Result<Option<Principal>> {
    let one = BTreeSet::from([credential]);
    let found = holders(db, permissions, kv, &one, permission).await?;
    Ok(found.into_values().next())
}

/// The accounts of those of `credentials` that still stand in `db` and give `permission`: the
/// account is active, under the same epoch, and holds the permission; nobody ended the session;
/// and the token it acted with stands and holds the permission too. The principal is the whole
/// account's, not narrowed to the token.
pub(crate) async fn holders(
    db: &Db,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    credentials: &BTreeSet<Credential>,
    permission: &str,
) -> Result<BTreeMap<Credential, Principal>> {
    let mut standing = BTreeMap::new();
    let credentials: Vec<&Credential> = credentials.iter().collect();
    for together in credentials.chunks(TOGETHER) {
        holders_among(db, permissions, kv, together, permission, &mut standing).await?;
    }
    Ok(standing)
}

async fn holders_among(
    db: &Db,
    permissions: &PermissionRegistry,
    kv: &KvStore,
    credentials: &[&Credential],
    permission: &str,
    standing: &mut BTreeMap<Credential, Principal>,
) -> Result<()> {
    let named: BTreeSet<Uuid> = credentials.iter().map(|one| one.account).collect();
    let named: Vec<Uuid> = named.into_iter().collect();
    let accounts = AccessService::new(db.clone()).principals(&named).await?;
    // What is over for its account is not looked at any further.
    let held: Vec<(&Credential, &Principal)> = credentials
        .iter()
        .filter_map(|one| {
            let (account, epoch) = accounts.get(&one.account)?;
            (*epoch == one.epoch && account.can(permission)).then_some((*one, account))
        })
        .collect();
    let sessions: Vec<&str> = held
        .iter()
        .filter_map(|(one, _)| one.session.as_deref())
        .collect();
    let ended = session::ended_among(db, &sessions).await?;
    let tokens: BTreeSet<Uuid> = held.iter().filter_map(|(one, _)| one.token).collect();
    let tokens: Vec<Uuid> = tokens.into_iter().collect();
    let tokens = api_tokens::living_among(db, &tokens, Utc::now()).await?;
    let agents: BTreeSet<Uuid> = tokens.values().filter_map(|token| token.agent).collect();
    let agents: Vec<Uuid> = agents.into_iter().collect();
    let all_paused = !agents.is_empty() && agents::all_paused_in(kv, db).await?;
    let agents = agents::standing_among(db, &agents).await?;
    for (one, account) in held {
        if one.session.as_ref().is_some_and(|key| ended.contains(key)) {
            continue;
        }
        if let Some(id) = one.token {
            // Of this account, under the credentials it has now: the epoch is the account's.
            let Some(found) = tokens
                .get(&id)
                .filter(|token| token.owner == one.account && token.credential_epoch == one.epoch)
            else {
                continue;
            };
            let agent = found.agent.and_then(|agent| {
                let (owner, agent) = agents.get(&agent)?;
                (*owner == found.owner).then(|| agent.clone())
            });
            if agent
                .as_ref()
                .is_some_and(|agent| all_paused || agent.is_paused())
            {
                continue;
            }
            let caller = token_stands_for(permissions, account, agent, found.clone(), None);
            if !caller.is_some_and(|caller| caller.principal.can(permission)) {
                continue;
            }
        }
        standing.insert(one.clone(), account.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recorded actions after which everybody acts with what they had, and may do with it what
    /// they might: they give something, are about something else, or have another record beside
    /// them that says what was taken.
    const LEAVES: &[AuditAction] = &[
        actions::USER_CREATE,
        actions::USER_ROLE_LEND,
        actions::USER_VERIFICATION_LINK,
        actions::USER_RESET_LINK,
        actions::USER_ADDRESS_LINK,
        actions::USER_SIGN_IN_LINK,
        actions::USER_SIGN_IN_LINK_USED,
        actions::USER_SELF_SERVICE_SUMMARY,
        actions::USER_SIGN_UP,
        actions::USER_SIGN_UPS_PRUNED,
        actions::USER_RESEND_VERIFICATION,
        actions::USER_CARD,
        actions::TWO_STEP_BEGIN,
        actions::TWO_STEP_CANCEL,
        actions::TWO_STEP_RECOVERY_CODE_USED,
        actions::TWO_STEP_ENROLMENT_CODE,
        actions::TWO_STEP_FAILED,
        actions::API_TOKEN_CREATE,
        actions::AGENT_CREATE,
        actions::AGENT_BUDGETS,
        actions::AGENT_RESUME,
        actions::AGENT_RESUME_ALL,
        actions::AGENT_BUDGET_EXHAUSTED,
        actions::APPROVAL_ASK,
        actions::APPROVAL_APPROVE,
        actions::APPROVAL_REFUSE,
        actions::APPROVAL_OUTCOME,
        actions::APPROVAL_END,
        actions::APPROVAL_ENABLE,
        actions::APPROVAL_DISABLE,
        actions::ASSISTANT_RUN,
        actions::ASSISTANT_OUTCOME,
        actions::AUDIT_UNDO,
        actions::ROLE_CREATE,
        actions::SITE_SETUP,
        actions::FILE_USES_MARK,
        actions::MAINTENANCE_SET,
        actions::DEPLOY_RUN,
        actions::DEPLOY_STEP,
        actions::CONFIG_TRANSLATION_UPDATE,
        actions::INTERFACE_OVERRIDES_UPDATE,
        actions::LANGUAGE_SETTINGS_UPDATE,
        actions::CARD_SETTINGS_UPDATE,
        actions::EDITORIAL_SETTINGS_UPDATE,
        actions::SEARCH_SETTINGS_UPDATE,
        actions::SEARCH_REBUILD,
        actions::TEXT_FORMAT_UPDATE,
        actions::TEXT_FORMAT_INSTALL,
        actions::THEME_ACTIVATE,
        actions::THEME_SETTINGS_UPDATE,
        actions::DESIGN_SITE_UPDATE,
        actions::THEME_PLACEMENTS_UPDATE,
        actions::PLACEMENTS_TRANSLATION_UPDATE,
        actions::LISTING_UPDATE,
        actions::LISTING_DELETE,
        actions::SUBTYPE_CREATE,
        actions::SUBTYPE_UPDATE,
        actions::SUBTYPE_DELETE,
        actions::SUBTYPE_RENAME,
        actions::PRESENTATION_UPDATE,
        actions::ENTRY_FORM_UPDATE,
        actions::PRESENTATION_RESET,
        actions::ENTRY_FORM_RESET,
        actions::STAGE_SET_UPDATE,
        actions::STAGE_SET_DELETE,
        actions::CONTENT_STAGE_MOVE,
        actions::CONTENT_SCHEDULE_SET,
        actions::CONTENT_PREVIEW_LINK,
        actions::CONTENT_SCHEDULE_CANCEL,
        actions::CONTENT_SCHEDULE_RUN,
        actions::CONTENT_SCHEDULE_SKIP,
        actions::CONTENT_DELETE,
        actions::CONTENT_REVISIONS_TRIM,
        actions::CONTENT_PUBLISH,
        actions::CONTENT_UNPUBLISH,
        actions::CONTENT_HEADS,
        actions::CONTENT_KEY_RELEASE,
        actions::CONTENT_IMPORT,
        actions::CONTENT_EXPORT,
        actions::PREVIEW_PROMOTE,
        actions::PREVIEW_ADOPT,
        actions::IMPORT_RUN,
        actions::IMPORT_ROLLBACK,
        actions::CONTENT_RECORD_INVALID,
        actions::PLUGIN_INSTALL,
        actions::PLUGIN_STAGE,
        actions::PLUGIN_INSTALL_REFUSED,
        actions::PLUGIN_CATALOGUE,
        actions::PLUGIN_ENABLE,
        actions::PLUGIN_APPROVE,
        actions::PLUGIN_REJECT,
        actions::PLUGIN_DISABLE,
        actions::PLUGIN_UNINSTALL,
        actions::PLUGIN_RECOVER,
        actions::PLUGIN_ACTIVATE,
        actions::PLUGIN_ROLLBACK,
        actions::PLUGIN_SETTINGS,
        actions::PLUGIN_KEY_REVOKED,
        actions::PLUGIN_PROBATION_FAILED,
        actions::PLUGIN_PROMOTE_SOAKED,
        actions::PLUGIN_UNAUTHENTICATED_LEDGER,
        actions::PLUGIN_ADOPT_LEDGER_KEY,
        actions::JOB_RETRY,
        actions::JOB_CANCEL,
        actions::JOB_PURGE,
        actions::JOB_RUN_DUE,
        actions::JOB_QUEUE_PAUSE,
        actions::JOB_QUEUE_RESUME,
        actions::CACHE_CLEAR,
        actions::CACHE_INVALIDATE,
        actions::CACHE_WARM,
        actions::STATE_SET,
        actions::STATE_DELETE,
        actions::MAIL_SUPPRESS,
        actions::MAIL_UNSUPPRESS,
        actions::MAIL_TEST,
        actions::MAIL_SENDER_ADD,
        actions::MAIL_SENDER_CONFIRM,
        actions::MAIL_SENDER_REMOVE,
        actions::MEDIA_UPLOAD,
        actions::MEDIA_RENDITIONS_FLUSH,
        actions::MEDIA_RENDITIONS_BUILD,
        actions::FAILURE_DETAIL,
        actions::MEDIA_DELETE,
        actions::PERSONAL_EXPORT,
        actions::PERSONAL_ERASE,
        actions::BACKUP_CREATE,
        actions::BACKUP_START,
        actions::BACKUP_SANITISE,
        actions::BACKUP_RESTORE,
        actions::MEDIA_PURGE,
        actions::MEDIA_FILMS_UPDATE,
        actions::MEDIA_RENDITIONS_UPDATE,
        actions::ALIAS_UPDATE,
        actions::ALIAS_DELETE,
        actions::ALIAS_REGENERATE,
        actions::ALIAS_FOLLOW,
        actions::ALIAS_EVICT,
        actions::PATTERN_UPDATE,
        actions::PATHS_SETTINGS_UPDATE,
        actions::REDIRECT_CREATE,
        actions::REDIRECT_UPDATE,
        actions::REDIRECT_DELETE,
        actions::REDIRECT_PRUNE,
        actions::MENU_CREATE,
        actions::MENU_UPDATE,
        actions::MENU_DELETE,
        actions::MENU_INSTALL,
        actions::MENU_TRANSLATION_UPDATE,
        actions::CONFIG_TRANSLATION_UNCLASSIFIED,
    ];

    /// Every action says whether it takes something away: a new one is added to one of the lists
    /// deliberately, never by default.
    #[test]
    fn every_recorded_action_says_whether_it_takes_something_away() {
        for action in actions::ALL {
            let takes = TAKES.iter().filter(|(takes, _)| takes == action).count();
            let leaves = LEAVES.iter().filter(|leaves| *leaves == action).count();
            assert_eq!(
                takes + leaves,
                1,
                "{} belongs in TAKES or in LEAVES, and in one of them once",
                action.name()
            );
        }
    }

    #[test]
    fn a_change_concerns_whom_it_names_and_otherwise_everybody() {
        let ann = Subject::Account(Uuid::from_u128(1));
        let mut concerned = Concerned::default();
        concerned.recorded(actions::USER_CREATE, std::slice::from_ref(&ann));
        concerned.recorded(actions::CONTENT_PREVIEW_LINK, &[]);
        assert!(concerned.is_empty());
        concerned.recorded(actions::USER_STATUS, std::slice::from_ref(&ann));
        assert!(!concerned.everybody);
        assert_eq!(concerned.subjects, BTreeSet::from([ann]));
        // A record that should name somebody and does not.
        concerned.recorded(actions::USER_STATUS, &[]);
        assert!(concerned.everybody);
        let mut concerned = Concerned::default();
        concerned.recorded(actions::ROLE_GRANTS, &[]);
        assert!(concerned.everybody);
    }
}
