//! **The key/value store, read and changed by the operator** (`state …`, ARCHITECTURE "Tools"):
//! what the site's own code keeps there between requests, for a repair by hand.
//!
//! Much of what is kept there is not to be read or written by hand: keys the site signs and
//! seals with, a plugin's own data, the record that decides which files may be collected.
//! [`ENTRIES`] says of every namespace what it holds and which of its keys are [`Open`]; an entry
//! it does not call open is refused, a namespace it does not know too. A test reads the source of
//! every crate for what uses the store and fails when a namespace is missing here.
//!
//! [`Open`]: Access::Open

use corlith_core::{Error, Identifier, Result, Text};
use corlith_entity::KvStore;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::context::AppContext;
use crate::governance::{Actor, Target, actions};

/// Whether an entry may be read and written by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read and written by the operator.
    Open,
    /// Refused: it is a secret, or something is allowed or destroyed on the strength of it.
    Refused,
}

/// Which keys of a namespace an [`Entry`] speaks of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keys {
    Every,
    Named(&'static str),
    StartingWith(&'static str),
    /// One for each account, this and its id: gone with the account ([`forget_account`]).
    OfAccount(&'static str),
}

/// What one part of the store holds.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// The namespace, or its beginning when it ends in `_`.
    pub namespace: &'static str,
    pub keys: Keys,
    pub access: Access,
    pub holds: &'static str,
}

const fn refused(namespace: &'static str, holds: &'static str) -> Entry {
    Entry {
        namespace,
        keys: Keys::Every,
        access: Access::Refused,
        holds,
    }
}

const fn open(namespace: &'static str, keys: Keys, holds: &'static str) -> Entry {
    Entry {
        namespace,
        keys,
        access: Access::Open,
        holds,
    }
}

/// A key of the kernel's own namespace, refused.
const fn refused_key(keys: Keys, holds: &'static str) -> Entry {
    Entry {
        namespace: "kernel",
        keys,
        access: Access::Refused,
        holds,
    }
}

/// Every part of the store. Review owns this list.
pub const ENTRIES: &[Entry] = &[
    refused("auth", "the key two-step secrets are sealed with"),
    refused("api", "the key API tokens are digested with"),
    refused(
        "plugins",
        "the key plugins' secret settings are sealed with",
    ),
    refused(
        "listings",
        "the key listings' continuations are signed with",
    ),
    refused(
        "shared_preview",
        "the key links to an unpublished item are signed with",
    ),
    refused(
        "media",
        "the key addresses of files are signed with, and the records that decide which files may be collected or removed",
    ),
    refused(
        "plugin_",
        "one plugin's own data, which may hold what it was entrusted with",
    ),
    refused(
        "installations",
        "which installation of a plugin this is, which decides whether it gets what was kept for it",
    ),
    refused(
        "design_starters",
        "what designers kept to put in again, read by the rules for designs (the Page Designer's list)",
    ),
    // Refused to a hand, and gone with the account all the same.
    Entry {
        keys: Keys::OfAccount(""),
        ..refused(
            "design_prefs",
            "how an account likes the Page Designer, by its id",
        )
    },
    refused(
        "notifications_lost",
        "what a plugin could not be told, by its id, which administrators are warned of",
    ),
    // Each administrator's own choice, as the one about requests.
    Entry {
        keys: Keys::OfAccount("off:"),
        ..refused(
            "backup_notices",
            "that an administrator wants no mail about a failed backup, by their id",
        )
    },
    open(
        "language",
        Keys::OfAccount("admin:"),
        "the language an account chose for the administration, by its id",
    ),
    open(
        "approval_notices",
        Keys::OfAccount("told:"),
        "which of the requests that wait for a person an account was told of, by its id",
    ),
    // The account's own choice: refused to a hand, and gone with the account all the same.
    Entry {
        keys: Keys::OfAccount("off:"),
        ..refused(
            "approval_notices",
            "that an account wants no mail about requests that wait, by its id",
        )
    },
    open(
        "link_check",
        Keys::Named("after"),
        "the item the check of outside links goes on after",
    ),
    open(
        "paths",
        Keys::Named("regenerate"),
        "how far the last regeneration of addresses came",
    ),
    open(
        "search",
        Keys::Named("rebuild"),
        "how far the last rebuild of the search index came",
    ),
    open(
        "kernel",
        Keys::Named("reference_index"),
        "the version of the reference index that was built (without it, it is built again at the next start)",
    ),
    refused_key(
        Keys::Named(crate::maintenance::KEY),
        "maintenance mode, which decides who is let in (`corlith maintenance`)",
    ),
    refused_key(
        Keys::Named(crate::governance::agents::PAUSE_KEY),
        "the pause of every agent (`corlith agent resume-all`)",
    ),
    refused_key(
        Keys::Named(crate::governance::approvals::SWITCH_KEY),
        "whether API tokens may ask for what needs a person (`corlith approval enable`)",
    ),
    refused_key(
        Keys::Named(crate::preview::MARKER),
        "which preview this database is of: only one that says so is emptied with it (`corlith preview delete`), and no other site opens it (`corlith preview adopt`)",
    ),
    refused_key(
        Keys::Named(crate::governance::first_run::KEY),
        "which setup the site belongs to (`corlith setup`)",
    ),
    refused_key(
        Keys::Named(crate::deploy::KEY),
        "the last deploy, which decides whether another may begin (`corlith deploy status`)",
    ),
    refused_key(
        Keys::StartingWith(crate::deploy::STEP_PREFIX),
        "a one-time step that was done, which keeps it from running again (`corlith deploy mark`)",
    ),
];

/// Where the site keeps the keys it signs and seals with: a namespace, and the one key of it that
/// is such a key when it holds other things too.
pub(crate) const SITE_KEYS: &[(&str, Option<&str>)] = &[
    ("auth", None),
    ("api", None),
    ("plugins", None),
    ("listings", None),
    ("shared_preview", None),
    ("media", Some(crate::media::KEY_NAME)),
];

impl Entry {
    fn names(&self, namespace: &str) -> bool {
        if self.namespace.ends_with('_') {
            namespace.starts_with(self.namespace)
        } else {
            namespace == self.namespace
        }
    }

    fn covers(&self, key: &str) -> bool {
        match self.keys {
            Keys::Every => true,
            Keys::Named(name) => key == name,
            Keys::StartingWith(prefix) | Keys::OfAccount(prefix) => key.starts_with(prefix),
        }
    }
}

/// The entry that lets `key` of `namespace` be read and written by hand, or the refusal.
pub fn opened(namespace: &str, key: &str) -> Result<&'static Entry> {
    let mut held = None;
    for entry in ENTRIES.iter().filter(|entry| entry.names(namespace)) {
        if entry.covers(key) {
            if entry.access == Access::Open {
                return Ok(entry);
            }
            held = Some((entry, true));
        } else if held.is_none() {
            held = Some((entry, false));
        }
    }
    let why = match held {
        Some((entry, true)) => {
            format!(
                "`{namespace}` holds {}: it is not read or written by hand",
                entry.holds
            )
        }
        Some(_) => format!("`{namespace}` has no entry `{key}` that is read or written by hand"),
        None => format!("`{namespace}` is not a namespace this version keeps anything in"),
    };
    Err(Error::access_denied(Text::plain(why).current()))
}

