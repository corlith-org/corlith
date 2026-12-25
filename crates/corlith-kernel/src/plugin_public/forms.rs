//! What a visitor sent with a form or an action, held against its [`Ticket`].
//!
//! Only values the plugin asked for, in a field that was shown, reach it: the conditions of the
//! form are evaluated here again, choices and limits are checked, and a hidden field has the value
//! it was drawn with, whatever the browser says.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request};
use axum::http::header::CONTENT_TYPE;
use corlith_core::{Error, Identifier, Result, ValidationErrors, msg};
use corlith_plugin::ui::{Form, Grid, Input, UiError};
use serde_json::{Map, Value};

use super::documents::Shown;
use crate::context::AppContext;
use crate::plugin_visitors::uploads;

use super::tickets::{CONFIRMED_FIELD, TICKET_FIELD, TRAP_FIELD, Ticket};

/// The key of errors about the form as a whole.
pub const FORM_ERROR: &str = "form";
/// The key of the earlier input that says which form it belongs to.
pub const FORM_KEY: &str = "_form";
pub(super) const URLENCODED: &str = "application/x-www-form-urlencoded";
/// Most values one request may send.
pub(super) const MAX_VALUES: usize = 5_000;
/// Most bytes of a request that are no file: such a body as a whole, or the values beside files.
pub(super) const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

pub(super) type Values = Vec<(String, String)>;

/// A file sent with a form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Upload {
    pub field: String,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// The body of a request, read.
#[derive(Debug, Default)]
pub(super) struct Sent {
    pub values: Values,
    pub files: Vec<Upload>,
}

impl Sent {
    fn first(&self, name: &str) -> Option<&str> {
        let mut found = self.values.iter().filter(|(key, _)| key == name);
        found.next().map(|(_, value)| value.as_str())
    }

    pub fn ticket(&self) -> Option<&str> {
        self.first(TICKET_FIELD)
    }

    pub fn has(&self, name: &str) -> bool {
        self.first(name).is_some()
    }

    /// The fields files were sent for.
    pub fn files_of(&self) -> Vec<String> {
        let fields: std::collections::BTreeSet<&String> =
            self.files.iter().map(|file| &file.field).collect();
        fields.into_iter().cloned().collect()
    }

    pub fn trapped(&self) -> bool {
        self.first(TRAP_FIELD)
            .is_some_and(|value| !value.is_empty())
    }

    pub fn confirmed(&self) -> bool {
        self.first(CONFIRMED_FIELD).is_some()
    }
}

