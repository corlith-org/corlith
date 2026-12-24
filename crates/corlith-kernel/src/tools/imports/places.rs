//! Where the things of an export go on this site: decided once, from the mapping file and the
//! names the site uses, before anything is read again or written. Nothing structural is made to
//! hold them: what has no place is said.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use corlith_composition::CompositionSettings;
use corlith_core::{Error, Identifier, Result, Text};
use corlith_entity::{FORMATTED_TEXT, FieldDefinition, FieldTypeRegistry, Subtype};
use corlith_import::{EntryFacts, Mapping, SKIP, Shape, Survey, TypeMapping, plain_line};
use corlith_text::{CompiledFormat, FilterConfig, MarkupNode, read_markup};
use uuid::Uuid;

use super::super::Reads;
use super::custom::{CustomPlace, CustomTo};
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
    /// By the name of a value entries have of their own.
    pub custom: BTreeMap<String, CustomPlace>,
    /// The names the mapping file has a line for.
    pub said: BTreeSet<String>,
    /// The fields something goes to.
    pub filled: BTreeSet<String>,
}

impl TypePlace {
    /// The field with the name of `own`, a value entries have of their own, if nothing else
    /// goes there.
    pub(super) fn free_field(&self, own: &str) -> Option<&FieldDefinition> {
        let field = self.subtype.field(as_identifier(own)?.as_str())?;
        (!self.filled.contains(field.name.as_str())).then_some(field)
    }

    /// What `field` takes of an entry's own values, if any.
    pub(super) fn takes(&self, field: &FieldDefinition) -> Option<CustomTo> {
        let name = field.name.to_string();
        match field.field_type.as_str() {
            "text" => Some(CustomTo::Words(Words::Plain {
                field: name,
                max: Some(max_length(field)),
            })),
            "long_text" | FORMATTED_TEXT => Some(CustomTo::Words(Words::Plain {
                field: name,
                max: None,
            })),
            _ => CustomTo::of(field),
        }
    }

    /// Whether a value of an entry may name another entry.
    fn names_entries(&self) -> bool {
        self.custom
            .values()
            .any(|place| matches!(place.to, CustomTo::Entry(_)))
    }

    /// Why an entry of the type cannot be a translation: its body is one for every language.
    fn one_body(&self) -> Option<&str> {
        [
            self.body.parts.as_ref().map(|(field, _)| field),
            self.body.markup.as_ref().map(|to| &to.field),
            self.body.text.as_ref(),
        ]
        .into_iter()
        .flatten()
        .find(|name| {
            self.subtype
                .field(name)
                .is_some_and(|field| !field.per_language)
        })
        .map(String::as_str)
    }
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

/// An entry that is the translation of another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Joined {
    /// The id of the original in the file.
    pub original: String,
    /// The language here.
    pub language: String,
}

/// Where an address leads that was no entry's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Lead {
    /// To the term with this id in the survey.
    Term(String),
    /// To a page here.
    Page(String),
}

/// An address of the old site that was no entry's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Other {
    pub path: String,
    /// What answered at it, for a person.
    pub title: String,
    /// What it is counted as.
    pub what: &'static str,
    pub lead: Lead,
}

/// Where everything goes, and what has no place.
#[derive(Debug, Clone, Default)]
pub(super) struct Places {
    pub types: BTreeMap<String, TypePlace>,
    pub sets: BTreeMap<String, SetPlace>,
    pub menus: BTreeMap<String, MenuPlace>,
    pub owners: BTreeMap<String, Owner>,
    pub anyone: Option<Owner>,
    /// Entries in a language the mapping file says `skip` for.
    pub skipped: BTreeSet<String>,
    /// Entries that are translations, by their id in the file.
    pub joined: BTreeMap<String, Joined>,
    /// Addresses that were no entry's, but for those of files.
    pub others: Vec<Other>,
    /// The addresses of files are kept too.
    pub file_addresses: bool,
    /// What is not brought and why, for a person.
    pub without: Vec<String>,
}

fn in_map(why: impl Into<String>) -> Error {
    Error::invalid("map", Text::plain(why))
}

