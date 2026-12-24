//! **The interface's wording as a file** (`translations …`, ARCHITECTURE "Tools"): what of it
//! each language has, one language's wording written out for a translator, and read back as the
//! site's overrides (`super::interface`).
//!
//! The framework's catalogues and the packages' are part of what is installed and are never
//! written here. A file that comes back changes the site's overrides alone: a message worded as
//! the installed catalogue words it needs none, one worded otherwise gets one, and each passes
//! the checks of a typed override, in the one change of the authority gate that stores them.

use std::collections::{BTreeMap, BTreeSet};

use corlith_core::{Error, Result, ValidationErrors, msg};
use corlith_i18n::{ENGLISH, exchange};
use serde::Serialize;

use super::interface::{Overrides, update_overrides};
use crate::context::AppContext;
use crate::governance::Actor;

/// The key problems of a file are given under.
pub const FILE_FIELD: &str = "catalogue";

/// The wording of one language: what is installed, and what the site says instead.
#[derive(Debug, Clone, Default)]
pub struct Wording {
    /// Every message a site may word, by id: where it is used, and its English text.
    pub english: BTreeMap<String, (String, String)>,
    /// What the installed catalogues have in this language.
    pub installed: BTreeMap<String, String>,
    /// What the site says instead.
    pub overrides: BTreeMap<String, String>,
}

/// Which messages a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    All,
    /// Those with no wording in the language.
    Missing,
    /// Those the site words itself.
    Overrides,
}

impl Which {
    pub const ALL: [Self; 3] = [Self::All, Self::Missing, Self::Overrides];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Missing => "missing",
            Self::Overrides => "overrides",
        }
    }
}

/// What reading a file back changed, or would.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub added: u64,
    pub altered: u64,
    pub removed: u64,
}

impl Changed {
    pub fn any(self) -> bool {
        self != Self::default()
    }
}

/// The wording of `code`, a language of the site.
pub async fn wording(ctx: &AppContext, code: &str) -> Result<Wording> {
    if ctx.languages.settings().await?.language(code).is_none() {
        return Err(Error::invalid(
            "language",
            msg!("interface-unknown-language"),
        ));
    }
    let packages = ctx.interface.packages();
    let mut wording = Wording {
        overrides: ctx.interface.overrides(code).await?.messages,
        ..Wording::default()
    };
    let framework = corlith_i18n::framework();
    let installed = |language: &str| {
        framework
            .catalogues(language)
            .iter()
            .chain(
                packages
                    .iter()
                    .filter(|(of, _)| of == language)
                    .map(|(_, checked)| checked),
            )
            .map(|checked| (checked.scope, exchange::texts(&checked.resource)))
            .collect::<Vec<_>>()
    };
    for (scope, texts) in installed(ENGLISH) {
        for (id, text) in texts {
            wording
                .english
                .insert(id, (scope.as_str().to_owned(), text));
        }
    }
    for (_, texts) in installed(code) {
        wording.installed.extend(texts);
    }
    Ok(wording)
}

impl Wording {
    /// The messages with no wording in the language.
    pub fn missing(&self) -> impl Iterator<Item = &String> {
        self.english
            .keys()
            .filter(|id| !self.installed.contains_key(*id) && !self.overrides.contains_key(*id))
    }

    /// The overrides of messages nothing installed has any more.
    pub fn stale(&self) -> impl Iterator<Item = &String> {
        self.overrides
            .keys()
            .filter(|id| !self.english.contains_key(*id))
    }

    /// What storing `texts` (a file's, [`read`]) would change ([`import`]).
    pub fn changed_by(&self, texts: &BTreeMap<String, String>, replace: bool) -> Changed {
        let mut stored = Overrides {
            messages: self.overrides.clone(),
        };
        merge(&mut stored, &self.installed, texts, replace)
    }

    /// A file of `which` messages of `code`: each under its English text, and one with no wording
    /// yet as a comment to be filled in. How many it holds.
    pub fn file(&self, code: &str, which: Which) -> (String, u64) {
        let mut file = format!(
            "### Interface wording: {code} ({}).\n\
             ### Each message follows its English text. Give a message without a wording one by\n\
             ### taking the `#` from its last lines and translating them, then import the file.\n",
            which.as_str()
        );
        let mut count = 0;
        let scopes: BTreeSet<&str> = self
            .english
            .values()
            .map(|(scope, _)| scope.as_str())
            .collect();
        for scope in scopes {
            let mut section = String::new();
            for (id, (_, english)) in self.english.iter().filter(|(_, (of, _))| of == scope) {
                let worded = self.overrides.get(id);
                let text = worded.or_else(|| self.installed.get(id));
                let wanted = match which {
                    Which::All => true,
                    Which::Missing => text.is_none(),
                    Which::Overrides => worded.is_some(),
                };
                if !wanted {
                    continue;
                }
                count += 1;
                section.push('\n');
                match text {
                    Some(text) => {
                        if code != ENGLISH || worded.is_some() {
                            section.push_str(&exchange::comment(english));
                        }
                        section.push_str(&exchange::entry(id, text));
                    }
                    None => {
                        section.push_str("# No wording yet:\n");
                        section.push_str(&exchange::comment(&exchange::entry(id, english)));
                    }
                }
            }
            if !section.is_empty() {
                file.push_str(&format!("\n## {scope}\n{section}"));
            }
        }
        (file, count)
    }
}

