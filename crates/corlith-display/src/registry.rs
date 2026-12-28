//! Presenters and inputs: what can show or edit each field type, with typed settings.
//!
//! Settings are data, parsed into a struct per presenter or input that refuses unknown keys
//! and checks every value: no setting is a template, markup, a class name, a style or a URL.
//! Compiled-in modules may register more ([`Registry::register_presenter`],
//! [`Registry::register_input`]); a presenter still yields only [`Node`]s, which the
//! frontend renders with its fixed components, and an input names one of the frontend's
//! fixed controls ([`Input::control`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::sync::{Arc, PoisonError, RwLock};

use corlith_core::{Error, Identifier, Message, Result, Text, msg};
use corlith_entity::{FieldDefinition, FormattedText};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::settings::{Setting, SettingKind};
use crate::tree::{Node, TimeStyle};

/// Characters of a teaser when a presentation does not say.
pub const DEFAULT_SUMMARY_CHARS: u32 = 300;

/// What settings may refer to that the registry cannot know itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsContext {
    /// The image renditions the site defines (`[media] renditions`).
    pub image_renditions: BTreeSet<String>,
}

/// One value being presented, and where it comes from.
#[derive(Debug, Clone, Copy)]
pub struct Presented<'a> {
    pub id: Uuid,
    pub field: &'a FieldDefinition,
    /// The value (one item of a multi-valued field).
    pub value: &'a Value,
    /// Its position among the field's values.
    pub index: usize,
}

/// Shows values of some field types as render tree nodes.
pub trait Presenter: Send + Sync + Debug {
    fn name(&self) -> &str;
    fn label(&self) -> &str;
    /// The field types it shows (a field's settings may narrow it further).
    fn field_types(&self) -> &[&str];
    /// Whether it can show `field`.
    fn applies_to(&self, field: &FieldDefinition) -> bool {
        let types = self.field_types();
        types.contains(&"*") || types.contains(&field.field_type.as_str())
    }
    /// Its settings, for the administration to offer a field each; `None` when it says
    /// nothing about them, and they are written as JSON.
    fn settings(&self) -> Option<Vec<Setting>> {
        None
    }
    /// Problems with `settings` (an object); empty when they are valid.
    fn validate_settings(&self, settings: &Value, context: &SettingsContext) -> Vec<Text>;
    /// The nodes of one value (none: nothing to show). `settings` passed validation.
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node>;
}

/// Edits values of some field types: one of the frontend's fixed controls.
pub trait Input: Send + Sync + Debug {
    fn name(&self) -> &str;
    fn label(&self) -> &str;
    fn field_types(&self) -> &[&str];
    fn applies_to(&self, field: &FieldDefinition) -> bool {
        let types = self.field_types();
        types.contains(&"*") || types.contains(&field.field_type.as_str())
    }
    /// The frontend control that renders it.
    fn control(&self) -> Control;
    /// As [`Presenter::settings`].
    fn settings(&self) -> Option<Vec<Setting>> {
        None
    }
    fn validate_settings(&self, settings: &Value, context: &SettingsContext) -> Vec<Text>;
}

/// The frontend's fixed set of controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    TextLine,
    TextArea,
    FormattedEditor,
    Number,
    Checkbox,
    DateTime,
    Select,
    Radios,
    ReferenceSearch,
    TermSelect,
    TermAutocomplete,
    Upload,
    Json,
    /// The composition editor (`composition` fields).
    Composer,
}

/// What the admin needs to offer a presenter or an input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub name: String,
    pub label: String,
    pub field_types: Vec<String>,
    /// For inputs: the frontend control.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub control: Option<Control>,
}

/// Every presenter and input, by name.
#[derive(Debug, Default)]
pub struct Registry {
    presenters: RwLock<BTreeMap<String, Arc<dyn Presenter>>>,
    inputs: RwLock<BTreeMap<String, Arc<dyn Input>>>,
}

impl Registry {
    /// The built-in presenters and inputs.
    pub fn new() -> Self {
        let registry = Self::default();
        for presenter in builtin_presenters() {
            // Built-in names are distinct identifiers (a test proves it).
            let _ = registry.register_presenter(presenter);
        }
        for input in builtin_inputs() {
            let _ = registry.register_input(input);
        }
        registry
    }

    /// Add a presenter; its name must be an identifier not taken yet.
    pub fn register_presenter(&self, presenter: Arc<dyn Presenter>) -> Result<()> {
        let name = Identifier::new(presenter.name())?.to_string();
        let mut presenters = self
            .presenters
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        if presenters.contains_key(&name) {
            return Err(Error::conflict(format!(
                "presenter `{name}` already exists"
            )));
        }
        presenters.insert(name, presenter);
        Ok(())
    }

    /// Add an input; its name must be an identifier not taken yet.
    pub fn register_input(&self, input: Arc<dyn Input>) -> Result<()> {
        let name = Identifier::new(input.name())?.to_string();
        let mut inputs = self.inputs.write().unwrap_or_else(PoisonError::into_inner);
        if inputs.contains_key(&name) {
            return Err(Error::conflict(format!("input `{name}` already exists")));
        }
        inputs.insert(name, input);
        Ok(())
    }

