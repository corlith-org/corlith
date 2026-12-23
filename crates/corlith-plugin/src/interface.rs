//! Supported versions of the plugin interface (`wit/plugin.wit`) and the `api_version` gate.
//!
//! The contract is in `docs/plugins/interface-stability.md`. In short: the WIT package is
//! versioned (`corlith:plugin@MAJOR.MINOR.PATCH`; while the major is 0 the minor acts as
//! the major), a manifest's `api_version` names the version its component was built
//! against, the host runs the current and the previous versions side by side, and the
//! previous ones are deprecated and logged as such until they are removed.

use std::fmt;

use serde::Serialize;

/// One supported interface version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum InterfaceVersion {
    /// `corlith:plugin@0.1.0`, frozen in `wit/frozen/plugin@0.1.0.wit`. Deprecated.
    V0_1,
    /// `corlith:plugin@0.2.0`, frozen in `wit/frozen/plugin@0.2.0.wit`. Deprecated.
    V0_2,
    /// `corlith:plugin@0.3.0`, `wit/plugin.wit`. Current.
    V0_3,
}

impl InterfaceVersion {
    /// What new plugins target.
    pub const CURRENT: Self = Self::V0_3;
    /// Every version this host runs, newest first.
    pub const SUPPORTED: &'static [Self] = &[Self::V0_3, Self::V0_2, Self::V0_1];

    /// The `api_version` string a manifest uses for this version (`"0.3"`).
    pub fn api_version(self) -> &'static str {
        match self {
            Self::V0_1 => "0.1",
            Self::V0_2 => "0.2",
            Self::V0_3 => "0.3",
        }
    }

    /// The WIT package a component built against this version imports.
    pub fn wit_package(self) -> &'static str {
        match self {
            Self::V0_1 => "corlith:plugin@0.1.0",
            Self::V0_2 => "corlith:plugin@0.2.0",
            Self::V0_3 => "corlith:plugin@0.3.0",
        }
    }

    /// `(major, minor)` of the WIT package: imports on the same track are compatible.
    fn track(self) -> (u64, u64) {
        match self {
            Self::V0_1 => (0, 1),
            Self::V0_2 => (0, 2),
            Self::V0_3 => (0, 3),
        }
    }

    /// Why this version should no longer be targeted, if it is deprecated.
    pub fn deprecation(self) -> Option<String> {
        match self {
            Self::V0_3 => None,
            Self::V0_2 | Self::V0_1 => Some(format!(
                "api_version {} ({}) is deprecated: rebuild the plugin against {} (api_version \
                 {}) before the host release that removes it (see \
                 docs/plugins/interface-stability.md)",
                self.api_version(),
                self.wit_package(),
                Self::CURRENT.wit_package(),
                Self::CURRENT.api_version()
            )),
        }
    }

    /// Parse a manifest's `api_version`, with an error that says what to do about it.
    pub fn parse(api_version: &str) -> Result<Self, String> {
        if let Some(version) = Self::SUPPORTED
            .iter()
            .copied()
            .find(|version| version.api_version() == api_version)
        {
            return Ok(version);
        }
        let supported = Self::supported_list();
        let parsed = api_version.split_once('.').and_then(|(major, minor)| {
            Some((major.parse::<u64>().ok()?, minor.parse::<u64>().ok()?))
        });
        Err(match parsed {
            Some(track) if track > Self::CURRENT.track() => format!(
                "api_version `{api_version}` is newer than this host supports ({supported}); \
                 upgrade Corlith to run this plugin"
            ),
            Some(_) => format!(
                "api_version `{api_version}` is no longer supported ({supported}); rebuild the \
                 plugin against {} (api_version {})",
                Self::CURRENT.wit_package(),
                Self::CURRENT.api_version()
            ),
            None => format!(
                "api_version `{api_version}` is not a version (expected `MAJOR.MINOR`, one of: \
                 {supported})"
            ),
        })
    }

    /// `0.3, 0.2 (deprecated), 0.1 (deprecated)`.
    pub fn supported_list() -> String {
        Self::SUPPORTED
            .iter()
            .map(|version| {
                if version.deprecation().is_some() {
                    format!("{} (deprecated)", version.api_version())
                } else {
                    version.api_version().to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether an import name such as `corlith:plugin/host@0.2.0` belongs to this version's
    /// track. Names outside `corlith:plugin/` are not this function's concern (`None`).
    pub(crate) fn owns_import(self, name: &str) -> Option<bool> {
        let rest = name.strip_prefix("corlith:plugin/")?;
        let Some((_, version)) = rest.rsplit_once('@') else {
            return Some(false);
        };
        Some(
            semver::Version::parse(version)
                .is_ok_and(|version| (version.major, version.minor) == self.track()),
        )
    }
}

impl fmt::Display for InterfaceVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.wit_package())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_versions_and_explains_the_rest() {
        assert_eq!(InterfaceVersion::parse("0.3"), Ok(InterfaceVersion::V0_3));
        assert_eq!(InterfaceVersion::parse("0.2"), Ok(InterfaceVersion::V0_2));
        assert_eq!(InterfaceVersion::parse("0.1"), Ok(InterfaceVersion::V0_1));
        assert_eq!(InterfaceVersion::CURRENT, InterfaceVersion::V0_3);
        let newer = InterfaceVersion::parse("0.4").expect_err("newer");
        assert!(
            newer.contains("newer than this host") && newer.contains("upgrade"),
            "{newer}"
        );
        let newer = InterfaceVersion::parse("1.0").expect_err("newer");
        assert!(newer.contains("newer"), "{newer}");
        let older = InterfaceVersion::parse("0.0").expect_err("older");
        assert!(
            older.contains("no longer supported") && older.contains("0.3"),
            "{older}"
        );
        for junk in ["", "0", "0.1.0", "x.y", "0.2 ", "v0.2"] {
            let error = InterfaceVersion::parse(junk).expect_err(junk);
            assert!(!error.is_empty());
        }
        assert_eq!(
            InterfaceVersion::supported_list(),
            "0.3, 0.2 (deprecated), 0.1 (deprecated)"
        );
    }

    #[test]
    fn only_the_previous_versions_are_deprecated() {
        assert!(InterfaceVersion::V0_3.deprecation().is_none());
        for old in [InterfaceVersion::V0_2, InterfaceVersion::V0_1] {
            let notice = old.deprecation().expect("deprecated");
            assert!(notice.contains("corlith:plugin@0.3.0"), "{notice}");
        }
        assert_eq!(InterfaceVersion::V0_1.to_string(), "corlith:plugin@0.1.0");
    }

    #[test]
    fn import_ownership_follows_the_semver_track() {
        let current = InterfaceVersion::V0_2;
        assert_eq!(current.owns_import("corlith:plugin/host@0.2.0"), Some(true));
        assert_eq!(current.owns_import("corlith:plugin/host@0.2.7"), Some(true));
        assert_eq!(
            current.owns_import("corlith:plugin/host@0.1.0"),
            Some(false)
        );
        assert_eq!(current.owns_import("corlith:plugin/host"), Some(false));
        assert_eq!(current.owns_import("corlith:plugin/host@junk"), Some(false));
        assert_eq!(current.owns_import("wasi:io/poll@0.2.0"), None);
        assert_eq!(
            InterfaceVersion::V0_1.owns_import("corlith:plugin/types@0.1.0"),
            Some(true)
        );
    }
}
