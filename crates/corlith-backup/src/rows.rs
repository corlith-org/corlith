//! Rows as bytes, in a form of our own that says nothing of the database they come from.
//!
//! A row is its length (`u32`, little-endian) and its values in the order of the columns. A value
//! is a byte 0 for `NULL`, or a byte 1 and the value: 16 bytes of a UUID, one of a boolean, 4 or
//! 8 of a number, 8 of a moment (microseconds since 1970), and for a text or a JSON document its
//! length (`u32`) and UTF-8.

use std::cell::Cell as Counter;
use std::fmt;
use std::io::{ErrorKind, Read};

use corlith_core::{Error, Result};
use corlith_db::Timestamp;
use corlith_db::schema::Type;
use corlith_db::transfer::{Cell, Row, TableShape};
use serde::de::{self, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use uuid::Uuid;

use crate::damaged;

/// The longest row in an archive: above the two copies the database keeps of the largest document
/// any setting lets in (`api.max_body_bytes`).
pub(crate) const MAX_ROW: usize = 256 * 1024 * 1024;

/// About how much memory the JSON of one row may take once it is read. A short text can become
/// very much more than it is: `0,0,0` sixteen times (sixty-ninth review BJ2). Nothing is written
/// that would not be read.
const MAX_MEMORY: usize = 512 * 1024 * 1024;

/// What one value takes, and an object beside it for its first members: it has room for eleven.
const VALUE: usize = size_of::<Value>();
const OBJECT: usize = 11 * (size_of::<String>() + VALUE);

/// Takes about what a JSON document takes in memory from what is left of the memory, without
/// building it, and fails when that is not enough.
struct Weigh<'a>(&'a Counter<usize>);

impl Weigh<'_> {
    fn take<E: de::Error>(&self, bytes: usize) -> Result<(), E> {
        let left = self.0.get().checked_sub(bytes);
        self.0
            .set(left.ok_or_else(|| E::custom("too much for the memory"))?);
        Ok(())
    }
}

impl<'de> DeserializeSeed<'de> for Weigh<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, document: D) -> Result<(), D::Error> {
        self.take(VALUE)?;
        document.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Weigh<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON document")
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<(), E> {
        self.take(text.len())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut values: A) -> Result<(), A::Error> {
        while values.next_element_seed(Weigh(self.0))?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut members: A) -> Result<(), A::Error> {
        self.take(OBJECT)?;
        while members.next_key_seed(Weigh(self.0))?.is_some() {
            members.next_value_seed(Weigh(self.0))?;
        }
        Ok(())
    }
}

/// Whether the JSON document `text` may be read as far as its size in memory goes; what is no JSON
/// is refused by whoever reads it.
pub(crate) fn fits_in_memory(text: &[u8]) -> bool {
    weighed(text, &Counter::new(MAX_MEMORY))
}

fn weighed(text: &[u8], left: &Counter<usize>) -> bool {
    let read = Weigh(left).deserialize(&mut serde_json::Deserializer::from_slice(text));
    !read.is_err_and(|error| error.is_data())
}

/// How the manifest names a column's type.
pub(crate) fn type_name(ty: Type) -> String {
    match ty {
        Type::Uuid => "uuid".to_owned(),
        Type::Text { max: None } => "text".to_owned(),
        Type::Text { max: Some(max) } => format!("text:{max}"),
        Type::Bool => "bool".to_owned(),
        Type::Int => "int".to_owned(),
        Type::BigInt => "bigint".to_owned(),
        Type::Json => "json".to_owned(),
        Type::Timestamp => "timestamp".to_owned(),
    }
}

/// The type [`type_name`] names.
pub(crate) fn type_named(name: &str) -> Option<Type> {
    Some(match name {
        "uuid" => Type::Uuid,
        "text" => Type::Text { max: None },
        "bool" => Type::Bool,
        "int" => Type::Int,
        "bigint" => Type::BigInt,
        "json" => Type::Json,
        "timestamp" => Type::Timestamp,
        _ => Type::Text {
            max: Some(name.strip_prefix("text:")?.parse().ok()?),
        },
    })
}

/// [`encode`] for a row of the table `shape`: one that does not fit is an error that names it,
/// so that whoever runs the backup can find it (seventieth review BK3).
pub(crate) fn encode_of(shape: &TableShape, row: &Row, out: &mut Vec<u8>) -> Result<()> {
    encode_of_within(shape, row, out, MAX_MEMORY)
}

