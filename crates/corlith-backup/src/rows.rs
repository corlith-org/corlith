//! Rows as bytes, in a form of our own that says nothing of the database they come from.
//!
//! A row is its length (`u32`, little-endian) and its values in the order of the columns. A value
//! is a byte 0 for `NULL`, or a byte 1 and the value: 16 bytes of a UUID, one of a boolean, 4 or
//! 8 of a number, 8 of a moment (microseconds since 1970), and for a text or a JSON document its
//! length (`u32`) and UTF-8.

use std::io::{ErrorKind, Read};

use corlith_core::Result;
use corlith_db::Timestamp;
use corlith_db::schema::Type;
use corlith_db::transfer::{Cell, Row};
use uuid::Uuid;

use crate::damaged;

/// The longest row in an archive.
pub(crate) const MAX_ROW: usize = 256 * 1024 * 1024;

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

/// Append `row` to `out`; false when it is longer than an archive takes.
pub(crate) fn encode(row: &Row, out: &mut Vec<u8>) -> bool {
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
            Cell::Json(value) => counted(value.to_string().as_bytes(), out),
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
    let mut rest = buffer.as_slice();
    let row = types
        .iter()
        .map(|ty| value(&mut rest, *ty))
        .collect::<Option<Row>>()
        .filter(|_| rest.is_empty());
    row.map(Some)
        .ok_or_else(|| damaged("a row is not one of its table"))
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

fn value(rest: &mut &[u8], ty: Type) -> Option<Cell> {
    if !flag(rest)? {
        return Some(Cell::Null);
    }
    Some(match ty {
        Type::Uuid => Cell::Uuid(Uuid::from_bytes(fixed(rest)?)),
        Type::Text { .. } => Cell::Text(std::str::from_utf8(counted(rest)?).ok()?.to_owned()),
        Type::Bool => Cell::Bool(flag(rest)?),
        Type::Int => Cell::Int(i32::from_le_bytes(fixed(rest)?)),
        Type::BigInt => Cell::BigInt(i64::from_le_bytes(fixed(rest)?)),
        Type::Json => Cell::Json(serde_json::from_slice(counted(rest)?).ok()?),
        Type::Timestamp => Cell::Timestamp(moment(i64::from_le_bytes(fixed(rest)?))?),
    })
}

fn moment(micros: i64) -> Option<Timestamp> {
    Timestamp::from_datetime(chrono::DateTime::from_timestamp_micros(micros)?).ok()
}