/// The open keys of `namespace` that hold something, in order (at most the store's own limit).
pub async fn keys(ctx: &AppContext, namespace: &str) -> Result<Vec<String>> {
    let entries: Vec<&Entry> = ENTRIES
        .iter()
        .filter(|entry| entry.names(namespace) && entry.access == Access::Open)
        .collect();
    let Some(first) = entries.first() else {
        // The refusal of a namespace with nothing open.
        opened(namespace, "")?;
        return Ok(Vec::new());
    };
    let store = ctx.kv.namespace(Identifier::new(first.namespace)?);
    let mut found = store.keys("").await?;
    found.retain(|key| entries.iter().any(|entry| entry.covers(key)));
    Ok(found)
}

/// What `key` of `namespace` holds, if anything.
pub async fn get(ctx: &AppContext, namespace: &str, key: &str) -> Result<Option<Value>> {
    opened(namespace, key)?;
    ctx.kv.namespace(Identifier::new(namespace)?).get(key).await
}

/// Write `value` to (`None`: remove) `key` of `namespace`, as the operator alone, with its record
/// (which says which entry, never what it held). Whether that is a change is answered: a removal
/// of nothing, and the value that is there already, write and record nothing. No decision and no
/// cached page rests on an entry that is [`Open`](Access::Open), so none is forgotten.
pub async fn put(
    ctx: &AppContext,
    actor: &Actor,
    namespace: &str,
    key: &str,
    value: Option<&Value>,
) -> Result<bool> {
    if !actor.is_operator() {
        return Err(Error::access_denied(
            "only the site's operator changes what the site keeps for itself",
        ));
    }
    opened(namespace, key)?;
    let lock = ctx.governance.lock_for_records().await?;
    let written = async {
        let store = lock.kv(&ctx.kv).namespace(Identifier::new(namespace)?);
        let (action, changed) = match value {
            Some(value) => {
                let changed = store.get(key).await?.as_ref() != Some(value);
                if changed {
                    store.set(key, value).await?;
                }
                (actions::STATE_SET, changed)
            }
            None => (actions::STATE_DELETE, store.delete(key).await?),
        };
        if changed {
            lock.record(
                actor,
                action,
                Target::of("state", format!("{namespace}/{key}")),
                json!({}),
            )
            .await?;
        }
        Ok(changed)
    }
    .await;
    match written {
        Ok(changed) => {
            lock.release().await?;
            Ok(changed)
        }
        Err(error) => Err(lock.abandon(error).await),
    }
}

