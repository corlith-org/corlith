//! What a request to a model holds of the site ([`SiteData`]), and text that carries it along
//! ([`Labelled`]).
//!
//! The data policy judges a request by what its maker says is in it, so the label is made where
//! the data is put into words and not beside it: **one constructor per source of data** — the
//! source of packages ([`Labelled::package_source`]) and what the site's own tools answered
//! ([`SiteData::read_by_tools`]). A path that sends another kind adds its own here. A request whose maker says nothing is refused by the gateway; one that holds nothing of
//! the site says so with [`SiteData::nothing`] (seventy-second review BM14).

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::settings::DataClass;

use crate::draft::PluginSource;

/// Which classes of the site's data a request holds. The default is **unstated**, which the
/// gateway refuses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteData(Option<BTreeSet<DataClass>>);

impl SiteData {
    /// It holds nothing of the site: the program's own words, and what a person typed, which is
    /// theirs to send.
    pub fn nothing() -> Self {
        Self(Some(BTreeSet::new()))
    }

    /// It holds what tools of the site answered in this conversation: `classes`, as each answer
    /// stated them ([`crate::site_assistant::Answer::holds`]).
    pub(crate) fn read_by_tools(classes: impl IntoIterator<Item = DataClass>) -> Self {
        Self(Some(classes.into_iter().collect()))
    }

    /// It holds `class`, or more than one, for tests of the policy by itself.
    #[cfg(test)]
    pub(crate) fn testing(classes: impl IntoIterator<Item = DataClass>) -> Self {
        Self(Some(classes.into_iter().collect()))
    }

    /// The classes stated; none if nothing was stated at all.
    pub fn classes(&self) -> Option<&BTreeSet<DataClass>> {
        self.0.as_ref()
    }

    /// What both hold: unstated if either is.
    fn and(self, other: Self) -> Self {
        Self(self.0.zip(other.0).map(|(mut one, other)| {
            one.extend(other);
            one
        }))
    }
}

/// Text for a model with what it holds of the site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Labelled {
    text: String,
    data: SiteData,
}

impl Labelled {
    /// `text` that holds nothing of the site ([`SiteData::nothing`]).
    pub(crate) fn words(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            data: SiteData::nothing(),
        }
    }

    /// The files of a package, put into words by `tell`.
    pub(crate) fn package_source(
        source: &PluginSource,
        tell: impl FnOnce(&BTreeMap<String, String>) -> String,
    ) -> Self {
        Self {
            text: tell(&source.files),
            data: SiteData(Some(BTreeSet::from([DataClass::PackageSource]))),
        }
    }

    /// This text and then `other`, holding what both hold.
    pub(crate) fn then(mut self, other: Self) -> Self {
        self.text.push_str(&other.text);
        self.data = self.data.and(other.data);
        self
    }

    /// The text, and what the request it goes into has to state.
    pub(crate) fn into_parts(self) -> (String, SiteData) {
        (self.text, self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_comes_with_the_data_and_is_not_lost_with_what_follows() {
        assert_eq!(SiteData::default().classes(), None, "unstated");
        let source = PluginSource {
            files: BTreeMap::from([("a".to_owned(), "b".to_owned())]),
        };
        let shown = Labelled::package_source(&source, |files| files["a"].clone());
        let (text, data) = Labelled::words("x")
            .then(shown)
            .then(Labelled::words("y"))
            .into_parts();
        assert_eq!(text, "xby");
        assert_eq!(data, SiteData::testing([DataClass::PackageSource]));
        assert_eq!(data.and(SiteData::default()), SiteData::default());
    }
}