fn encode_of_within(shape: &TableShape, row: &Row, out: &mut Vec<u8>, memory: usize) -> Result<()> {
    if encode_within(row, out, memory) {
        return Ok(());
    }
    Err(Error::storage(format!(
        "the row of {} with {} is too long, or holds too many values, for a backup",
        shape.name,
        key_of(shape, row)
    )))
}

/// The primary key of `row`, for a person to read: what is in it is quoted, with control
/// characters written out.
fn key_of(shape: &TableShape, row: &Row) -> String {
    let columns = shape.key.iter().map(|name| {
        let cell = shape.index_of(name).and_then(|at| row.get(at));
        let value = match cell {
            Some(Cell::Uuid(id)) => id.to_string(),
            Some(Cell::Text(text)) => format!("{text:?}"),
            Some(Cell::Int(number)) => number.to_string(),
            Some(Cell::BigInt(number)) => number.to_string(),
            other => format!("{other:?}"),
        };
        format!("{name} = {value}")
    });
    columns.collect::<Vec<_>>().join(", ")
}

/// Append `row` to `out`; false when it is longer, or takes more memory, than an archive's may.
#[cfg(test)]
pub(crate) fn encode(row: &Row, out: &mut Vec<u8>) -> bool {
    encode_within(row, out, MAX_MEMORY)
}

fn encode_within(row: &Row, out: &mut Vec<u8>, memory: usize) -> bool {
    let memory = Counter::new(memory);
    fn counted(bytes: &[u8], out: &mut Vec<u8>) {
        // Longer than this is over `MAX_ROW` too, and refused below.
        let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(bytes);
    }
    let start = out.len();
    out.extend_from_slice(&[0; 4]);
    for cell in row {
        out.push(u8::from(*cell != Cell::Null));
        match cell {
            Cell::Null => {}
            Cell::Uuid(id) => out.extend_from_slice(id.as_bytes()),
            Cell::Text(text) => counted(text.as_bytes(), out),
            Cell::Bool(on) => out.push(u8::from(*on)),
            Cell::Int(number) => out.extend_from_slice(&number.to_le_bytes()),
            Cell::BigInt(number) => out.extend_from_slice(&number.to_le_bytes()),
            Cell::Json(value) => {
                let text = value.to_string();
                if !weighed(text.as_bytes(), &memory) {
                    return false;
                }
                counted(text.as_bytes(), out);
            }
            Cell::Timestamp(at) => {
                out.extend_from_slice(&at.as_datetime().timestamp_micros().to_le_bytes())
            }
        }
    }
    let len = out.len() - start - 4;
    if len > MAX_ROW {
        return false;
    }
    let len = u32::try_from(len).unwrap_or(u32::MAX).to_le_bytes();
    out[start..start + 4].copy_from_slice(&len);
    true
}

/// The next row of `input`, with values of `types`; `None` at its end. `buffer` is reused.
pub(crate) fn decode(
    input: &mut impl Read,
    types: &[Type],
    buffer: &mut Vec<u8>,
) -> Result<Option<Row>> {
    decode_within(input, types, buffer, MAX_MEMORY)
}

fn decode_within(
    input: &mut impl Read,
    types: &[Type],
    buffer: &mut Vec<u8>,
    memory: usize,
) -> Result<Option<Row>> {
    let read = |error: std::io::Error| match error.kind() {
        ErrorKind::UnexpectedEof => damaged("a row ends too early"),
        _ => damaged(error.to_string()),
    };
    let mut len = [0; 4];
    if input.read(&mut len[..1]).map_err(read)? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut len[1..]).map_err(read)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_ROW {
        return Err(damaged("a row is longer than any Corlith writes"));
    }
    buffer.clear();
    // Grows with what is really there, not with what the length says.
    if input.take(len as u64).read_to_end(buffer).map_err(read)? != len {
        return Err(damaged("a row ends too early"));
    }
    let memory = Counter::new(memory);
    let mut rest = buffer.as_slice();
    let row = types
        .iter()
        .map(|ty| value(&mut rest, *ty, &memory))
        .collect::<Option<Row>>()
        .filter(|_| rest.is_empty());
    row.map(Some).ok_or_else(|| {
        damaged("a row is not one of its table, or holds more than any Corlith writes")
    })
}

fn take<'a>(rest: &mut &'a [u8], len: usize) -> Option<&'a [u8]> {
    let (taken, left) = rest.split_at_checked(len)?;
    *rest = left;
    Some(taken)
}

fn fixed<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    take(rest, N)?.try_into().ok()
}

