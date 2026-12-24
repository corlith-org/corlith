//! Where the things of an export go on this site: decided once, from the mapping file and the
//! names the site uses, before anything is read again or written. Nothing structural is made to
//! hold them: what has no place is said.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_composition::CompositionSettings;
use corlith_core::{Error, Identifier, Result, Text};
use corlith_entity::{FORMATTED_TEXT, FieldDefinition, Subtype};
use corlith_import::{Mapping, Shape, Survey, TypeMapping};
use corlith_text::{CompiledFormat, FilterConfig, MarkupNode, read_markup};
use uuid::Uuid;

use super::super::Reads;
use crate::content_files::{reference_subtypes, reference_target};
use crate::terms::TERM;

/// Markup for a formatted text field.
#[derive(Debug, Clone)]
pub(super) struct Formatted {
    pub field: String,
    pub format: Arc<CompiledFormat>,
}

impl Formatted {
    /// `markup` as the field stores it, sanitised as its format renders, and the elements the
    /// format took out of it.
    pub(super) fn value(
        &self,
        markup: &str,
    ) -> Result<(Option<serde_json::Value>, BTreeSet<String>)> {
        let clean = self
            .format
            .sanitiser()
            .sanitise(markup)
            .map_err(|error| Error::invalid("body", Text::plain(error.to_string())))?;
        let clean = clean.as_str().trim();
        let before = elements(markup);
        let after = elements(clean);
        let gone = before
            .into_iter()
            .filter(|(name, count)| after.get(name).copied().unwrap_or(0) < *count)
            .map(|(name, _)| name)
            .collect();
        let value = (!clean.is_empty())
            .then(|| serde_json::json!({ "value": clean, "format": self.format.format().name }));
        Ok((value, gone))
    }
}

/// How many of each element `markup` holds.
fn elements(markup: &str) -> BTreeMap<String, u64> {
    let mut found = BTreeMap::new();
    let nodes = read_markup(markup, &corlith_text::Limits::DEFAULT).unwrap_or_default();
    let mut left: Vec<&MarkupNode> = nodes.iter().collect();
    while let Some(node) = left.pop() {
        if !node.name().is_empty() {
            *found.entry(shown(node.name())).or_default() += 1;
        }
        left.extend(node.children());
    }
    found
}

/// Where a text goes that is no body.
#[derive(Debug, Clone)]
pub(super) enum Words {
    Plain { field: String, max: Option<usize> },
    Formatted(Formatted),
}

/// Where a body goes: the first of these that takes it whole.
#[derive(Debug, Clone, Default)]
pub(super) struct BodyPlace {
    pub parts: Option<(String, Shape)>,
    pub markup: Option<Formatted>,
    /// A plain field, only when the mapping names it: everything but the text is lost.
    pub text: Option<String>,
}

/// Where the entries of one foreign type go.
#[derive(Debug, Clone)]
pub(super) struct TypePlace {
    pub subtype: Subtype,
    /// Its items move through review stages: they are made unpublished.
    pub staged: bool,
    pub body: BodyPlace,
    pub excerpt: Option<Words>,
    pub image: Option<FieldDefinition>,
    pub parent: Option<FieldDefinition>,
    /// By foreign set.
    pub terms: BTreeMap<String, FieldDefinition>,
}

/// Where the terms of one foreign set go.
#[derive(Debug, Clone)]
pub(super) struct SetPlace {
    pub subtype: Subtype,
    pub hierarchical: bool,
    /// The field that holds a term's description.
    pub description: Option<Words>,
}

#[derive(Debug, Clone)]
pub(super) struct MenuPlace {
    pub name: String,
    pub label: String,
}

/// An account: its id and user name.
pub(super) type Owner = (Uuid, String);

/// Where everything goes, and what has no place.
#[derive(Debug, Clone, Default)]
pub(super) struct Places {
    pub types: BTreeMap<String, TypePlace>,
    pub sets: BTreeMap<String, SetPlace>,
    pub menus: BTreeMap<String, MenuPlace>,
    pub owners: BTreeMap<String, Owner>,
    pub anyone: Option<Owner>,
    /// What is not brought and why, for a person.
    pub without: Vec<String>,
}