/// Forget what is kept beside `account`, which is deleted or whose person is erased.
pub(crate) async fn forget_account(kv: &KvStore, account: Uuid) -> Result<()> {
    for entry in ENTRIES {
        if let Keys::OfAccount(prefix) = entry.keys {
            let store = kv.namespace(Identifier::new(entry.namespace)?);
            store
                .delete(&format!("{prefix}{}", account.hyphenated()))
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{Access, ENTRIES, Keys, opened};

    /// Every place outside the tests that takes a namespace of the store: the file, how many
    /// times it does, and the namespaces it may be. Whoever adds one says here which, and what it
    /// holds in [`ENTRIES`].
    const USERS: &[(&str, usize, &[&str])] = &[
        ("corlith-admin/src/plugins.rs", 1, &["plugin_acme"]),
        ("corlith-kernel/src/app.rs", 1, &["kernel"]),
        (
            "corlith-kernel/src/backup/schedule.rs",
            1,
            &["backup_notices"],
        ),
        ("corlith-kernel/src/deploy.rs", 1, &["kernel"]),
        ("corlith-kernel/src/design/prefs.rs", 2, &["design_prefs"]),
        (
            "corlith-kernel/src/design/starters.rs",
            1,
            &["design_starters"],
        ),
        ("corlith-kernel/src/file_uses.rs", 7, &["media"]),
        // The entry that pauses every agent, read for each request of one.
        ("corlith-kernel/src/governance/agents.rs", 1, &["kernel"]),
        // Who was told of which requests: not whether tokens may ask.
        (
            "corlith-kernel/src/governance/approval_notices.rs",
            1,
            &["approval_notices"],
        ),
        // Whether tokens may ask, read for each request and written by its switch.
        ("corlith-kernel/src/governance/approvals.rs", 1, &["kernel"]),
        ("corlith-kernel/src/governance/first_run.rs", 3, &["kernel"]),
        // The site's keys: `site_key`, `reset_site_key` and `forget_site_keys`.
        (
            "corlith-kernel/src/governance/mod.rs",
            4,
            &[
                "auth",
                "api",
                "plugins",
                "listings",
                "shared_preview",
                "media",
            ],
        ),
        (
            "corlith-kernel/src/governance/operations.rs",
            1,
            &["kernel"],
        ),
        ("corlith-kernel/src/host.rs", 1, &["plugin_acme"]),
        ("corlith-kernel/src/language/resolve.rs", 2, &["language"]),
        ("corlith-kernel/src/maintenance.rs", 1, &["kernel"]),
        ("corlith-kernel/src/media.rs", 5, &["media"]),
        ("corlith-kernel/src/paths/changes.rs", 3, &["paths"]),
        (
            "corlith-kernel/src/plugin_kept.rs",
            4,
            &["notifications_lost", "installations"],
        ),
        (
            "corlith-kernel/src/plugin_outside/links.rs",
            1,
            &["link_check"],
        ),
        ("corlith-kernel/src/plugin_personal.rs", 1, &["plugin_acme"]),
        ("corlith-kernel/src/plugin_secrets.rs", 1, &["plugins"]),
        // The mark of a preview's database, also asked of one no site is opened on.
        ("corlith-kernel/src/preview/mod.rs", 1, &["kernel"]),
        ("corlith-kernel/src/search.rs", 2, &["search"]),
        // This module, held to the list.
        ("corlith-kernel/src/state.rs", 4, &[]),
    ];

    fn sources(dir: &Path, into: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("a directory of sources") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, into);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                into.push(path);
            }
        }
    }

    /// The code before a file's own tests.
    fn code_of(text: &str) -> &str {
        text.split("\n#[cfg(test)]\nmod tests {")
            .next()
            .unwrap_or_default()
    }

    #[test]
    fn every_use_of_the_store_is_listed() {
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the crates' directory");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(crates).expect("the crates") {
            let source = entry.expect("a crate").path().join("src");
            if source.is_dir() {
                sources(&source, &mut files);
            }
        }
        let mut found = Vec::new();
        for file in files {
            let name = file
                .strip_prefix(crates)
                .expect("below the crates")
                .to_string_lossy()
                .replace('\\', "/");
            let text = std::fs::read_to_string(&file).expect("a source file");
            // The store itself is not a user of it.
            let code = code_of(&text);
            if name == "corlith-entity/src/kv.rs"
                || !["KvStore", "kv.", ".kv\n", "kv)"]
                    .iter()
                    .any(|used| code.contains(used))
            {
                continue;
            }
            // `self.namespace(plugin)` is a host's own handle, made by its one `kv.namespace`.
            let uses = code.matches(".namespace(").count()
                - code.matches("self.namespace(").count()
                - code.matches(" .namespace(plugin)?").count();
            if uses > 0 {
                found.push((name, uses));
            }
        }
        found.sort();
        let listed: Vec<(String, usize)> = USERS
            .iter()
            .map(|(file, uses, _)| ((*file).to_owned(), *uses))
            .collect();
        assert_eq!(
            found, listed,
            "say in USERS which namespaces a new use of the key/value store takes, and in \
             ENTRIES what they hold and whether they are read by hand"
        );
        for (file, _, namespaces) in USERS {
            for namespace in *namespaces {
                assert!(
                    ENTRIES.iter().any(|entry| entry.names(namespace)),
                    "{file}: `{namespace}` is not in ENTRIES"
                );
            }
        }
        for entry in ENTRIES {
            assert!(
                USERS.iter().any(|(_, _, namespaces)| namespaces
                    .iter()
                    .any(|namespace| entry.names(namespace))),
                "nothing uses `{}`",
                entry.namespace
            );
        }
    }

    /// Whether `code` writes the id of an account into a text, as a key of one account is made.
    fn makes_a_key_of_an_account(code: &str) -> bool {
        let part_of_a_name = |c: char| c.is_alphanumeric() || c == '_';
        ["account", "account_id", "user", "user_id", "user_id()"]
            .iter()
            .any(|id| {
                ["hyphenated()", "simple()", "to_string()"]
                    .iter()
                    .any(|form| {
                        let made = format!("{id}.{form}");
                        code.match_indices(&made)
                            .any(|(at, _)| !code[..at].ends_with(part_of_a_name))
                    })
                    || code.contains(&format!("{{{id}}}"))
            })
    }

    /// What is kept for one account is told apart, so that it goes with the account
    /// ([`super::forget_account`]): by how the code makes the key, whatever the entry's words are
    /// and whether it is read by hand or not.
    #[test]
    fn an_entry_whose_key_is_made_of_an_account_goes_with_it() {
        // Names an account in the audit log; the keys it keeps are the site's own.
        const NO_KEY: &str = "corlith-kernel/src/governance/mod.rs";
        let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the crates' directory");
        let mut of_accounts = Vec::new();
        for (file, _, namespaces) in USERS {
            if namespaces.is_empty() || *file == NO_KEY {
                continue;
            }
            let text = std::fs::read_to_string(crates.join(file)).expect("a source file");
            let marked = ENTRIES.iter().any(|entry| {
                matches!(entry.keys, Keys::OfAccount(_))
                    && namespaces.iter().any(|namespace| entry.names(namespace))
            });
            assert_eq!(
                makes_a_key_of_an_account(code_of(&text)),
                marked,
                "{file}: what is kept by the id of an account is `Keys::OfAccount` in ENTRIES"
            );
            if marked {
                of_accounts.extend_from_slice(namespaces);
            }
        }
        assert_eq!(
            of_accounts,
            [
                "backup_notices",
                "design_prefs",
                "approval_notices",
                "language"
            ]
        );
    }

    #[test]
    fn what_carries_authority_or_a_secret_is_refused() {
        for (namespace, key) in [
            ("auth", "two_step_key"),
            ("api", "token_key"),
            ("plugins", "secrets_key"),
            ("listings", "continuation_key"),
            ("shared_preview", "key"),
            ("media", "url_signing_key"),
            ("media", "file_uses_recorded"),
            ("plugin_acme", "anything"),
            ("design_prefs", "019b0000-0000-7000-8000-000000000000"),
            (
                "approval_notices",
                "off:019b0000-0000-7000-8000-000000000000",
            ),
            ("backup_notices", "off:019b0000-0000-7000-8000-000000000000"),
            ("nowhere", "anything"),
            ("kernel", "maintenance"),
            ("kernel", "deploy"),
            ("kernel", "setup"),
            ("kernel", "approvals"),
            ("kernel", "upgrade_step:media.record_file_uses_5"),
            ("kernel", "other"),
            ("language", "other"),
            ("search", "rebuild_all"),
        ] {
            assert!(opened(namespace, key).is_err(), "{namespace}/{key}");
        }
        for (namespace, key) in [("search", "rebuild"), ("language", "admin:x")] {
            assert!(opened(namespace, key).is_ok(), "{namespace}/{key}");
        }
        for entry in ENTRIES {
            assert!(
                entry.access == Access::Refused || entry.keys != Keys::Every,
                "{}: what is open is named key by key",
                entry.namespace
            );
        }
    }
}