impl Places {
    /// Where entry `id` of type `entry_type` goes, if it is brought.
    pub(super) fn of(&self, entry_type: &str, id: &str) -> Option<&TypePlace> {
        self.types
            .get(entry_type)
            .filter(|_| !self.skipped.contains(id))
    }

    /// Whether any entry may name any other: then what each became is kept at hand.
    pub(super) fn any_entry_named(&self) -> bool {
        !self.joined.is_empty() || self.types.values().any(TypePlace::names_entries)
    }
}

pub(super) const OF_TERMS: &str = "old addresses of terms";
pub(super) const OF_AUTHORS: &str = "old addresses of authors";
pub(super) const OF_DATES: &str = "old addresses of dates";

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

/// The longest line the text field `field` takes.
fn max_length(field: &FieldDefinition) -> usize {
    field.settings["max_length"]
        .as_u64()
        .and_then(|max| usize::try_from(max).ok())
        .unwrap_or(255)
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
    placing.languages().await?;
    placing.others().await?;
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
                max: Some(max_length(field)),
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
        let field_types = self.site.field_types();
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
            match self.type_place(&entry_type, subtype, staged, &to, &field_types)? {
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
        field_types: &Arc<FieldTypeRegistry>,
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
        // What the file names a field for goes before what would be put there by its name.
        let own: BTreeSet<String> = to
            .custom
            .values()
            .filter_map(|line| Some(line.mapping()?.field))
            .collect();
        let taken = |field: &FieldDefinition| {
            let name = field.name.as_str();
            own.contains(name)
                || body.markup.as_ref().is_some_and(|to| to.field == name)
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
            None => usual(&["image", "picture", "cover", "photo"], "image")
                .filter(|field| !own.contains(field.name.as_str())),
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
            None => subtype
                .field("parent")
                .filter(names_own_type)
                .filter(|field| !own.contains(field.name.as_str())),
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
                None => subtype
                    .fields
                    .iter()
                    .filter(|field| !own.contains(field.name.as_str()))
                    .find(holds),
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
        let mut custom = BTreeMap::new();
        let mut held: BTreeSet<String> = filled.clone();
        held.extend(excerpt.iter().map(|to| match to {
            Words::Plain { field, .. } => field.clone(),
            Words::Formatted(to) => to.field.clone(),
        }));
        held.extend(image.iter().chain(&parent).map(|f| f.name.to_string()));
        held.extend(terms.values().map(|field| field.name.to_string()));
        for (name, mapping) in &to.custom {
            let Some(mapping) = mapping.mapping() else {
                continue;
            };
            let line = format!("types.{}.custom.{}", shown(entry_type), shown(name));
            let field = subtype.field(&mapping.field).ok_or_else(|| {
                in_map(format!(
                    "{line}: `{}` has no field `{}`",
                    subtype.name,
                    shown(&mapping.field)
                ))
            })?;
            if !held.insert(field.name.to_string()) {
                return Err(in_map(format!(
                    "{line}: `{}` is filled from something else already",
                    field.name
                )));
            }
            if let Some(format) = &mapping.format
                && self.format_for(field, Some(format)).is_none()
            {
                return Err(in_map(format!(
                    "{line}.format: `{}` takes no text format `{}`",
                    field.name,
                    shown(format)
                )));
            }
            let to = self
                .words(field, mapping.format.as_deref())
                .map(CustomTo::Words)
                .or_else(|| CustomTo::of(field))
                .ok_or_else(|| {
                    in_map(format!(
                        "{line}: no value of an entry goes to a field like `{}` ({})",
                        field.name, field.field_type
                    ))
                })?;
            custom.insert(
                name.clone(),
                CustomPlace {
                    field: field.clone(),
                    to,
                    values: mapping.values,
                    types: Arc::clone(field_types),
                },
            );
        }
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
            custom,
            said: to.custom.keys().cloned().collect(),
            filled: held,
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

    /// Which entries are translations of others: those of one group, the one in the site's
    /// language first. Every other one comes as an item of its own, and why is said.
    async fn languages(&mut self) -> Result<()> {
        let settings = self.site.language_settings().await?;
        for (there, here) in &self.mapping.languages {
            if here != SKIP && settings.language(here).is_none() {
                return Err(in_map(format!(
                    "languages.{}: `{}` is no language of this site",
                    shown(there),
                    shown(here)
                )));
            }
        }
        let here = |entry: &EntryFacts| -> std::result::Result<String, String> {
            let there = entry
                .language
                .as_deref()
                .ok_or("the file does not say their language")?;
            match self.mapping.language(there) {
                Some(Some(code)) => Ok(code.to_owned()),
                // Said below, and none of them gets here.
                Some(None) => Err("their language is not brought".to_owned()),
                None => {
                    let code = there.replace('_', "-");
                    let known = [Some(code.as_str()), code.split('-').next()]
                        .into_iter()
                        .flatten()
                        .find(|code| settings.language(code).is_some());
                    known.map(str::to_owned).ok_or_else(|| {
                        format!(
                            "`{}` is no language of this site (add it, or name one under `languages`)",
                            shown(there)
                        )
                    })
                }
            }
        };
        let mut groups: BTreeMap<&str, Vec<&EntryFacts>> = BTreeMap::new();
        let mut alone: BTreeMap<String, u64> = BTreeMap::new();
        let mut skipped: BTreeMap<&str, Vec<&EntryFacts>> = BTreeMap::new();
        for entry in &self.survey.entries {
            if !self.places.types.contains_key(&entry.entry_type) {
                continue;
            }
            if let Some(language) = &entry.language
                && self.mapping.language(language) == Some(None)
            {
                skipped.entry(language).or_default().push(entry);
                continue;
            }
            match (&entry.group, &entry.language) {
                (Some(group), _) => groups.entry(group).or_default().push(entry),
                (None, Some(_)) => {
                    let why = "the file does not say what they are translations of";
                    *alone.entry(why.to_owned()).or_default() += 1;
                }
                (None, None) => {}
            }
        }
        let mut joined = BTreeMap::new();
        for entries in groups.into_values().filter(|entries| entries.len() > 1) {
            let first = entries
                .iter()
                .find(|entry| here(entry).is_ok_and(|code| code == settings.default));
            let Some(first) = first else {
                let why = "none of their group is in the site's language";
                *alone.entry(why.to_owned()).or_default() += entries.len() as u64;
                continue;
            };
            let mut taken = BTreeSet::from([settings.default.clone()]);
            for entry in entries.iter().filter(|entry| entry.id != first.id) {
                let place = self.places.types.get(&first.entry_type);
                let own = self.places.types.get(&entry.entry_type);
                let same = place
                    .zip(own)
                    .is_some_and(|(a, b)| a.subtype.name == b.subtype.name);
                let why = match here(entry) {
                    Err(why) => why,
                    Ok(_) if !same => "the original is of another type here".to_owned(),
                    Ok(code) if taken.contains(&code) => {
                        "their group holds another entry in the same language".to_owned()
                    }
                    Ok(code) => match place.and_then(TypePlace::one_body) {
                        Some(field) => format!(
                            "the field `{field}` holds one value for every language (give it one per language)"
                        ),
                        None => {
                            taken.insert(code.clone());
                            joined.insert(
                                entry.id.clone(),
                                Joined {
                                    original: first.id.clone(),
                                    language: code,
                                },
                            );
                            continue;
                        }
                    },
                };
                *alone.entry(why).or_default() += 1;
            }
        }
        for (language, entries) in skipped {
            self.places
                .skipped
                .extend(entries.iter().map(|entry| entry.id.clone()));
            self.without(format!(
                "{} entries in `{}`: the mapping file says `skip`",
                entries.len(),
                shown(language)
            ));
        }
        for (why, entries) in alone {
            self.without(format!(
                "that {entries} entries are written in a language or translate others: {why}; they come as items of their own"
            ));
        }
        self.places.joined = joined;
        Ok(())
    }

    /// The addresses of the old site that were no entry's, and where they lead here.
    async fn others(&mut self) -> Result<()> {
        let base = self.survey.site.path().to_owned();
        let to = &self.mapping.addresses;
        let mut others = Vec::new();

        for set in to.terms.keys() {
            if !self.survey.terms.values().any(|term| term.set == *set) {
                return Err(in_map(format!(
                    "addresses.terms.{}: the file has no terms of that set",
                    shown(set)
                )));
            }
        }
        for term in self.survey.terms.values() {
            if !self.places.sets.contains_key(&term.set) {
                continue;
            }
            let first = match self.mapping.term_addresses(&term.set) {
                Some(None) => continue,
                Some(Some(first)) => first.trim_matches('/').to_owned(),
                None if term.set == "post_tag" => "tag".to_owned(),
                None => term.set.clone(),
            };
            let mut parts = vec![term.slug.as_str()];
            let mut above = term.parent.as_deref();
            // A circle ends with the depth no real address has.
            while let Some(slug) = above.filter(|_| parts.len() < 20) {
                parts.push(slug);
                above = self
                    .survey
                    .terms
                    .get(&format!("{}/{slug}", term.set))
                    .and_then(|term| term.parent.as_deref());
            }
            parts.reverse();
            others.push(Other {
                path: format!("{base}/{first}/{}", parts.join("/")),
                title: plain_line(&term.name, 200),
                what: OF_TERMS,
                lead: Lead::Term(term.id()),
            });
        }

        let published = |entry: &&EntryFacts| entry.published && entry.entry_type == "post";
        if to.authors.as_deref() != Some(SKIP) {
            let listings = self.site.author_pages().await?;
            let page = match &to.authors {
                Some(named) => Some(
                    listings
                        .iter()
                        .find(|path| *path == named)
                        .ok_or_else(|| {
                            in_map(format!(
                                "addresses.authors: no listing at `{}` takes an author in its address",
                                shown(named)
                            ))
                        })?
                        .clone(),
                ),
                None => match listings.as_slice() {
                    [only] => Some(only.clone()),
                    _ => None,
                },
            };
            let wrote: BTreeSet<&String> = self
                .survey
                .entries
                .iter()
                .filter(published)
                .filter_map(|entry| entry.author.as_ref())
                .collect();
            let mut nowhere = 0;
            for login in wrote {
                match (&page, self.places.owners.get(login)) {
                    (Some(page), Some((id, _))) => others.push(Other {
                        path: format!("{base}/author/{}", author_slug(login)),
                        title: shown(login),
                        what: OF_AUTHORS,
                        lead: Lead::Page(format!("{page}/{id}")),
                    }),
                    _ => nowhere += 1,
                }
            }
            if nowhere > 0 {
                self.without(format!(
                    "the addresses of the pages of {nowhere} authors: each needs an account (`authors`) and a listing whose address takes an author (the only one, or `addresses.authors`)"
                ));
            }
        }

        let mut dates = BTreeSet::new();
        for day in self
            .survey
            .entries
            .iter()
            .filter(published)
            .filter_map(|entry| entry.day)
        {
            for form in ["%Y", "%Y/%m", "%Y/%m/%d"] {
                dates.insert(day.format(form).to_string());
            }
        }
        match to.dates.as_deref() {
            Some(SKIP) => {}
            Some(page) => {
                let page = self
                    .site
                    .page_path(page)
                    .map_err(|_| in_map("addresses.dates: the path of a page of this site"))?;
                others.extend(dates.into_iter().map(|date| Other {
                    path: format!("{base}/{date}"),
                    title: date,
                    what: OF_DATES,
                    lead: Lead::Page(page.clone()),
                }));
            }
            None if !dates.is_empty() => self.without(format!(
                "the addresses of {} years, months and days: no page here takes a date (name one that they all lead to under `addresses.dates`)",
                dates.len()
            )),
            None => {}
        }
        self.places.file_addresses = to.files.is_none();
        self.places.others = others;
        Ok(())
    }
}

/// The part of an author's address: their login name in lower case, what is no letter, digit,
/// `-` or `_` left out, spaces and dots as `-`.
fn author_slug(login: &str) -> String {
    let mut slug = String::new();
    for c in login.to_lowercase().chars() {
        match c {
            c if c.is_alphanumeric() || c == '_' => slug.push(c),
            ' ' | '.' | '-' if !slug.is_empty() && !slug.ends_with('-') => slug.push('-'),
            _ => {}
        }
    }
    slug.trim_end_matches('-').to_owned()
}