fn in_map(why: impl Into<String>) -> Error {
    Error::invalid("map", Text::plain(why))
}

/// `name` of the file as an identifier of this site: lower-case letters, digits and `_`.
fn as_identifier(name: &str) -> Option<Identifier> {
    let plain: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(64)
        .collect();
    Identifier::new(plain.trim_matches('_')).ok()
}

/// What a person reads of something the file names.
pub(super) fn shown(text: &str) -> String {
    corlith_import::plain_line(text, 80)
}

struct Placing<'a> {
    site: &'a Reads<'a>,
    survey: &'a Survey,
    mapping: &'a Mapping,
    formats: Vec<Arc<CompiledFormat>>,
    places: Places,
}

pub(super) async fn places(site: &Reads<'_>, survey: &Survey, mapping: &Mapping) -> Result<Places> {
    let mut placing = Placing {
        site,
        survey,
        mapping,
        formats: site.text_formats().await?,
        places: Places::default(),
    };
    placing.owners().await?;
    placing.sets().await?;
    placing.types().await?;
    placing.menus().await?;
    Ok(placing.places)
}

impl Placing<'_> {
    fn without(&mut self, what: String) {
        self.places.without.push(what);
    }

    async fn account(&self, name: &str) -> Result<Owner> {
        let account = self
            .site
            .user_named(name)
            .await?
            .ok_or_else(|| in_map(format!("there is no account `{}` here", shown(name))))?;
        Ok((account.id, account.username))
    }

    async fn owners(&mut self) -> Result<()> {
        if let Some(name) = &self.mapping.default_author {
            self.places.anyone = Some(self.account(name).await?);
        }
        for (login, name) in &self.mapping.authors {
            let owner = self.account(name).await?;
            self.places.owners.insert(login.clone(), owner);
        }
        let mut wrote: BTreeMap<&str, u64> = BTreeMap::new();
        for entry in &self.survey.entries {
            if let Some(author) = &entry.author {
                *wrote.entry(author).or_default() += 1;
            }
        }
        if self.places.anyone.is_some() {
            return Ok(());
        }
        let nobody: Vec<String> = wrote
            .into_iter()
            .filter(|(login, _)| !self.places.owners.contains_key(*login))
            .map(|(login, entries)| {
                let name = self
                    .survey
                    .authors
                    .get(login)
                    .map(|author| format!(" ({})", shown(&author.name)))
                    .unwrap_or_default();
                format!(
                    "`{}`{name} wrote {entries} entries and has no account here: they get no owner (name one under `authors`, or a `default_author`, in the mapping file)",
                    shown(login)
                )
            })
            .collect();
        self.places.without.extend(nobody);
        Ok(())
    }

    async fn sets(&mut self) -> Result<()> {
        let mut found: BTreeMap<String, u64> = BTreeMap::new();
        for term in self.survey.terms.values() {
            *found.entry(term.set.clone()).or_default() += 1;
        }
        for (set, terms) in found {
            let named = self.mapping.term_set(&set);
            let tried: Vec<String> = match named {
                Some(None) => {
                    self.without(format!(
                        "{terms} terms of `{}`: the mapping file says `skip`",
                        shown(&set)
                    ));
                    continue;
                }
                Some(Some(name)) => vec![name.to_owned()],
                None => match set.as_str() {
                    "category" => vec!["categories".to_owned(), "category".to_owned()],
                    "post_tag" => vec!["tags".to_owned(), "tag".to_owned()],
                    other => as_identifier(other)
                        .map(|name| name.to_string())
                        .into_iter()
                        .collect(),
                },
            };
            let mut place = None;
            for name in &tried {
                match self.site.item_type(TERM, name).await {
                    Ok(subtype) => {
                        place = Some(subtype);
                        break;
                    }
                    Err(Error::NotFound(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            let Some(subtype) = place else {
                if named.is_some() {
                    return Err(in_map(format!(
                        "term_sets.{}: there is no term set `{}` here",
                        shown(&set),
                        shown(&tried.join(", "))
                    )));
                }
                self.without(format!(
                    "{terms} terms of `{}`: there is no term set for them (make one called `{}`, or name one under `term_sets`)",
                    shown(&set),
                    tried.first().map_or("terms", String::as_str)
                ));
                continue;
            };
            let description = subtype
                .field("description")
                .and_then(|field| self.words(field, None));
            self.places.sets.insert(
                set,
                SetPlace {
                    hierarchical: crate::terms::hierarchical(&subtype),
                    description,
                    subtype,
                },
            );
        }
        Ok(())
    }

    /// The format markup is stored in: the one named, else the richest the field takes that
    /// reads markup.
    fn format_for(
        &self,
        field: &FieldDefinition,
        named: Option<&str>,
    ) -> Option<Arc<CompiledFormat>> {
        let allowed: BTreeSet<&str> = field.settings["allowed_formats"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let fits = |format: &&Arc<CompiledFormat>| {
            let format = format.format();
            let reads_markup = !format.filters.iter().any(|filter| {
                matches!(
                    filter,
                    FilterConfig::EscapeText | FilterConfig::Markdown { .. }
                )
            });
            reads_markup && (allowed.is_empty() || allowed.contains(format.name.as_str()))
        };
        let of_name = |name: &str| {
            self.formats
                .iter()
                .filter(fits)
                .find(|format| format.format().name.as_str() == name)
        };
        match named {
            Some(name) => of_name(name),
            None => of_name("rich")
                .or_else(|| of_name("basic"))
                .or_else(|| self.formats.iter().find(fits)),
        }
        .cloned()
    }

    /// How a short text is stored in `field`, if it takes one.
    fn words(&self, field: &FieldDefinition, format: Option<&str>) -> Option<Words> {
        let name = field.name.to_string();
        match field.field_type.as_str() {
            "text" => Some(Words::Plain {
                field: name,
                max: Some(
                    field.settings["max_length"]
                        .as_u64()
                        .and_then(|max| usize::try_from(max).ok())
                        .unwrap_or(255),
                ),
            }),
            "long_text" => Some(Words::Plain {
                field: name,
                max: None,
            }),
            FORMATTED_TEXT => Some(Words::Formatted(Formatted {
                field: name,
                format: self.format_for(field, format)?,
            })),
            _ => None,
        }
    }

    async fn types(&mut self) -> Result<()> {
        let mut found: BTreeMap<String, u64> = BTreeMap::new();
        for entry in &self.survey.entries {
            *found.entry(entry.entry_type.clone()).or_default() += 1;
        }
        for (entry_type, entries) in found {
            let Some(to) = self.mapping.entry_type(&entry_type) else {
                self.without(format!(
                    "{entries} entries of type `{}`: the mapping file says `skip`",
                    shown(&entry_type)
                ));
                continue;
            };
            let said = to.content_type.is_some();
            let name = match (&to.content_type, entry_type.as_str()) {
                (Some(name), _) => Some(name.clone()),
                (None, "post") => Some("article".to_owned()),
                (None, other) => as_identifier(other).map(|name| name.to_string()),
            };
            let subtype = match &name {
                Some(name) => match self.site.item_type(crate::CONTENT, name).await {
                    Ok(subtype) => Some(subtype),
                    Err(Error::NotFound(_)) => None,
                    Err(error) => return Err(error),
                },
                None => None,
            };
            let Some(subtype) = subtype else {
                if said {
                    return Err(in_map(format!(
                        "types.{}: there is no content type `{}` here",
                        shown(&entry_type),
                        shown(name.as_deref().unwrap_or_default())
                    )));
                }
                self.without(format!(
                    "{entries} entries of type `{}`: there is no content type for them (name one under `types`)",
                    shown(&entry_type)
                ));
                continue;
            };
            let staged = self.site.staged(&subtype).await?;
            match self.type_place(&entry_type, subtype, staged, &to)? {
                Ok(place) => {
                    self.places.types.insert(entry_type, place);
                }
                Err(why) => self.without(format!(
                    "{entries} entries of type `{}`: {why}",
                    shown(&entry_type)
                )),
            }
        }
        Ok(())
    }

    /// Where a type's entries go in `subtype`, or why they cannot.
    fn type_place(
        &mut self,
        entry_type: &str,
        subtype: Subtype,
        staged: bool,
        to: &TypeMapping,
    ) -> Result<std::result::Result<TypePlace, String>> {
        let line = |what: &str| format!("types.{}.fields.{what}", shown(entry_type));
        let given = |what: &str| -> Result<Option<&FieldDefinition>> {
            to.fields
                .get(what)
                .map(|name| {
                    subtype.field(name).ok_or_else(|| {
                        in_map(format!(
                            "{}: `{}` has no field `{}`",
                            line(what),
                            subtype.name,
                            shown(name)
                        ))
                    })
                })
                .transpose()
        };
        // The field of `kind` the type has for something: one of these names, else its only one.
        let usual = |names: &[&str], kind: &str| {
            let of_kind: Vec<&FieldDefinition> = subtype
                .fields
                .iter()
                .filter(|field| field.field_type.as_str() == kind)
                .collect();
            names
                .iter()
                .find_map(|name| of_kind.iter().find(|f| f.name.as_str() == *name).copied())
                .or(match of_kind.as_slice() {
                    [only] => Some(*only),
                    _ => None,
                })
        };
        let wrong = |what: &str, field: &FieldDefinition| {
            in_map(format!(
                "{}: the field `{}` ({}) does not hold that",
                line(what),
                field.name,
                field.field_type
            ))
        };
        let mut body = BodyPlace::default();
        let blocks = given("blocks")?;
        if let Some(field) = blocks.or_else(|| usual(&["content", "body", "blocks"], "composition"))
        {
            body.parts = self.shape(field);
            if body.parts.is_none() && blocks.is_some() {
                return Err(wrong("blocks", field));
            }
        }
        let named = given("body")?;
        if let Some(field) = named {
            match self.words(field, to.format.as_deref()) {
                Some(Words::Formatted(formatted)) => body.markup = Some(formatted),
                Some(Words::Plain { max: None, field }) => body.text = Some(field),
                _ => return Err(wrong("body", field)),
            }
        } else if let Some(field) = usual(&["body", "content", "text"], FORMATTED_TEXT)
            && let Some(format) = self.format_for(field, to.format.as_deref())
        {
            body.markup = Some(Formatted {
                field: field.name.to_string(),
                format,
            });
        }
        let taken = |field: &FieldDefinition| {
            let name = field.name.as_str();
            body.markup.as_ref().is_some_and(|to| to.field == name)
                || body.text.as_deref() == Some(name)
        };
        let excerpt = match given("excerpt")? {
            Some(field) => Some(
                self.words(field, None)
                    .ok_or_else(|| wrong("excerpt", field))?,
            ),
            None => ["excerpt", "summary", "teaser", "introduction"]
                .iter()
                .find_map(|name| subtype.field(name))
                .filter(|field| !taken(field))
                .and_then(|field| self.words(field, None)),
        };
        let image = match given("image")? {
            Some(field) if field.field_type.as_str() != "image" => {
                return Err(wrong("image", field));
            }
            Some(field) => Some(field),
            None => usual(&["image", "picture", "cover", "photo"], "image"),
        }
        .cloned();
        let names_own_type = |field: &&FieldDefinition| {
            let types = reference_subtypes(field);
            reference_target(field).as_deref() == Some(crate::CONTENT)
                && (types.is_empty() || types.iter().any(|name| *name == subtype.name.as_str()))
        };
        let parent = match given("parent")? {
            Some(field) if !names_own_type(&field) => return Err(wrong("parent", field)),
            Some(field) => Some(field),
            None => subtype.field("parent").filter(names_own_type),
        }
        .cloned();
        let mut terms = BTreeMap::new();
        let mut nowhere = Vec::new();
        for (set, place) in &self.places.sets {
            let holds = |field: &&FieldDefinition| {
                let types = reference_subtypes(field);
                reference_target(field).as_deref() == Some(TERM)
                    && (types.is_empty()
                        || types
                            .iter()
                            .any(|name| *name == place.subtype.name.as_str()))
            };
            let field = match to.terms.get(set) {
                Some(name) => {
                    let field = subtype.field(name).filter(holds).ok_or_else(|| {
                        in_map(format!(
                            "types.{}.terms.{}: `{}` has no field `{}` for terms of `{}`",
                            shown(entry_type),
                            shown(set),
                            subtype.name,
                            shown(name),
                            place.subtype.name
                        ))
                    })?;
                    Some(field)
                }
                None => subtype.fields.iter().find(holds),
            };
            match field {
                Some(field) => {
                    terms.insert(set.clone(), field.clone());
                }
                None => nowhere.push(format!(
                    "which terms of `{}` an entry of type `{}` has: `{}` has no field for them",
                    shown(set),
                    shown(entry_type),
                    subtype.name
                )),
            }
        }
        if body.parts.is_none() && body.markup.is_none() && body.text.is_none() {
            return Ok(Err(format!(
                "`{}` has no field that holds a body with its formatting (add a composition or a formatted text field; or name a plain one under `types.{}.fields.body` to keep the text alone)",
                subtype.name,
                shown(entry_type)
            )));
        }
        let filled: BTreeSet<String> = [
            body.parts.as_ref().map(|(field, _)| field.clone()),
            body.markup.as_ref().map(|to| to.field.clone()),
            body.text.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Two places for a body, and one body: neither may be required.
        let unfilled: Vec<&str> = subtype
            .fields
            .iter()
            .filter(|field| {
                field.required && !(filled.len() == 1 && filled.contains(field.name.as_str()))
            })
            .map(|field| field.name.as_str())
            .collect();
        if !unfilled.is_empty() {
            return Ok(Err(format!(
                "`{}` requires a value in {}, which an import cannot promise (make it optional for the time of the import)",
                subtype.name,
                unfilled.join(", ")
            )));
        }
        self.places.without.extend(nowhere);
        Ok(Ok(TypePlace {
            staged,
            body,
            excerpt,
            image,
            parent,
            terms,
            subtype,
        }))
    }

    /// What the composition field `field` takes, if it is one.
    fn shape(&self, field: &FieldDefinition) -> Option<(String, Shape)> {
        if field.field_type.as_str() != "composition" {
            return None;
        }
        let settings = CompositionSettings::parse(&field.settings).ok()?;
        let format = self
            .formats
            .iter()
            .find(|format| format.format().name == settings.format)?;
        let rules = crate::composition::inline_rules(&format.format().policy);
        Some((field.name.to_string(), Shape { settings, rules }))
    }

    async fn menus(&mut self) -> Result<()> {
        if self.survey.menus.is_empty() {
            return Ok(());
        }
        let stored = self.site.menus().await?;
        let mut new = 0;
        for menu in self.survey.menus.values() {
            let name = match self.mapping.menu(&menu.id) {
                Some(None) => {
                    self.without(format!(
                        "the menu `{}`: the mapping file says `skip`",
                        shown(&menu.name)
                    ));
                    continue;
                }
                Some(Some(name)) => Some(Identifier::new(name).map_err(|_| {
                    in_map(format!("menus.{}: not the name of a menu", shown(&menu.id)))
                })?),
                None => as_identifier(&menu.id),
            };
            let here = name
                .as_ref()
                .is_some_and(|name| stored.iter().any(|menu| menu.name == *name));
            let Some(name) = name else {
                self.without(format!(
                    "the menu `{}`: name one for it under `menus`",
                    shown(&menu.name)
                ));
                continue;
            };
            if !here {
                new += 1;
                if stored.len() + new > corlith_paths::menu::MAX_MENUS {
                    self.without(format!(
                        "the menu `{}`: a site has at most {} menus",
                        shown(&menu.name),
                        corlith_paths::menu::MAX_MENUS
                    ));
                    continue;
                }
            }
            self.places.menus.insert(
                menu.id.clone(),
                MenuPlace {
                    name: name.to_string(),
                    label: menu.name.clone(),
                },
            );
        }
        Ok(())
    }
}
