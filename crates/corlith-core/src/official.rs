//! **The public keys that come with Corlith**: the only place they are written.
//!
//! With `CORLITH_RELEASE=1` in the environment of the compiler, as every release is built
//! (`docs/guide/running-a-catalogue.md`), this file does not compile while a list is empty.
//! `cargo xtask release-keys` says the same without building. Test keys never go here: tests
//! name theirs in the settings.

/// Where the official catalogue is.
pub const CATALOGUE_ADDRESS: &str = "https://corlith.org/downloads/plugins/index.json";

/// The working keys of the official catalogue (hex ed25519): they sign its lists.
pub const CATALOGUE_KEYS: &[&str] =
    &["834db93d5acf440b6a13a4a590353a5451691b7f3ead49224263cdfd493f00fc"];

/// The number of the reserve's statement that names [`CATALOGUE_KEYS`]
/// (`corlith_plugin::catalogue::trust::Charter`); 0 while it has made none. A release after a
/// change of keys takes both from the published list.
pub const CATALOGUE_CHARTER: u64 = 0;

/// The reserve of the official catalogue (hex ed25519), kept elsewhere. It signs no list: it only
/// says which working keys count, to replace a lost or stolen one.
pub const CATALOGUE_RESERVE: &[&str] =
    &["e856228b8874044bd3dd297c2ae9aceabe71e8b3fc3bf8c8eef3a7bfe217c4be"];

/// The keys that sign the official packages (hex ed25519). Each counts like an entry in
/// `plugins.trusted_keys`, unless `plugins.trust_official_publisher` is false. While a key is
/// being replaced the old and the new one stand here side by side. Never a catalogue key.
pub const PUBLISHER_KEYS: &[&str] =
    &["326eff9075aedbafa56593c0f6c0785a08b87109843596216ea22bb35e7c4000"];

/// The keys above as part of the settings of plugins. No settings file or variable reaches them:
/// a site leaves them out with `plugins.trust_official_publisher` or by naming keys of its own.
/// Tests put keys of their own here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficialKeys {
    pub working: Vec<String>,
    pub charter: u64,
    pub reserve: Vec<String>,
    pub publisher_keys: Vec<String>,
}

impl Default for OfficialKeys {
    fn default() -> Self {
        let owned = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
        Self {
            working: owned(CATALOGUE_KEYS),
            charter: CATALOGUE_CHARTER,
            reserve: owned(CATALOGUE_RESERVE),
            publisher_keys: owned(PUBLISHER_KEYS),
        }
    }
}

/// Why a release cannot be built with these keys (`None`: it can).
pub const fn missing(
    working: &[&str],
    reserve: &[&str],
    publisher: &[&str],
) -> Option<&'static str> {
    if working.is_empty() {
        return Some("corlith-core/src/official.rs: CATALOGUE_KEYS is empty");
    }
    if reserve.is_empty() {
        return Some("corlith-core/src/official.rs: CATALOGUE_RESERVE is empty");
    }
    if publisher.is_empty() {
        return Some("corlith-core/src/official.rs: PUBLISHER_KEYS is empty");
    }
    let all = [working, reserve, publisher];
    let mut list = 0;
    while list < all.len() {
        let mut one = 0;
        while one < all[list].len() {
            if !is_key(all[list][one]) {
                return Some(
                    "corlith-core/src/official.rs: a key is not 64 hex digits in lower case",
                );
            }
            if times(&all, all[list][one]) != 1 {
                return Some("corlith-core/src/official.rs: a key stands there twice");
            }
            one += 1;
        }
        list += 1;
    }
    None
}

const fn is_key(key: &str) -> bool {
    let key = key.as_bytes();
    let mut at = 0;
    while at < key.len() {
        if !matches!(key[at], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        at += 1;
    }
    key.len() == 64
}

const fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut at = 0;
    while at < a.len() && at < b.len() {
        if a[at] != b[at] {
            return false;
        }
        at += 1;
    }
    a.len() == b.len()
}

const fn times(all: &[&[&str]; 3], key: &str) -> usize {
    let (mut found, mut list) = (0, 0);
    while list < all.len() {
        let mut one = 0;
        while one < all[list].len() {
            if same(all[list][one], key) {
                found += 1;
            }
            one += 1;
        }
        list += 1;
    }
    found
}

/// Set and not empty: this build is a release.
const RELEASE: bool = match option_env!("CORLITH_RELEASE") {
    Some(value) => !value.is_empty(),
    None => false,
};

const _: () = {
    if RELEASE && let Some(why) = missing(CATALOGUE_KEYS, CATALOGUE_RESERVE, PUBLISHER_KEYS) {
        panic!("{}", why);
    }
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_needs_one_of_each_and_each_has_one_power() {
        let (a, b, c) = ("a1".repeat(32), "b2".repeat(32), "c3".repeat(32));
        let (a, b, c) = ([a.as_str()], [b.as_str()], [c.as_str()]);
        assert_eq!(missing(&a, &b, &c), None);
        let says = |why: Option<&str>, what: &str| why.is_some_and(|why| why.contains(what));
        assert!(says(missing(&[], &b, &c), "CATALOGUE_KEYS"));
        assert!(says(missing(&a, &[], &c), "CATALOGUE_RESERVE"));
        assert!(says(missing(&a, &b, &[]), "PUBLISHER_KEYS"));
        assert!(says(missing(&a, &b, &a), "twice"));
        assert!(says(missing(&a, &a, &c), "twice"));
        assert!(says(missing(&["a"], &b, &c), "64 hex digits"));
        let upper = "A1".repeat(32);
        assert!(says(missing(&[&upper], &b, &c), "lower case"));
    }

    /// What is filled in is right also in a build that is no release.
    #[test]
    fn the_keys_are_all_missing_or_all_right() {
        let none =
            CATALOGUE_KEYS.is_empty() && CATALOGUE_RESERVE.is_empty() && PUBLISHER_KEYS.is_empty();
        assert!(none || missing(CATALOGUE_KEYS, CATALOGUE_RESERVE, PUBLISHER_KEYS).is_none());
    }
}