/// One `+`- and `%`-decoded part of a form body.
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let escaped = (byte == b'%')
            .then(|| bytes.get(at + 1..at + 3))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match escaped {
            Some(value) => {
                out.push(value);
                at += 3;
            }
            None => {
                out.push(if byte == b'+' { b' ' } else { byte });
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn encoded(text: &str, out: &mut String) {
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
}

/// `values` as a form body.
pub(super) fn urlencoded(values: &[(String, String)]) -> String {
    let mut out = String::new();
    for (name, value) in values {
        if !out.is_empty() {
            out.push('&');
        }
        encoded(name, &mut out);
        out.push('=');
        encoded(value, &mut out);
    }
    out
}

fn too_many() -> Error {
    Error::invalid(FORM_ERROR, msg!("kernel-plugin-form-invalid"))
}

/// So far into a form its ticket may begin: a drawn one begins with it.
const TICKET_BEGINS: usize = 4 * 1024;
/// Longest ticket looked for.
const TICKET_BYTES: usize = 256 * 1024;

/// Looks for the ticket a multipart form begins with, while it arrives. Every byte is looked at
/// once, however small the pieces (fiftieth review, 50-BB6).
#[derive(Debug, Default)]
pub(super) struct TicketSearch {
    /// Where the ticket begins, once found.
    begins: Option<usize>,
    /// Up to where was looked.
    seen: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Search<'a> {
    Found(&'a str),
    /// It may still arrive.
    GoesOn,
    None,
}

impl TicketSearch {
    /// Go on in `body`, what arrived so far.
    pub fn go_on<'b>(&mut self, body: &'b [u8]) -> Search<'b> {
        // What is looked for may have begun in the piece before.
        let find = |seen: usize, end: usize, what: &[u8]| {
            let from = seen.saturating_sub(what.len() - 1);
            let within = body.get(from..end.min(body.len()))?;
            let at = within.windows(what.len()).position(|at| at == what)?;
            Some(from + at)
        };
        if self.begins.is_none() {
            let head = format!("name=\"{TICKET_FIELD}\"\r\n\r\n");
            let Some(at) = find(self.seen, TICKET_BEGINS, head.as_bytes()) else {
                self.seen = body.len();
                return if body.len() < TICKET_BEGINS {
                    Search::GoesOn
                } else {
                    Search::None
                };
            };
            self.begins = Some(at + head.len());
            self.seen = at + head.len();
        }
        let begins = self.begins.unwrap_or_default();
        // Not before the ticket: its head ends like a line, too.
        let seen = self.seen.max(begins + 1);
        match find(seen, begins + TICKET_BYTES, b"\r\n") {
            Some(ends) => {
                std::str::from_utf8(&body[begins..ends]).map_or(Search::None, Search::Found)
            }
            None if body.len() >= begins + TICKET_BYTES => Search::None,
            None => {
                self.seen = body.len();
                Search::GoesOn
            }
        }
    }
}

/// Read `body` as the form its content type says it is.
pub(super) async fn read(content_type: &str, body: Bytes) -> Result<Sent> {
    let mut sent = Sent::default();
    if content_type.starts_with("multipart/form-data") {
        let mut request = Request::builder()
            .header(CONTENT_TYPE, content_type)
            .body(axum::body::Body::from(body))
            .map_err(|_| too_many())?;
        // Read already, within the site's limit: the extractor's own is smaller.
        DefaultBodyLimit::disable().apply(&mut request);
        let mut parts = Multipart::from_request(request, &())
            .await
            .map_err(|_| too_many())?;
        let mut text = 0;
        while let Some(part) = parts.next_field().await.map_err(|_| too_many())? {
            let field = part.name().unwrap_or_default().to_owned();
            let file = part.file_name().map(str::to_owned);
            let bytes = part.bytes().await.map_err(|_| too_many())?;
            match file {
                // A file input nothing was chosen in.
                Some(name) if name.is_empty() && bytes.is_empty() => {}
                Some(name) => sent.files.push(Upload {
                    field,
                    name,
                    bytes: bytes.into(),
                }),
                None => {
                    text += bytes.len();
                    if text > MAX_TEXT_BYTES {
                        return Err(too_many());
                    }
                    // Not made readable: what stands for a byte that is no text takes three.
                    let value = String::from_utf8(bytes.into()).map_err(|_| too_many())?;
                    sent.values.push((field, value));
                }
            }
            if sent.values.len() + sent.files.len() > MAX_VALUES {
                return Err(too_many());
            }
        }
    } else if content_type.starts_with(URLENCODED) {
        let text = std::str::from_utf8(&body).map_err(|_| too_many())?;
        for pair in text.split('&').filter(|pair| !pair.is_empty()) {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            sent.values.push((decoded(name), decoded(value)));
            if sent.values.len() > MAX_VALUES {
                return Err(too_many());
            }
        }
    }
    // Browsers send the lines of a text area apart by CR LF.
    for (_, value) in &mut sent.values {
        if value.contains('\r') {
            *value = value.replace("\r\n", "\n");
        }
    }
    Ok(sent)
}

/// What is passed to the plugin: the content type and the body.
pub(super) type Passed = (String, Vec<u8>);

/// What was sent, checked: only what the plugin asked for is in it.
#[derive(Debug, Default)]
pub(super) struct Accepted {
    pub values: Values,
    pub files: Vec<Upload>,
}

impl Accepted {
    pub fn passed(self) -> Passed {
        if self.files.is_empty() {
            (URLENCODED.to_owned(), urlencoded(&self.values).into_bytes())
        } else {
            multipart(&self.values, &self.files)
        }
    }

    /// Make the files ready for the package: into its holding area if it has one, else to be
    /// passed on with the request. Either way their content is checked first.
    pub async fn take_files(
        &mut self,
        ctx: &AppContext,
        plugin: &Identifier,
        ticket: &Ticket,
        holds: bool,
        from: uploads::From,
    ) -> Result<()> {
        if holds {
            return self.hold(ctx, plugin, ticket, from).await;
        }
        for file in &mut self.files {
            let sent = uploads::Sent {
                name: std::mem::take(&mut file.name),
                bytes: std::mem::take(&mut file.bytes),
            };
            let fields = ticket.form.iter().flat_map(|form| &form.fields);
            let max_bytes = fields
                .filter(|field| field.name == file.field)
                .find_map(|field| match &field.input {
                    Input::File { max_bytes, .. } => Some(*max_bytes),
                    _ => None,
                })
                .ok_or_else(|| Error::internal("a file for no field was accepted"))?;
            let (sent, _) = uploads::examine(ctx, &file.field, sent, max_bytes, from).await?;
            (file.name, file.bytes) = (sent.name, sent.bytes);
        }
        Ok(())
    }

    /// Put the files into the package's holding area, all through the checks of the site: what it
    /// gets is the id of each as a value of the field. Nothing serves them.
    async fn hold(
        &mut self,
        ctx: &AppContext,
        plugin: &Identifier,
        ticket: &Ticket,
        from: uploads::From,
    ) -> Result<()> {
        for field in ticket.form.iter().flat_map(|form| &form.fields) {
            let (files, rest) = std::mem::take(&mut self.files)
                .into_iter()
                .partition::<Vec<_>, _>(|file| file.field == field.name);
            self.files = rest;
            if files.is_empty() {
                continue;
            }
            let files = files
                .into_iter()
                .map(|file| uploads::Sent {
                    name: file.name,
                    bytes: file.bytes,
                })
                .collect();
            let held = uploads::hold(ctx, plugin, &field.name, &field.input, files, from).await?;
            let ids = held.into_iter().map(|held| (field.name.clone(), held.id));
            self.values.extend(ids);
        }
        Ok(())
    }
}

fn message(problem: &UiError) -> corlith_core::Message {
    match problem.message.as_str() {
        "required" => msg!("kernel-plugin-form-required"),
        "too long" => msg!("kernel-plugin-form-too-long"),
        "too many or too few entries" => msg!("kernel-plugin-form-entries"),
        _ => msg!("kernel-plugin-form-value"),
    }
}

/// The name a file is passed on under: its last part, without anything a header or a path reads.
fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | ';' | '%'))
        .take(120)
        .collect();
    if clean.trim_matches(['.', ' ']).is_empty() {
        "file".to_owned()
    } else {
        clean
    }
}