/// The wording in file `source`, by id, or its problems under [`FILE_FIELD`].
pub fn read(source: &str) -> Result<BTreeMap<String, String>> {
    exchange::parse(source).map_err(|problems| {
        let mut errors = ValidationErrors::new();
        for problem in problems {
            errors.add(FILE_FIELD, problem);
        }
        Error::Validation(errors)
    })
}

/// Change `stored` to say what `texts` says, where `installed` does not already say it. The
/// overrides `texts` does not name are kept, or with `replace` removed.
fn merge(
    stored: &mut Overrides,
    installed: &BTreeMap<String, String>,
    texts: &BTreeMap<String, String>,
    replace: bool,
) -> Changed {
    let mut changed = Changed::default();
    let before = stored.messages.len();
    stored.messages.retain(|id, _| match texts.get(id) {
        Some(text) => installed.get(id) != Some(text),
        None => !replace,
    });
    changed.removed = u64::try_from(before - stored.messages.len()).unwrap_or(u64::MAX);
    for (id, text) in texts {
        if installed.get(id) == Some(text) {
            continue;
        }
        match stored.messages.get(id) {
            Some(held) if exchange::canonical(held) == *text => {}
            Some(_) => {
                changed.altered += 1;
                stored.messages.insert(id.clone(), text.clone());
            }
            None => {
                changed.added += 1;
                stored.messages.insert(id.clone(), text.clone());
            }
        }
    }
    changed
}

/// Store what `texts` (a file's, [`read`]) says otherwise than the installed catalogues of `code`
/// as the site's overrides, as `actor`: checked, recorded and refused as
/// [`super::interface::save_overrides`] is. What changed.
pub async fn import(
    ctx: &AppContext,
    actor: &Actor,
    code: &str,
    texts: &BTreeMap<String, String>,
    replace: bool,
) -> Result<Changed> {
    let installed = wording(ctx, code).await?.installed;
    let mut changed = Changed::default();
    update_overrides(ctx, actor, code, |stored| {
        changed = merge(stored, &installed, texts, replace);
    })
    .await?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{Changed, Overrides, Which, Wording, merge, read};

    fn map(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    }

    fn wording() -> Wording {
        Wording {
            english: [("a-a", "One"), ("b-b", "Two"), ("c-c", "Three\nlines")]
                .iter()
                .map(|(id, text)| ((*id).to_owned(), ("public".to_owned(), (*text).to_owned())))
                .collect(),
            installed: map(&[("a-a", "Un")]),
            overrides: map(&[("b-b", "Deux"), ("z-z", "gone")]),
        }
    }

    #[test]
    fn a_file_that_comes_back_unchanged_changes_nothing() {
        let wording = wording();
        let (file, count) = wording.file("fr", Which::All);
        assert_eq!(count, 3);
        let texts = read(&file).expect("a file");
        assert_eq!(texts, map(&[("a-a", "Un"), ("b-b", "Deux")]));
        let mut stored = Overrides {
            messages: wording.overrides.clone(),
        };
        let changed = merge(&mut stored, &wording.installed, &texts, false);
        assert!(!changed.any());
        assert_eq!(stored.messages, wording.overrides);
        // What nothing has a wording for is offered as a comment.
        let (missing, count) = wording.file("fr", Which::Missing);
        assert_eq!(count, 1);
        assert!(
            missing.contains("# c-c =\n#     Three\n#     lines\n"),
            "{missing}"
        );
        assert!(read(&missing).expect("comments").is_empty());
        assert_eq!(wording.file("fr", Which::Overrides).1, 1);
        assert_eq!(wording.missing().collect::<Vec<_>>(), ["c-c"]);
        assert_eq!(wording.stale().collect::<Vec<_>>(), ["z-z"]);
    }

    #[test]
    fn only_what_differs_from_the_installed_wording_is_kept() {
        let wording = wording();
        let stored = Overrides {
            messages: wording.overrides.clone(),
        };
        let texts = map(&[("a-a", "Un"), ("b-b", "Second"), ("c-c", "Trois")]);
        let mut merged = stored.clone();
        assert_eq!(
            merge(&mut merged, &wording.installed, &texts, false),
            Changed {
                added: 1,
                altered: 1,
                removed: 0
            }
        );
        assert_eq!(
            merged.messages,
            map(&[("b-b", "Second"), ("c-c", "Trois"), ("z-z", "gone")])
        );
        let mut replaced = stored;
        assert_eq!(
            merge(
                &mut replaced,
                &wording.installed,
                &map(&[("b-b", "Deux")]),
                true
            ),
            Changed {
                added: 0,
                altered: 0,
                removed: 1
            }
        );
        assert_eq!(replaced.messages, map(&[("b-b", "Deux")]));
        // An override that says what is installed again is dropped.
        let mut stored = Overrides {
            messages: map(&[("a-a", "Hein")]),
        };
        let back = merge(
            &mut stored,
            &wording.installed,
            &map(&[("a-a", "Un")]),
            false,
        );
        assert_eq!((back.removed, stored.messages.len()), (1, 0));
    }
}