    pub fn presenter(&self, name: &str) -> Option<Arc<dyn Presenter>> {
        self.presenters
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    pub fn input(&self, name: &str) -> Option<Arc<dyn Input>> {
        self.inputs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    /// The presenter a field gets when nobody chose one: the first built-in default for
    /// its type, else any that applies.
    pub fn default_presenter(&self, field: &FieldDefinition) -> Option<Arc<dyn Presenter>> {
        let preferred = match field.field_type.as_str() {
            "formatted_text" => "formatted",
            "integer" | "decimal" => "number",
            "boolean" => "yes_no",
            "datetime" => "date_time",
            "url" => "link",
            "email" => "email_link",
            "entity_reference" => "reference_label",
            "image" => "image",
            "file" => "file_link",
            "json" => "code",
            "composition" => "composition",
            _ => "plain",
        };
        self.presenter(preferred)
            .filter(|presenter| presenter.applies_to(field))
            .or_else(|| self.presenter("code"))
    }

    /// The input a field gets when nobody chose one.
    pub fn default_input(&self, field: &FieldDefinition) -> Option<Arc<dyn Input>> {
        let preferred = match field.field_type.as_str() {
            "text" | "email" | "url" => "text_line",
            "long_text" => "text_area",
            "formatted_text" => "formatted_editor",
            "integer" | "decimal" => "number",
            "boolean" => "checkbox",
            "datetime" => "date_time",
            "list" => "select",
            "entity_reference" => "reference_search",
            "file" | "image" => "upload",
            "composition" => "composer",
            _ => "json",
        };
        self.input(preferred)
            .filter(|input| input.applies_to(field))
            .or_else(|| self.input("json"))
    }

    /// The presenters that can show `field`, by name.
    pub fn presenters_for(&self, field: &FieldDefinition) -> Vec<String> {
        self.presenters
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|presenter| presenter.applies_to(field))
            .map(|presenter| presenter.name().to_owned())
            .collect()
    }

    /// The inputs that can edit `field`, by name.
    pub fn inputs_for(&self, field: &FieldDefinition) -> Vec<String> {
        self.inputs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|input| input.applies_to(field))
            .map(|input| input.name().to_owned())
            .collect()
    }