/// Check the files of `form` whose fields are shown, given the values that count.
fn check_files(
    form: &Form,
    values: &Values,
    files: Vec<Upload>,
    errors: &mut ValidationErrors,
) -> Vec<Upload> {
    let mut kept = Vec::new();
    for field in &form.fields {
        let Input::File {
            accept,
            max_bytes,
            max_files,
        } = &field.input
        else {
            continue;
        };
        // A value of its own tells whether the conditions of the field hold.
        let mut probe = values.clone();
        probe.push((field.name.clone(), "file".to_owned()));
        if !form
            .shown(&probe)
            .iter()
            .any(|(name, _)| name == &field.name)
        {
            continue;
        }
        let given: Vec<&Upload> = files
            .iter()
            .filter(|file| file.field == field.name)
            .collect();
        if given.is_empty() && field.required {
            errors.add(field.name.clone(), msg!("kernel-plugin-form-required"));
        }
        if given.len() > *max_files as usize {
            errors.add(
                field.name.clone(),
                msg!("kernel-plugin-form-files", max = *max_files),
            );
        }
        for file in given {
            let name = file_name(&file.name);
            let extension = name.rsplit_once('.').map(|(_, end)| end.to_lowercase());
            let accepted = extension.is_some_and(|extension| {
                accept
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(&extension))
            });
            if !accepted {
                errors.add(
                    field.name.clone(),
                    msg!("kernel-plugin-form-file-type", types = accept.join(", ")),
                );
            } else if file.bytes.len() as u64 > *max_bytes {
                errors.add(
                    field.name.clone(),
                    msg!(
                        "kernel-plugin-form-file-size",
                        max = max_bytes.div_ceil(1024 * 1024)
                    ),
                );
            } else {
                kept.push(Upload {
                    name,
                    ..file.clone()
                });
            }
        }
    }
    kept
}