fn counted<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = u32::from_le_bytes(fixed(rest)?);
    take(rest, usize::try_from(len).ok()?)
}

fn flag(rest: &mut &[u8]) -> Option<bool> {
    match fixed::<1>(rest)? {
        [0] => Some(false),
        [1] => Some(true),
        _ => None,
    }
}

fn value(rest: &mut &[u8], ty: Type, memory: &Counter<usize>) -> Option<Cell> {
    if !flag(rest)? {
        return Some(Cell::Null);
    }
    Some(match ty {
        Type::Uuid => Cell::Uuid(Uuid::from_bytes(fixed(rest)?)),
        Type::Text { .. } => Cell::Text(std::str::from_utf8(counted(rest)?).ok()?.to_owned()),
        Type::Bool => Cell::Bool(flag(rest)?),
        Type::Int => Cell::Int(i32::from_le_bytes(fixed(rest)?)),
        Type::BigInt => Cell::BigInt(i64::from_le_bytes(fixed(rest)?)),
        Type::Json => {
            let text = counted(rest)?;
            if !weighed(text, memory) {
                return None;
            }
            Cell::Json(serde_json::from_slice(text).ok()?)
        }
        Type::Timestamp => Cell::Timestamp(moment(i64::from_le_bytes(fixed(rest)?))?),
    })
}

fn moment(micros: i64) -> Option<Timestamp> {
    Timestamp::from_datetime(chrono::DateTime::from_timestamp_micros(micros)?).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Sixty-ninth review BJ2: a document is refused by what it would take in memory before it is
    /// built, for all of a row together, and nothing is written that would not be read.
    #[test]
    fn a_row_that_would_fill_the_memory_is_neither_read_nor_written() {
        let types = [Type::Json, Type::Json];
        let documents = [
            json!([0, -1, 1.5, true, null, "text"]),
            json!([[], [], [[]]]),
            json!({"a": {"b": 1}, "c": [{}, {}]}),
        ];
        for document in documents {
            let left = Counter::new(MAX_MEMORY);
            assert!(weighed(document.to_string().as_bytes(), &left));
            let one = MAX_MEMORY - left.get();
            let row = vec![Cell::Json(document.clone()), Cell::Json(document)];
            for (memory, fits) in [(2 * one, true), (2 * one - 1, false)] {
                let mut bytes = Vec::new();
                assert_eq!(encode_within(&row, &mut bytes, memory), fits, "{row:?}");
                bytes.clear();
                assert!(encode(&row, &mut bytes));
                let read = decode_within(&mut bytes.as_slice(), &types, &mut Vec::new(), memory);
                assert_eq!(read.is_ok_and(|read| read == Some(row.clone())), fits);
            }
        }

        // Forty megabytes of text that would be over six hundred.
        let text = format!("[{}0]", "0,".repeat(20 * 1024 * 1024 - 1));
        assert!(!fits_in_memory(text.as_bytes()));
        let mut bytes = vec![0; 4];
        bytes.push(1);
        bytes.extend_from_slice(&u32::try_from(text.len()).expect("short").to_le_bytes());
        bytes.extend_from_slice(text.as_bytes());
        let len = u32::try_from(bytes.len() - 4).expect("short");
        bytes[..4].copy_from_slice(&len.to_le_bytes());
        let read = decode(&mut bytes.as_slice(), &[Type::Json], &mut Vec::new());
        assert!(read.expect_err("refused").to_string().contains("more than"));
    }

    /// Seventieth review BK3: whoever has a row that no backup takes is told which one it is, and
    /// what is in its key cannot steer the terminal.
    #[test]
    fn a_row_that_does_not_fit_is_named() {
        let column = |name, ty| corlith_db::schema::Column::new(name, ty);
        let shape = TableShape {
            name: "drafts",
            columns: vec![
                column("data", Type::Json),
                column("name", Type::Text { max: None }),
                column("place", Type::Int),
            ],
            key: &["name", "place"],
        };
        let row = vec![
            Cell::Json(json!([0, 0, 0])),
            Cell::Text("a\u{1b}[2J\u{9b}\u{202e}b".to_owned()),
            Cell::Int(7),
        ];
        let error = encode_of_within(&shape, &row, &mut Vec::new(), VALUE)
            .expect_err("too much")
            .to_string();
        let named =
            r#"the row of drafts with name = "a\u{1b}[2J\u{9b}\u{202e}b", place = 7 is too"#;
        assert!(error.contains(named), "{error}");
        encode_of(&shape, &row, &mut Vec::new()).expect("fits");
    }
}