    /// Every presenter, for the admin.
    pub fn presenter_choices(&self) -> Vec<Choice> {
        self.presenters
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|presenter| Choice {
                name: presenter.name().to_owned(),
                label: presenter.label().to_owned(),
                field_types: presenter
                    .field_types()
                    .iter()
                    .map(|t| (*t).to_owned())
                    .collect(),
                control: None,
            })
            .collect()
    }

    /// Every input, for the admin.
    pub fn input_choices(&self) -> Vec<Choice> {
        self.inputs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|input| Choice {
                name: input.name().to_owned(),
                label: input.label().to_owned(),
                field_types: input
                    .field_types()
                    .iter()
                    .map(|t| (*t).to_owned())
                    .collect(),
                control: Some(input.control()),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

/// Parse `settings` (an object; `null` means defaults) into `S`, or say why not.
pub fn parse<S: DeserializeOwned + Default>(settings: &Value) -> std::result::Result<S, Text> {
    match settings {
        Value::Null => Ok(S::default()),
        Value::Object(_) => serde_json::from_value(settings.clone()).map_err(|error| {
            Text::from(msg!("display-settings-invalid", detail = error.to_string()))
        }),
        _ => Err(msg!("display-settings-not-object").into()),
    }
}

fn checked<S: DeserializeOwned + Default>(
    settings: &Value,
    check: impl FnOnce(S) -> Vec<Text>,
) -> Vec<Text> {
    match parse(settings) {
        Ok(parsed) => check(parsed),
        Err(problem) => vec![problem],
    }
}

/// A short plain-text setting: problems, if any.
fn text_setting(name: &str, text: &str, max: usize) -> Option<Text> {
    use crate::text::Refusal;
    crate::text::refuse(text, max).err().map(|refusal| {
        Text::from(match refusal {
            Refusal::Hidden(code) => {
                msg!("display-setting-hidden-character", name = name, code = code)
            }
            Refusal::TooLong => msg!("display-setting-too-long", name = name, max = max),
        })
    })
}

fn range<T: PartialOrd + std::fmt::Display>(name: &str, value: T, min: T, max: T) -> Option<Text> {
    (value < min || value > max).then(|| {
        msg!(
            "display-setting-range",
            name = name,
            min = min.to_string(),
            max = max.to_string()
        )
        .into()
    })
}

// The bounds the checks below use and the descriptions tell.
const PLAIN_CHARS: (u32, u32) = (1, 10_000);
const SUMMARY_CHARS: (u32, u32) = (50, 5_000);
const DECIMALS: (u8, u8) = (0, 10);
const AFFIX_CHARS: usize = 16;
const WORD_CHARS: usize = 64;
const LINK_TEXT_CHARS: usize = 128;
const PLACEHOLDER_CHARS: usize = 128;
const ROWS: (u8, u8) = (2, 40);

fn integer(
    name: &'static str,
    label: Message,
    help: Message,
    (min, max): (u32, u32),
    default: Option<u32>,
) -> Setting {
    Setting::new(
        name,
        label,
        help,
        SettingKind::Integer { min, max, default },
    )
}

fn plain_text(
    name: &'static str,
    label: Message,
    help: Message,
    max: usize,
    default: &'static str,
) -> Setting {
    Setting::new(name, label, help, SettingKind::Text { max, default })
}

fn flag(name: &'static str, label: Message, help: Message, default: bool) -> Setting {
    Setting::new(name, label, help, SettingKind::Boolean { default })
}

fn placeholder_setting() -> Setting {
    plain_text(
        "placeholder",
        msg!("display-setting-placeholder"),
        msg!("display-setting-placeholder-help"),
        PLACEHOLDER_CHARS,
        "",
    )
}

fn rows_setting() -> Setting {
    integer(
        "rows",
        msg!("display-setting-rows"),
        msg!("display-setting-rows-help"),
        (ROWS.0.into(), ROWS.1.into()),
        None,
    )
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoSettings {}

fn no_settings(settings: &Value) -> Vec<Text> {
    checked(settings, |NoSettings {}| Vec::new())
}

// ---------------------------------------------------------------------------------------
// Presenters
// ---------------------------------------------------------------------------------------

/// The built-in presenters.
fn builtin_presenters() -> Vec<Arc<dyn Presenter>> {
    vec![
        Arc::new(Plain),
        Arc::new(Formatted),
        Arc::new(FormattedSummary),
        Arc::new(Number),
        Arc::new(YesNo),
        Arc::new(DateTime),
        Arc::new(Link),
        Arc::new(EmailLink),
        Arc::new(ReferenceLabel),
        Arc::new(Image),
        Arc::new(FileLink),
        Arc::new(Code),
    ]
}

/// Text as text: `max_chars` (1–10000) trims it at a word with an ellipsis.
#[derive(Debug)]
struct Plain;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlainSettings {
    max_chars: Option<u32>,
}

impl Presenter for Plain {
    fn name(&self) -> &str {
        "plain"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![integer(
            "max_chars",
            msg!("display-setting-max-chars"),
            msg!("display-setting-max-chars-help"),
            PLAIN_CHARS,
            None,
        )])
    }
    fn label(&self) -> &str {
        "Plain text"
    }
    fn field_types(&self) -> &[&str] {
        &["text", "long_text", "list", "email", "url"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: PlainSettings| {
            s.max_chars
                .and_then(|max| range("max_chars", max, PLAIN_CHARS.0, PLAIN_CHARS.1))
                .into_iter()
                .collect()
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let Some(text) = value.value.as_str() else {
            return Vec::new();
        };
        let s: PlainSettings = parse(settings).unwrap_or_default();
        let text = match s.max_chars {
            Some(max) => crate::text::trimmed(text, max as usize),
            None => text.to_owned(),
        };
        vec![Node::Text {
            text,
            multiline: value.field.field_type.as_str() == "long_text",
        }]
    }
}

/// Formatted text, rendered by its text format (sanitised by the server).
#[derive(Debug)]
struct Formatted;

impl Presenter for Formatted {
    fn name(&self) -> &str {
        "formatted"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
    }
    fn label(&self) -> &str {
        "Formatted text"
    }
    fn field_types(&self) -> &[&str] {
        &["formatted_text"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        no_settings(settings)
    }
    fn present(&self, value: Presented<'_>, _settings: &Value) -> Vec<Node> {
        markup(value, None)
    }
}

/// A teaser of formatted text: `max_chars` (50–5000, default 300).
#[derive(Debug)]
struct FormattedSummary;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SummarySettings {
    max_chars: Option<u32>,
}

impl Presenter for FormattedSummary {
    fn name(&self) -> &str {
        "formatted_summary"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![integer(
            "max_chars",
            msg!("display-setting-max-chars"),
            msg!("display-setting-summary-chars-help"),
            SUMMARY_CHARS,
            Some(DEFAULT_SUMMARY_CHARS),
        )])
    }
    fn label(&self) -> &str {
        "Formatted text, shortened"
    }
    fn field_types(&self) -> &[&str] {
        &["formatted_text"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: SummarySettings| {
            s.max_chars
                .and_then(|max| range("max_chars", max, SUMMARY_CHARS.0, SUMMARY_CHARS.1))
                .into_iter()
                .collect()
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: SummarySettings = parse(settings).unwrap_or_default();
        markup(value, Some(s.max_chars.unwrap_or(DEFAULT_SUMMARY_CHARS)))
    }
}

fn markup(value: Presented<'_>, summary: Option<u32>) -> Vec<Node> {
    if FormattedText::from_value(value.value).is_none() {
        return Vec::new();
    }
    let field = value.field.name.as_str();
    vec![Node::Markup {
        key: Node::markup_key(value.id, field, value.index, summary),
        field: field.to_owned(),
        index: value.index,
        summary,
    }]
}

/// Numbers: `decimals` (0–10), `thousands` (group digits, default on), `prefix` and
/// `suffix` (plain text, at most 16 characters each).
#[derive(Debug)]
struct Number;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct NumberSettings {
    decimals: Option<u8>,
    thousands: bool,
    prefix: String,
    suffix: String,
}

impl Default for NumberSettings {
    fn default() -> Self {
        Self {
            decimals: None,
            thousands: true,
            prefix: String::new(),
            suffix: String::new(),
        }
    }
}

/// `number` as text with `decimals` places (as many as it has when `None`) and, when
/// `thousands`, digits grouped by threes with commas.
pub fn format_number(number: f64, decimals: Option<u8>, thousands: bool) -> String {
    let text = match decimals {
        Some(places) => format!("{number:.prec$}", prec = usize::from(places)),
        None => number.to_string(),
    };
    if !thousands {
        return text;
    }
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let mut grouped = String::new();
    for (position, digit) in whole.chars().enumerate() {
        if position > 0 && (whole.len() - position) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

impl Presenter for Number {
    fn name(&self) -> &str {
        "number"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![
            integer(
                "decimals",
                msg!("display-setting-decimals"),
                msg!("display-setting-decimals-help"),
                (DECIMALS.0.into(), DECIMALS.1.into()),
                None,
            ),
            flag(
                "thousands",
                msg!("display-setting-thousands"),
                msg!("display-setting-thousands-help"),
                NumberSettings::default().thousands,
            ),
            plain_text(
                "prefix",
                msg!("display-setting-prefix"),
                msg!("display-setting-prefix-help"),
                AFFIX_CHARS,
                "",
            ),
            plain_text(
                "suffix",
                msg!("display-setting-suffix"),
                msg!("display-setting-suffix-help"),
                AFFIX_CHARS,
                "",
            ),
        ])
    }
    fn label(&self) -> &str {
        "Number"
    }
    fn field_types(&self) -> &[&str] {
        &["integer", "decimal"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: NumberSettings| {
            [
                s.decimals
                    .and_then(|d| range("decimals", d, DECIMALS.0, DECIMALS.1)),
                text_setting("prefix", &s.prefix, AFFIX_CHARS),
                text_setting("suffix", &s.suffix, AFFIX_CHARS),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: NumberSettings = parse(settings).unwrap_or_default();
        let text = match (value.value.as_i64(), value.value.as_f64()) {
            (Some(whole), _) if s.decimals.is_none() => {
                format_number(whole as f64, Some(0), s.thousands)
            }
            (_, Some(number)) => format_number(number, s.decimals, s.thousands),
            _ => return Vec::new(),
        };
        vec![Node::Text {
            text: format!("{}{text}{}", s.prefix, s.suffix),
            multiline: false,
        }]
    }
}

const YES: &str = "Yes";
const NO: &str = "No";

/// Booleans as words: `true_label`, `false_label` (plain text, at most 64 characters).
#[derive(Debug)]
struct YesNo;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct YesNoSettings {
    true_label: String,
    false_label: String,
}

impl Default for YesNoSettings {
    fn default() -> Self {
        Self {
            true_label: YES.to_owned(),
            false_label: NO.to_owned(),
        }
    }
}

impl Presenter for YesNo {
    fn name(&self) -> &str {
        "yes_no"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![
            plain_text(
                "true_label",
                msg!("display-setting-true-label"),
                msg!("display-setting-true-label-help"),
                WORD_CHARS,
                YES,
            ),
            plain_text(
                "false_label",
                msg!("display-setting-false-label"),
                msg!("display-setting-false-label-help"),
                WORD_CHARS,
                NO,
            ),
        ])
    }
    fn label(&self) -> &str {
        "Yes or no"
    }
    fn field_types(&self) -> &[&str] {
        &["boolean"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: YesNoSettings| {
            [
                text_setting("true_label", &s.true_label, WORD_CHARS),
                text_setting("false_label", &s.false_label, WORD_CHARS),
            ]
            .into_iter()
            .flatten()
            .collect()
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: YesNoSettings = parse(settings).unwrap_or_default();
        match value.value.as_bool() {
            Some(true) => vec![Node::Text {
                text: s.true_label,
                multiline: false,
            }],
            Some(false) => vec![Node::Text {
                text: s.false_label,
                multiline: false,
            }],
            None => Vec::new(),
        }
    }
}

/// Points in time: `style` `date`, `date_time` (default) or `relative`.
#[derive(Debug)]
struct DateTime;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct DateTimeSettings {
    #[serde(default)]
    style: TimeStyle,
}

impl Presenter for DateTime {
    fn name(&self) -> &str {
        "date_time"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![Setting::new(
            "style",
            msg!("display-setting-time-style"),
            msg!("display-setting-time-style-help"),
            SettingKind::Choice {
                choices: vec![
                    ("date", msg!("display-setting-time-style-date")),
                    ("date_time", msg!("display-setting-time-style-date-time")),
                    ("relative", msg!("display-setting-time-style-relative")),
                ],
                default: "date_time",
            },
        )])
    }
    fn label(&self) -> &str {
        "Date and time"
    }
    fn field_types(&self) -> &[&str] {
        &["datetime"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |_: DateTimeSettings| Vec::new())
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: DateTimeSettings = parse(settings).unwrap_or_default();
        match value
            .value
            .as_str()
            .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        {
            Some(at) => vec![Node::Time {
                datetime: corlith_entity::canonical_datetime(&at.with_timezone(&chrono::Utc)),
                style: s.style,
            }],
            None => Vec::new(),
        }
    }
}

/// Links to other sites: `text` (plain text, at most 128 characters; default the address).
/// Only absolute `http(s)` addresses become links; anything else is not shown.
#[derive(Debug)]
struct Link;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkSettings {
    #[serde(default)]
    text: String,
}

/// Whether `href` is an absolute `http(s)` URL with a host and no characters a link
/// must not carry (whitespace, controls): the same rule as the `url` field type.
pub fn is_web_address(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|rest| {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        !host.is_empty() && !host.starts_with(':')
    }) && href.len() <= 2048
        && !href.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl Presenter for Link {
    fn name(&self) -> &str {
        "link"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![plain_text(
            "text",
            msg!("display-setting-link-text"),
            msg!("display-setting-link-text-help"),
            LINK_TEXT_CHARS,
            "",
        )])
    }
    fn label(&self) -> &str {
        "Link"
    }
    fn field_types(&self) -> &[&str] {
        &["url"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: LinkSettings| {
            text_setting("text", &s.text, LINK_TEXT_CHARS)
                .into_iter()
                .collect()
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: LinkSettings = parse(settings).unwrap_or_default();
        match value.value.as_str().filter(|href| is_web_address(href)) {
            Some(href) => vec![Node::Link {
                href: href.to_owned(),
                text: if s.text.trim().is_empty() {
                    href.to_owned()
                } else {
                    s.text
                },
            }],
            None => Vec::new(),
        }
    }
}

/// Email addresses as `mailto:` links.
#[derive(Debug)]
struct EmailLink;

impl Presenter for EmailLink {
    fn name(&self) -> &str {
        "email_link"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
    }
    fn label(&self) -> &str {
        "Email link"
    }
    fn field_types(&self) -> &[&str] {
        &["email"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        no_settings(settings)
    }
    fn present(&self, value: Presented<'_>, _settings: &Value) -> Vec<Node> {
        match value.value.as_str() {
            Some(address) if !address.chars().any(|c| c.is_whitespace() || c.is_control()) => {
                vec![Node::Email {
                    address: address.to_owned(),
                }]
            }
            _ => Vec::new(),
        }
    }
}

/// Referenced items by title: `link` (to the item's page; default on). The server fills
/// the title only for items the viewer may see and removes the others.
#[derive(Debug)]
struct ReferenceLabel;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct ReferenceSettings {
    link: bool,
}

impl Default for ReferenceSettings {
    fn default() -> Self {
        Self { link: true }
    }
}

impl Presenter for ReferenceLabel {
    fn name(&self) -> &str {
        "reference_label"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![flag(
            "link",
            msg!("display-setting-link"),
            msg!("display-setting-link-help"),
            ReferenceSettings::default().link,
        )])
    }
    fn label(&self) -> &str {
        "Title of the referenced item"
    }
    fn field_types(&self) -> &[&str] {
        &["entity_reference"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |_: ReferenceSettings| Vec::new())
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: ReferenceSettings = parse(settings).unwrap_or_default();
        let target = value
            .field
            .settings
            .get("target_type")
            .and_then(Value::as_str);
        match (
            target,
            value.value.as_str().and_then(|id| Uuid::parse_str(id).ok()),
        ) {
            (Some(entity_type), Some(id)) => vec![Node::Item {
                entity_type: entity_type.to_owned(),
                id,
                title: String::new(),
                link: s.link,
            }],
            _ => Vec::new(),
        }
    }
}

/// Images: `rendition` (one of the site's image renditions; none: the original).
#[derive(Debug)]
struct Image;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImageSettings {
    rendition: Option<String>,
}

/// The `{file_id, alt, title}` of a stored file or image value.
#[derive(Debug, Deserialize)]
struct StoredFile {
    file_id: Uuid,
    #[serde(default)]
    alt: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

fn stored_file(value: &Value) -> Option<StoredFile> {
    serde_json::from_value(value.clone()).ok()
}

impl Presenter for Image {
    fn name(&self) -> &str {
        "image"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![Setting::new(
            "rendition",
            msg!("display-setting-rendition"),
            msg!("display-setting-rendition-help"),
            SettingKind::ImageRendition,
        )])
    }
    fn label(&self) -> &str {
        "Image"
    }
    fn field_types(&self) -> &[&str] {
        &["image"]
    }
    fn validate_settings(&self, settings: &Value, context: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: ImageSettings| match s.rendition {
            Some(rendition) if !context.image_renditions.contains(&rendition) => {
                vec![msg!("display-no-image-rendition", rendition = rendition).into()]
            }
            _ => Vec::new(),
        })
    }
    fn present(&self, value: Presented<'_>, settings: &Value) -> Vec<Node> {
        let s: ImageSettings = parse(settings).unwrap_or_default();
        match stored_file(value.value) {
            Some(file) => vec![Node::Image {
                file: file.file_id,
                rendition: s.rendition,
                alt: file.alt.unwrap_or_default(),
                title: file.title,
            }],
            None => Vec::new(),
        }
    }
}

/// Files (and images) as download links.
#[derive(Debug)]
struct FileLink;

impl Presenter for FileLink {
    fn name(&self) -> &str {
        "file_link"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
    }
    fn label(&self) -> &str {
        "Download link"
    }
    fn field_types(&self) -> &[&str] {
        &["file", "image"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        no_settings(settings)
    }
    fn present(&self, value: Presented<'_>, _settings: &Value) -> Vec<Node> {
        stored_file(value.value)
            .map(|file| Node::File { file: file.file_id })
            .into_iter()
            .collect()
    }
}

/// Any value as preformatted JSON text (the fallback for every type).
#[derive(Debug)]
struct Code;

impl Presenter for Code {
    fn name(&self) -> &str {
        "code"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
    }
    fn label(&self) -> &str {
        "Raw value"
    }
    fn field_types(&self) -> &[&str] {
        &["*"]
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        no_settings(settings)
    }
    fn present(&self, value: Presented<'_>, _settings: &Value) -> Vec<Node> {
        let text = match value.value {
            Value::String(text) => text.clone(),
            other => serde_json::to_string_pretty(other).unwrap_or_default(),
        };
        vec![Node::Code { text }]
    }
}

// ---------------------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------------------

fn builtin_inputs() -> Vec<Arc<dyn Input>> {
    vec![
        Arc::new(TextLine),
        Arc::new(simple(
            "text_area",
            "Text area",
            &["long_text"],
            Control::TextArea,
            Kind::Rows,
        )),
        Arc::new(simple(
            "formatted_editor",
            "Formatted text editor",
            &["formatted_text"],
            Control::FormattedEditor,
            Kind::Rows,
        )),
        Arc::new(simple(
            "number",
            "Number",
            &["integer", "decimal"],
            Control::Number,
            Kind::Placeholder,
        )),
        Arc::new(simple(
            "checkbox",
            "Checkbox",
            &["boolean"],
            Control::Checkbox,
            Kind::None,
        )),
        Arc::new(simple(
            "date_time",
            "Date and time",
            &["datetime"],
            Control::DateTime,
            Kind::None,
        )),
        Arc::new(simple(
            "select",
            "Drop-down list",
            &["list"],
            Control::Select,
            Kind::None,
        )),
        Arc::new(simple(
            "radios",
            "Radio buttons",
            &["list"],
            Control::Radios,
            Kind::None,
        )),
        Arc::new(simple(
            "reference_search",
            "Search by title",
            &["entity_reference"],
            Control::ReferenceSearch,
            Kind::None,
        )),
        Arc::new(TermSelect),
        Arc::new(TermAutocomplete),
        Arc::new(simple(
            "upload",
            "File upload",
            &["file", "image"],
            Control::Upload,
            Kind::None,
        )),
        Arc::new(simple(
            "json",
            "Raw JSON",
            &["*"],
            Control::Json,
            Kind::None,
        )),
    ]
}

/// Which settings a [`Simple`] input takes.
#[derive(Debug, Clone, Copy)]
enum Kind {
    None,
    /// `rows` (2–40).
    Rows,
    /// `placeholder` (plain text, at most 128 characters).
    Placeholder,
}

#[derive(Debug)]
struct Simple {
    name: &'static str,
    label: &'static str,
    field_types: &'static [&'static str],
    control: Control,
    kind: Kind,
}

fn simple(
    name: &'static str,
    label: &'static str,
    field_types: &'static [&'static str],
    control: Control,
    kind: Kind,
) -> Simple {
    Simple {
        name,
        label,
        field_types,
        control,
        kind,
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RowsSettings {
    rows: Option<u8>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceholderSettings {
    #[serde(default)]
    placeholder: String,
}

impl Input for Simple {
    fn name(&self) -> &str {
        self.name
    }
    fn label(&self) -> &str {
        self.label
    }
    fn field_types(&self) -> &[&str] {
        self.field_types
    }
    fn control(&self) -> Control {
        self.control
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(match self.kind {
            Kind::None => Vec::new(),
            Kind::Rows => vec![rows_setting()],
            Kind::Placeholder => vec![placeholder_setting()],
        })
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        match self.kind {
            Kind::None => no_settings(settings),
            Kind::Rows => checked(settings, |s: RowsSettings| {
                s.rows
                    .and_then(|rows| range("rows", rows, ROWS.0, ROWS.1))
                    .into_iter()
                    .collect()
            }),
            Kind::Placeholder => checked(settings, |s: PlaceholderSettings| {
                text_setting("placeholder", &s.placeholder, PLACEHOLDER_CHARS)
                    .into_iter()
                    .collect()
            }),
        }
    }
}

/// One line of text: `placeholder`.
#[derive(Debug)]
struct TextLine;

impl Input for TextLine {
    fn name(&self) -> &str {
        "text_line"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![placeholder_setting()])
    }
    fn label(&self) -> &str {
        "Text line"
    }
    fn field_types(&self) -> &[&str] {
        &["text", "email", "url"]
    }
    fn control(&self) -> Control {
        Control::TextLine
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |s: PlaceholderSettings| {
            text_setting("placeholder", &s.placeholder, PLACEHOLDER_CHARS)
                .into_iter()
                .collect()
        })
    }
}

/// Whether `field` references terms.
pub fn references_terms(field: &FieldDefinition) -> bool {
    field.field_type.as_str() == "entity_reference"
        && field.settings.get("target_type").and_then(Value::as_str) == Some("term")
}

/// Terms picked from their tree (a list, or check boxes for several).
#[derive(Debug)]
struct TermSelect;

impl Input for TermSelect {
    fn name(&self) -> &str {
        "term_select"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(Vec::new())
    }
    fn label(&self) -> &str {
        "Pick from the term tree"
    }
    fn field_types(&self) -> &[&str] {
        &["entity_reference"]
    }
    fn applies_to(&self, field: &FieldDefinition) -> bool {
        references_terms(field)
    }
    fn control(&self) -> Control {
        Control::TermSelect
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        no_settings(settings)
    }
}

/// Terms typed by name with suggestions: `create_new` lets an editor who may create terms
/// in the term set add one by typing its name.
#[derive(Debug)]
struct TermAutocomplete;

/// The settings of `term_autocomplete`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TermAutocompleteSettings {
    #[serde(default)]
    pub create_new: bool,
}

impl Input for TermAutocomplete {
    fn name(&self) -> &str {
        "term_autocomplete"
    }
    fn settings(&self) -> Option<Vec<Setting>> {
        Some(vec![flag(
            "create_new",
            msg!("display-setting-create-new"),
            msg!("display-setting-create-new-help"),
            false,
        )])
    }
    fn label(&self) -> &str {
        "Type term names"
    }
    fn field_types(&self) -> &[&str] {
        &["entity_reference"]
    }
    fn applies_to(&self, field: &FieldDefinition) -> bool {
        references_terms(field)
    }
    fn control(&self) -> Control {
        Control::TermAutocomplete
    }
    fn validate_settings(&self, settings: &Value, _: &SettingsContext) -> Vec<Text> {
        checked(settings, |_: TermAutocompleteSettings| Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use corlith_entity::FieldTypeRegistry;
    use serde_json::json;

    use super::*;

    fn name(text: &str) -> Identifier {
        Identifier::new(text).expect("name")
    }

    fn field(field_type: &str) -> FieldDefinition {
        FieldDefinition::new(name("f"), "F", name(field_type))
    }

    fn present(
        presenter: &str,
        field: &FieldDefinition,
        value: Value,
        settings: Value,
    ) -> Vec<Node> {
        let registry = Registry::new();
        let presenter = registry.presenter(presenter).expect("presenter");
        assert!(
            presenter
                .validate_settings(&settings, &SettingsContext::default())
                .is_empty()
        );
        presenter.present(
            Presented {
                id: Uuid::nil(),
                field,
                value: &value,
                index: 0,
            },
            &settings,
        )
    }

    #[test]
    fn every_field_type_has_a_default_presenter_and_input() {
        let registry = Registry::new();
        let types = FieldTypeRegistry::new();
        for field_type in
            types
                .names()
                .into_iter()
                .chain(["file".into(), "image".into(), "color".into()])
        {
            let definition = field(&field_type);
            let presenter = registry.default_presenter(&definition).expect("presenter");
            assert!(presenter.applies_to(&definition), "{field_type}");
            let input = registry.default_input(&definition).expect("input");
            assert!(input.applies_to(&definition), "{field_type}");
            assert!(!registry.presenters_for(&definition).is_empty());
            assert!(!registry.inputs_for(&definition).is_empty());
        }
        assert_eq!(registry.presenter_choices().len(), 12);
        assert_eq!(registry.input_choices().len(), 13);
        // Names are taken once.
        assert!(registry.register_presenter(Arc::new(Plain)).is_err());
        assert!(registry.register_input(Arc::new(TextLine)).is_err());
    }

    #[test]
    fn settings_are_typed_and_refuse_markup_templates_and_unknown_keys() {
        let registry = Registry::new();
        let context = SettingsContext {
            image_renditions: ["thumbnail".to_owned()].into(),
        };
        let check = |kind: &str, name: &str, settings: Value| -> Vec<Text> {
            match kind {
                "presenter" => registry
                    .presenter(name)
                    .expect("presenter")
                    .validate_settings(&settings, &context),
                _ => registry
                    .input(name)
                    .expect("input")
                    .validate_settings(&settings, &context),
            }
        };
        for (kind, name, settings) in [
            ("presenter", "plain", json!({ "max_chars": 20 })),
            (
                "presenter",
                "number",
                json!({ "decimals": 2, "prefix": "$", "thousands": false }),
            ),
            (
                "presenter",
                "yes_no",
                json!({ "true_label": "On", "false_label": "Off" }),
            ),
            ("presenter", "date_time", json!({ "style": "relative" })),
            ("presenter", "image", json!({ "rendition": "thumbnail" })),
            ("presenter", "link", json!({ "text": "Visit" })),
            ("presenter", "reference_label", json!({ "link": false })),
            ("input", "text_area", json!({ "rows": 10 })),
            ("input", "term_autocomplete", json!({ "create_new": true })),
            ("input", "text_line", Value::Null),
        ] {
            assert!(
                check(kind, name, settings.clone()).is_empty(),
                "{name} {settings}"
            );
        }
        for (kind, name, settings) in [
            (
                "presenter",
                "plain",
                json!({ "template": "<b>{{ value }}</b>" }),
            ),
            ("presenter", "plain", json!({ "max_chars": 0 })),
            ("presenter", "formatted", json!({ "html": "<script>" })),
            ("presenter", "number", json!({ "prefix": "\u{202E}" })),
            ("presenter", "number", json!({ "suffix": "x".repeat(17) })),
            ("presenter", "date_time", json!({ "style": "%Y" })),
            ("presenter", "image", json!({ "rendition": "huge" })),
            (
                "presenter",
                "link",
                json!({ "href": "javascript:alert(1)" }),
            ),
            ("presenter", "yes_no", json!({ "true_label": "a\u{0000}" })),
            ("input", "text_area", json!({ "rows": 400 })),
            ("input", "checkbox", json!({ "class": "x" })),
            ("input", "text_line", json!("not an object")),
        ] {
            assert!(
                !check(kind, name, settings.clone()).is_empty(),
                "{name} {settings}"
            );
        }
    }

    #[test]
    fn presenters_yield_nodes_never_markup() {
        let text = present("plain", &field("long_text"), json!("a\nb <b>"), json!({}));
        assert_eq!(
            text,
            [Node::Text {
                text: "a\nb <b>".into(),
                multiline: true
            }]
        );
        assert_eq!(
            present("number", &field("integer"), json!(1234567), json!({})),
            [Node::Text {
                text: "1,234,567".into(),
                multiline: false
            }]
        );
        assert_eq!(format_number(-1234.5, Some(2), true), "-1,234.50");
        assert_eq!(format_number(0.25, None, true), "0.25");
        assert_eq!(format_number(999.0, Some(0), true), "999");
        assert!(present("yes_no", &field("boolean"), json!("true"), json!({})).is_empty());
        // Only web addresses become links.
        assert!(
            present(
                "link",
                &field("url"),
                json!("javascript:alert(1)"),
                json!({})
            )
            .is_empty()
        );
        assert!(present("link", &field("url"), json!("https://x .org"), json!({})).is_empty());
        assert_eq!(
            present(
                "link",
                &field("url"),
                json!("https://example.org/a"),
                json!({ "text": "Ex" })
            ),
            [Node::Link {
                href: "https://example.org/a".into(),
                text: "Ex".into()
            }]
        );
        // A formatted-text value becomes a reference to the server's sanitised rendering.
        let nodes = present(
            "formatted",
            &field("formatted_text"),
            json!({ "value": "<script>x</script>", "format": "basic" }),
            json!({}),
        );
        assert!(matches!(&nodes[..], [Node::Markup { summary: None, .. }]));
        assert!(
            present(
                "formatted",
                &field("formatted_text"),
                json!({ "safe_html": "<b>" }),
                json!({})
            )
            .is_empty()
        );
        let reference = FieldDefinition::new(name("tags"), "Tags", name("entity_reference"))
            .settings(json!({ "target_type": "term" }));
        let id = Uuid::now_v7();
        assert!(matches!(
            &present("reference_label", &reference, json!(id.to_string()), json!({}))[..],
            [Node::Item { title, link: true, .. }] if title.is_empty()
        ));
        let image = present(
            "image",
            &field("image"),
            json!({ "file_id": id, "alt": "A cat" }),
            json!({}),
        );
        assert_eq!(
            image,
            [Node::Image {
                file: id,
                rendition: None,
                alt: "A cat".into(),
                title: None
            }]
        );
        assert_eq!(
            present("code", &field("json"), json!({ "a": 1 }), json!({})),
            [Node::Code {
                text: "{\n  \"a\": 1\n}".into()
            }]
        );
        let when = present(
            "date_time",
            &field("datetime"),
            json!("2024-01-01T02:00:00+02:00"),
            json!({}),
        );
        assert_eq!(
            when,
            [Node::Time {
                datetime: "2024-01-01T00:00:00.000000Z".into(),
                style: TimeStyle::DateTime
            }]
        );
    }

    #[test]
    fn term_inputs_apply_only_to_term_references() {
        let registry = Registry::new();
        let terms = FieldDefinition::new(name("tags"), "Tags", name("entity_reference"))
            .settings(json!({ "target_type": "term" }));
        let content = FieldDefinition::new(name("rel"), "Rel", name("entity_reference"))
            .settings(json!({ "target_type": "content" }));
        for input in ["term_select", "term_autocomplete"] {
            let input = registry.input(input).expect("input");
            assert!(input.applies_to(&terms));
            assert!(!input.applies_to(&content));
        }
        assert!(
            registry
                .input("reference_search")
                .expect("input")
                .applies_to(&content)
        );
    }
}