/// The values and files written again as a multipart body: only what was checked is in it.
fn multipart(values: &Values, files: &[Upload]) -> Passed {
    let boundary = format!("corlith{}", uuid::Uuid::new_v4().simple());
    let mut body = Vec::new();
    for (name, value) in values {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                .as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    for file in files {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
                 Content-Type: application/octet-stream\r\n\r\n",
                file.field, file.name
            )
            .as_bytes(),
        );
        body.extend_from_slice(&file.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// Leave out the entries of repeated fields nothing was filled in for: without scripts, the page
/// offers a few empty ones.
fn drop_empty_entries(form: &Form, values: &mut Values) {
    let entry = |name: &str| {
        let (field, rest) = name.split_once('.')?;
        let (number, _) = rest.split_once('.')?;
        form.fields
            .iter()
            .any(|known| known.name == field && matches!(known.input, Input::Repeat { .. }))
            .then(|| format!("{field}.{number}"))
    };
    // A name the form does not have fills in nothing.
    let known = |name: &str| {
        let mut parts = name.splitn(3, '.');
        let (field, inner) = (parts.next(), parts.nth(1));
        form.fields.iter().any(|known| {
            matches!(&known.input, Input::Repeat { fields, .. }
                if Some(known.name.as_str()) == field
                    && fields.iter().any(|field| Some(field.name.as_str()) == inner))
        })
    };
    let filled: std::collections::BTreeSet<String> = values
        .iter()
        .filter(|(name, value)| !value.trim().is_empty() && known(name))
        .filter_map(|(name, _)| entry(name))
        .collect();
    values.retain(|(name, _)| entry(name).is_none_or(|entry| filled.contains(&entry)));
}

/// The value `name` was drawn with, when the form says that it cannot be changed: a hidden field or
/// a `readonly` one, in a repeated entry too. What the browser sent for it does not count.
fn fixed(form: &Form, name: &str) -> Option<String> {
    let value = |field: &corlith_plugin::ui::FormField| match &field.input {
        Input::Hidden { value } => Some(value.clone()),
        _ if field.readonly => field.drawn_value(),
        _ => None,
    };
    let mut parts = name.split('.');
    let top = parts.next()?;
    let field = form.fields.iter().find(|field| field.name == top)?;
    match &field.input {
        Input::Repeat { fields, .. } => {
            let inner = parts.nth(1)?;
            fields
                .iter()
                .find(|field| field.name == inner)
                .and_then(value)
        }
        _ => value(field),
    }
}

/// Whether a field claims to be `readonly` that has no value of its own to pass on. No document with
/// one is drawn; if a ticket holds one all the same, the browser's value must not stand in for it.
fn cannot_be_fixed(fields: &[corlith_plugin::ui::FormField]) -> bool {
    fields.iter().any(|field| {
        (field.readonly && field.drawn_value().is_none())
            || matches!(&field.input, Input::Repeat { fields, .. } if cannot_be_fixed(fields))
    })
}

/// `values` with those of the browser for fields that cannot be changed replaced by their own.
fn with_fixed(form: &Form, mut values: Values) -> Values {
    values.retain(|(name, _)| fixed(form, name).is_none());
    // The entries that are left are those something was filled in for.
    let entries: std::collections::BTreeSet<(String, String)> = values
        .iter()
        .filter_map(|(name, _)| {
            let (field, rest) = name.split_once('.')?;
            Some((field.to_owned(), rest.split_once('.')?.0.to_owned()))
        })
        .collect();
    for field in &form.fields {
        if let Input::Repeat { fields, max, .. } = &field.input {
            let sent = || entries.iter().filter(|(name, _)| *name == field.name);
            // The form refuses more, and nothing is written out for it.
            if sent().count() > usize::try_from(*max).unwrap_or(usize::MAX) {
                continue;
            }
            for (_, number) in sent() {
                for inner in fields {
                    let name = format!("{}.{number}.{}", field.name, inner.name);
                    if let Some(value) = fixed(form, &name) {
                        values.push((name, value));
                    }
                }
            }
        } else if let Some(value) = fixed(form, &field.name) {
            values.push((field.name.clone(), value));
        }
    }
    values
}

/// The accounts in `sent`: the field, what was sent, and what the form came with.
pub(super) fn accounts<'a>(
    ticket: &'a Ticket,
    sent: &'a Sent,
) -> Vec<(&'a str, &'a str, Option<&'a str>)> {
    let fields = ticket.form.iter().flat_map(|form| &form.fields);
    let drawn = |name: &str| {
        let mut parts = name.split('.');
        let top = parts.next()?;
        let field = fields.clone().find(|field| field.name == top)?;
        let field = match &field.input {
            Input::Repeat { fields, .. } => {
                let inner = parts.nth(1)?;
                fields.iter().find(|field| field.name == inner)?
            }
            _ => field,
        };
        match &field.input {
            Input::Account { value } => Some(value.as_deref()),
            _ => None,
        }
    };
    sent.values
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .filter_map(|(name, value)| Some((name.as_str(), value.as_str(), drawn(name)?)))
        .collect()
}

/// Whether one of `fields` is for the administration only.
fn for_administrators(fields: &[corlith_plugin::ui::FormField]) -> bool {
    fields.iter().any(|field| match &field.input {
        Input::Account { .. } | Input::Connection { .. } => true,
        Input::Repeat { fields, .. } => for_administrators(fields),
        _ => false,
    })
}

/// The cells of `grid` in `sent`, each a value its column takes.
fn cells(grid: &Grid, sent: Sent) -> Result<Accepted> {
    let values: Values = sent
        .values
        .into_iter()
        .filter(|(name, _)| name.contains('.'))
        .collect();
    if let Err(problems) = grid.read(&values) {
        let mut errors = ValidationErrors::new();
        for problem in &problems {
            errors.add(problem.path.clone(), message(problem));
        }
        return Err(Error::Validation(errors));
    }
    Ok(Accepted {
        values,
        files: Vec::new(),
    })
}

/// What of `sent` the plugin gets, checked against what it drew: a form, a table to edit, or an
/// action, which takes no values.
pub(super) fn accept(ticket: &Ticket, sent: Sent, shown: Shown) -> Result<Accepted> {
    if let Some(grid) = &ticket.grid {
        return cells(grid, sent);
    }
    let Some(form) = &ticket.form else {
        return Ok(Accepted::default());
    };
    if shown == Shown::ToVisitors && for_administrators(&form.fields) {
        return Err(Error::access_denied(
            "this form belongs to the administration",
        ));
    }
    if cannot_be_fixed(&form.fields) {
        return Err(Error::access_denied("this form cannot be answered"));
    }
    let is_file = |name: &str| {
        form.fields
            .iter()
            .any(|field| field.name == name && matches!(field.input, Input::File { .. }))
    };
    let mut values: Values = sent
        .values
        .into_iter()
        .filter(|(name, _)| fixed(form, name).is_none() && !is_file(name))
        .collect();
    drop_empty_entries(form, &mut values);
    let values = with_fixed(form, values);
    let mut errors = ValidationErrors::new();
    let accepted = match form.accept(&values) {
        Ok(accepted) => accepted,
        Err(problems) => {
            for problem in &problems {
                errors.add(problem.path.clone(), message(problem));
            }
            Vec::new()
        }
    };
    let files = check_files(form, &values, sent.files, &mut errors);
    errors.into_result()?;
    Ok(Accepted {
        values: accepted,
        files,
    })
}

/// `errors`, and beside each field of `files` nothing else was wrong with that its file must be
/// chosen again: a page cannot fill in a file.
pub(super) fn choose_again(mut errors: ValidationErrors, files: &[String]) -> ValidationErrors {
    let wrong: Vec<String> = errors.iter().map(|(field, _)| field.to_string()).collect();
    for field in files.iter().filter(|field| !wrong.contains(field)) {
        errors.add(field.clone(), msg!("kernel-plugin-form-file-again"));
    }
    errors
}

/// What was filled in, to draw the form with it again: a list where a name came more than once.
/// Nothing the host added, and no signature (it is large, and drawn again in a moment).
pub(super) fn earlier(ticket: &Ticket, values: &[(String, String)]) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(FORM_KEY.to_owned(), Value::String(ticket.key.clone()));
    for (name, value) in values {
        let top = name.split('.').next().unwrap_or_default();
        let mut fields = ticket.form.iter().flat_map(|form| &form.fields);
        let known = fields.any(|field| {
            field.name == top && !matches!(field.input, Input::Signature {} | Input::Password {})
        }) || ticket
            .grid
            .as_ref()
            .is_some_and(|grid| name.contains('.') && grid.rows.iter().any(|row| row.id == top));
        let set = |form: &Form| fixed(form, name).is_some();
        // Of several buttons with one key, its values tell which was pressed.
        if !known || (ticket.form.as_ref().is_some_and(set) && !ticket.is_a_button()) {
            continue;
        }
        let value = Value::String(value.clone());
        match out.get_mut(name) {
            None => {
                out.insert(name.clone(), value);
            }
            Some(Value::Array(list)) => list.push(value),
            Some(first) => *first = Value::Array(vec![first.take(), value]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::forms as real;
    use super::*;

    /// What the plugin would get.
    fn accept(ticket: &Ticket, sent: Sent, shown: Shown) -> Result<Passed> {
        real::accept(ticket, sent, shown).map(Accepted::passed)
    }
    use corlith_plugin::ui::{FormField, SelectOption};

    fn form() -> Form {
        Form::new("order", "Send")
            .with(FormField::new("name", "Name", text()).required())
            .field("gift", "A gift?", Input::Checkbox { checked: false })
            .with(FormField::new("note", "Note", text()).show_if("gift", "true"))
            .field(
                "price",
                "",
                Input::Hidden {
                    value: "900".into(),
                },
            )
            .field(
                "colour",
                "Colour",
                Input::Checkboxes {
                    options: ["red", "blue"]
                        .map(|value| SelectOption {
                            value: value.into(),
                            label: value.into(),
                        })
                        .to_vec(),
                    values: Vec::new(),
                },
            )
    }

    fn text() -> Input {
        Input::Text {
            value: String::new(),
            max_length: Some(20),
        }
    }

    #[test]
    fn a_ticket_is_found_in_pieces_of_any_size() {
        let form = |ticket: &str, before: usize| {
            let before = "x".repeat(before);
            format!(
                "--b{before}\r\nContent-Disposition: form-data; name=\"_ticket\"\r\n\r\n{ticket}\r\n--b"
            )
        };
        let search = |form: &str, piece: usize| {
            let mut search = TicketSearch::default();
            for end in (piece..form.len() + piece).step_by(piece) {
                match search.go_on(&form.as_bytes()[..end.min(form.len())]) {
                    Search::GoesOn => {}
                    Search::Found(ticket) => return Some(ticket.to_owned()),
                    Search::None => return None,
                }
            }
            None
        };
        let long = "t".repeat(30_000);
        for piece in [1, 2, 3, 7, 64, 100_000] {
            assert_eq!(
                search(&form("abc", 0), piece).as_deref(),
                Some("abc"),
                "{piece}"
            );
            assert_eq!(
                search(&form(&long, 0), piece).as_ref(),
                Some(&long),
                "{piece}"
            );
            assert_eq!(search(&form("abc", 5_000), piece), None, "{piece}");
            assert_eq!(search(&form("", 0), piece).as_deref(), Some(""), "{piece}");
        }
    }

    async fn sent(body: &str) -> Sent {
        read(URLENCODED, Bytes::copy_from_slice(body.as_bytes()))
            .await
            .expect("a form")
    }

    async fn passed(body: &str) -> String {
        let (_, body) = accept(
            &Ticket::holding(form()),
            sent(body).await,
            Shown::ToVisitors,
        )
        .expect("accepted");
        String::from_utf8(body).expect("text")
    }

    #[tokio::test]
    async fn only_shown_and_known_values_pass_and_hidden_ones_as_drawn() {
        assert_eq!(
            passed("name=Ada+L%C3%A9&note=secret&price=1&other=x&_ticket=t&colour=red&colour=blue")
                .await,
            "name=Ada+L%C3%A9&price=900&colour=red&colour=blue",
            "the note was not asked for, and the price is the plugin's"
        );
        assert_eq!(
            passed("name=Ada&gift=true&note=hi").await,
            "name=Ada&gift=true&note=hi&price=900"
        );
    }

    /// Security: a price in an entry of a repeated field is the plugin's as much as any other.
    #[tokio::test]
    async fn a_hidden_value_in_a_repeated_entry_is_the_one_it_was_drawn_with() {
        let price = Input::Hidden {
            value: "900".into(),
        };
        let guests = Input::Repeat {
            fields: vec![
                FormField::new("name", "Name", text()),
                FormField::new("price", "", price),
            ],
            min: 0,
            max: 4,
        };
        let form = Form::new("order", "Send").field("guests", "Guests", guests);
        let body = "guests.0.name=Ada&guests.0.price=1&guests.1.name=&guests.1.price=1\
                    &guests.3.name=Bo";
        let (_, body) =
            accept(&Ticket::holding(form), sent(body).await, Shown::ToVisitors).expect("accepted");
        assert_eq!(
            String::from_utf8(body).expect("text"),
            "guests.0.name=Ada&guests.0.price=900&guests.3.name=Bo&guests.3.price=900",
            "nor does it make an entry nobody filled in one that counts"
        );
    }

    /// A form with everything that cannot be changed: at the top and in an entry.
    fn fixed_form() -> Form {
        let email = |value: &str| Input::Email {
            value: value.into(),
        };
        let price = |value: &str| Input::Hidden {
            value: value.into(),
        };
        let empty = Input::Number {
            value: None,
            min: None,
            max: None,
        };
        let guests = Input::Repeat {
            fields: vec![
                FormField::new("name", "Name", text()),
                FormField::new("from", "From", email("desk@example.org")).readonly(),
                FormField::new("price", "", price("900")),
            ],
            min: 0,
            max: 2,
        };
        Form::new("order", "Send")
            .with(FormField::new("email", "Email", email("ada@example.org")).readonly())
            .with(FormField::new("discount", "Discount", empty).readonly())
            .field("price", "", price("50"))
            .field("guests", "Guests", guests)
    }

    async fn fixed_passed(body: &str) -> Result<String> {
        let ticket = Ticket::holding(fixed_form());
        let (_, body) = accept(&ticket, sent(body).await, Shown::ToVisitors)?;
        Ok(String::from_utf8(body).expect("text").replace("%40", "@"))
    }

    /// Security: `readonly` is only an attribute in the browser, which anybody can take away.
    #[tokio::test]
    async fn a_readonly_value_is_the_one_it_was_drawn_with() {
        let own = "email=ada@example.org&discount=&price=50";
        for body in [
            "",
            "email=eve@example.org",
            "discount=100",
            "email=eve@example.org&email=mallory@example.org",
            "price=1&price=2&price=",
            "email.0=eve@example.org&price.0.x=1",
        ] {
            assert_eq!(fixed_passed(body).await.expect("accepted"), own, "{body}");
        }
    }

    /// Security: the same in an entry, where every number is the browser's to choose.
    #[tokio::test]
    async fn a_fixed_value_in_an_entry_is_the_one_it_was_drawn_with() {
        let own = "email=ada@example.org&discount=&price=50";
        let bo = "guests.1.name=Bo";
        let whole = format!("{bo}&{own}&guests.1.from=desk@example.org&guests.1.price=900");
        for more in [
            "guests.1.from=eve@example.org",
            "guests.1.price=1&guests.1.price=2",
            "guests.1.price.x=1",
            // An entry that holds nothing but what is fixed was not filled in.
            "guests.0.price=1&guests.0.from=eve@example.org",
            "guests.0.price=1&guests.0.name=+",
            "guests.7.price=1",
            "guests.-1.price=1",
            "guests.x.price=1",
            "guests..price=1",
            "guests.price=1",
            "guests.1.5.name=Eve",
            // Nor does a name the form does not have make it one that was.
            "guests.0.admin=1&guests.0.price=1",
            "guests.7.admin=1",
            "guests.1.admin=1",
        ] {
            let passed = fixed_passed(&format!("{bo}&{more}"))
                .await
                .expect("accepted");
            let sorted = |values: &str| {
                let mut values: Vec<String> = values.split('&').map(str::to_owned).collect();
                values.sort();
                values
            };
            assert_eq!(sorted(&passed), sorted(&whole), "{more}");
        }
        // Filled in under a number the form never draws: refused, not passed on.
        for number in ["2", "7", "4294967296", "-1", "+1", "01", "x", " ", ""] {
            let number = number.replace('+', "%2B");
            let body = format!("guests.{number}.name=Eve&guests.{number}.price=1");
            let refused = fixed_passed(&body).await;
            assert!(refused.is_err(), "{number:?}: {refused:?}");
        }
    }

    /// Security: a document with one of these is refused before it is drawn. Should a form hold one
    /// all the same, what is sent for it is not taken as the package's own.
    #[tokio::test]
    async fn a_field_that_cannot_be_fixed_is_never_taken_for_fixed() {
        let select = Input::Select {
            options: vec![SelectOption {
                value: "admin".into(),
                label: "Admin".into(),
            }],
            value: None,
        };
        let file = Input::File {
            accept: vec!["pdf".into()],
            max_bytes: 1000,
            max_files: 1,
        };
        for input in [select, file, Input::Account { value: None }] {
            let field = FormField::new("role", "Role", input).readonly();
            let inside = Input::Repeat {
                fields: vec![field.clone()],
                min: 0,
                max: 2,
            };
            for (form, body) in [
                (Form::new("order", "Send").with(field), "role=admin"),
                (
                    Form::new("order", "Send").field("all", "All", inside),
                    "all.0.role=admin",
                ),
            ] {
                let page = corlith_plugin::ui::UiDocument::new("T")
                    .push(corlith_plugin::ui::UiNode::Form(form.clone()));
                assert!(page.validate("/plugins/shop/").is_err());
                let ticket = Ticket::holding(form);
                assert!(accept(&ticket, sent(body).await, Shown::InAdministration).is_err());
            }
        }
    }

    #[tokio::test]
    async fn what_does_not_fit_the_form_is_named() {
        for (body, field) in [
            ("name=", "name"),
            ("name=Ada&colour=green", "colour"),
            ("name=Ada&name=Eve", "name"),
            ("name=a+name+that+is+much+too+long+here", "name"),
        ] {
            let refused = accept(
                &Ticket::holding(form()),
                sent(body).await,
                Shown::ToVisitors,
            )
            .expect_err(body);
            let Error::Validation(errors) = refused else {
                panic!("{body}: {refused:?}");
            };
            assert!(!errors.get(field).is_empty(), "{body}: {errors:?}");
        }
        assert_eq!(
            accept(&Ticket::default(), sent("a=1").await, Shown::ToVisitors)
                .expect("nothing")
                .1,
            b""
        );
    }

    #[tokio::test]
    async fn files_are_checked_and_written_again() {
        let form = Form::new("send", "Send").with(
            FormField::new(
                "cv",
                "CV",
                Input::File {
                    accept: vec!["pdf".into()],
                    max_bytes: 10,
                    max_files: 1,
                },
            )
            .required(),
        );
        let body = |name: &str, bytes: &str| {
            format!(
                "--b\r\nContent-Disposition: form-data; name=\"cv\"; filename=\"{name}\"\r\n\r\n\
                 {bytes}\r\n--b--\r\n"
            )
        };
        let try_one = async |name: &str, bytes: &str| {
            let sent = read("multipart/form-data; boundary=b", body(name, bytes).into())
                .await
                .expect("multipart");
            accept(&Ticket::holding(form.clone()), sent, Shown::ToVisitors)
        };
        let (kind, passed) = try_one("../../my cv.PDF", "%PDF").await.expect("fits");
        let again = read(&kind, passed.into()).await.expect("reads again");
        assert_eq!(again.files[0].name, "my cv.PDF");
        assert_eq!(again.files[0].bytes, b"%PDF");
        assert!(try_one("cv.exe", "MZ").await.is_err());
        assert!(try_one("cv.pdf", "far too many bytes").await.is_err());
        assert!(
            accept(
                &Ticket::holding(form.clone()),
                Sent::default(),
                Shown::ToVisitors
            )
            .is_err(),
            "required"
        );
    }

    #[tokio::test]
    async fn entries_left_empty_do_not_count() {
        let guest = vec![
            FormField::new("name", "Name", text()).required(),
            FormField::new("diet", "Diet", text()),
        ];
        let form = Form::new("book", "Book").field(
            "guests",
            "Guests",
            Input::Repeat {
                fields: guest,
                min: 1,
                max: 3,
            },
        );
        let filled =
            "guests.0.name=Ada&guests.0.diet=&guests.1.name=&guests.1.diet=+&guests.2.name=";
        let (_, body) = accept(
            &Ticket::holding(form.clone()),
            sent(filled).await,
            Shown::ToVisitors,
        )
        .expect("one guest");
        assert_eq!(
            String::from_utf8(body).expect("text"),
            "guests.0.name=Ada&guests.0.diet="
        );
        for body in [
            "guests.0.name=&guests.1.name=",
            "guests.0.name=Ada&guests.1.diet=x",
        ] {
            assert!(
                accept(
                    &Ticket::holding(form.clone()),
                    sent(body).await,
                    Shown::ToVisitors
                )
                .is_err(),
                "{body}"
            );
        }
    }

    #[test]
    fn earlier_input_keeps_every_value_of_a_name() {
        let values = [("colour", "red"), ("colour", "blue"), ("x", "1")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .to_vec();
        let mut ticket = Ticket::holding(form());
        ticket.key = "k".into();
        let kept = earlier(&ticket, &values);
        assert_eq!(
            Value::Object(kept),
            serde_json::json!({ "_form": "k", "colour": ["red", "blue"] })
        );
        let hidden = Input::Hidden { value: "7".into() };
        let button = Form::new("vote", "Helpful").field("comment", "", hidden);
        let kept = earlier(
            &Ticket::holding(button),
            &[("comment".into(), "7".into()), ("x".into(), "1".into())],
        );
        assert_eq!(
            Value::Object(kept),
            serde_json::json!({ "_form": "", "comment": "7" })
        );
    }

    #[tokio::test]
    async fn the_newer_inputs_are_held_to_what_was_drawn() {
        let form = Form::new("order", "Send")
            .field(
                "size",
                "Size",
                Input::Range {
                    min: 1.0,
                    max: 10.0,
                    step: 0.3,
                    value: None,
                },
            )
            .field(
                "tint",
                "Tint",
                Input::Colour {
                    value: String::new(),
                },
            )
            .field(
                "code",
                "Code",
                Input::Masked {
                    mask: "99-aa".into(),
                    value: String::new(),
                },
            );
        let ticket = Ticket::holding(form);
        for body in ["size=1", "size=1.3&tint=%2300ff00&code=12-xy", "size=9.7"] {
            let sent = sent(body).await;
            assert!(accept(&ticket, sent, Shown::ToVisitors).is_ok(), "{body}");
        }
        for body in [
            "size=0.7",
            "size=10.3",
            "size=1.5",
            "size=NaN",
            "tint=red",
            "tint=%2300ff0g",
            "code=1-xy",
            "code=12-x1",
        ] {
            let sent = sent(body).await;
            assert!(accept(&ticket, sent, Shown::ToVisitors).is_err(), "{body}");
        }
    }

    #[tokio::test]
    async fn accounts_and_connections_are_asked_for_in_the_administration_only() {
        let account = || Input::Account { value: None };
        let group = Input::Repeat {
            fields: vec![FormField::new("who", "Who", account())],
            min: 0,
            max: 3,
        };
        let connection = Input::Connection {
            connection: "shop".into(),
        };
        for (input, body) in [
            (account(), "who=1"),
            (group, "who.0.who=1"),
            (connection, ""),
        ] {
            let ticket = Ticket::holding(Form::new("order", "Send").field("who", "Who", input));
            let here = accept(&ticket, sent(body).await, Shown::InAdministration);
            assert!(here.is_ok(), "{body}");
            let there = accept(&ticket, sent(body).await, Shown::ToVisitors);
            assert!(matches!(there, Err(Error::AccessDenied(_))), "{body}");
            let named = sent(body).await;
            assert_eq!(
                accounts(&ticket, &named).len(),
                usize::from(!body.is_empty())
            );
        }
    }

    #[tokio::test]
    async fn a_table_takes_back_only_its_own_cells() {
        let grid: Grid = serde_json::from_value(serde_json::json!({
            "action": "save", "submit_label": "Save",
            "columns": [{ "name": "stock", "label": "Stock", "input": { "kind": "number", "min": 0.0 } }],
            "rows": [{ "id": "pears", "label": "Pears" }],
        }))
        .expect("a table");
        let mut ticket = Ticket::default();
        ticket.grid = Some(grid);
        let (_, body) = accept(
            &ticket,
            sent("_ticket=t&pears.stock=3&other=1").await,
            Shown::ToVisitors,
        )
        .expect("accepted");
        assert_eq!(body, b"pears.stock=3");
        for body in ["pears.stock=-1", "apples.stock=3", "pears.price=1"] {
            let refused = accept(&ticket, sent(body).await, Shown::ToVisitors);
            assert!(refused.is_err(), "{body}");
        }
    }

    /// Review 51, BB8. The fixed values of an entry are written out for every number that was
    /// sent, before the most a form takes is looked at.
    #[test]
    fn entries_past_the_most_are_not_written_out() {
        let terms = Input::Hidden {
            value: "x".repeat(10_000),
        };
        let guests = Input::Repeat {
            fields: vec![
                FormField::new("name", "Name", text()),
                FormField::new("terms", "", terms),
            ],
            min: 0,
            max: 2,
        };
        let form = Form::new("order", "Send").field("guests", "Guests", guests);
        let sent: Values = (0..MAX_VALUES)
            .map(|number| (format!("guests.{number}.name"), "a".to_owned()))
            .collect();
        let bytes = |values: &Values| values.iter().map(|(n, v)| n.len() + v.len()).sum::<usize>();
        let (came, made) = (bytes(&sent), bytes(&with_fixed(&form, sent)));
        assert!(made < 1_000_000, "{came} bytes sent became {made}");
        let some: Values = (0..3)
            .map(|n| (format!("guests.{n}.name"), "a".into()))
            .collect();
        assert!(form.accept(&with_fixed(&form, some)).is_err(), "too many");
    }
}
