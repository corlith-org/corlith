//! Entity tags of items: the current revision id, as a strong tag (`"<32 hex digits>"`).
//!
//! Reads send it as `ETag`; an update must send it back as `If-Match` (optimistic
//! concurrency: a stale tag is [`Code::PreconditionFailed`](crate::Code::PreconditionFailed),
//! none at all [`Code::PreconditionRequired`](crate::Code::PreconditionRequired)). `*` and
//! weak tags are not accepted: they would not say which revision the client changed.

use uuid::Uuid;

/// The tag of `revision`.
pub fn of(revision: Uuid) -> String {
    format!("\"{}\"", revision.simple())
}

/// The revision an `If-Match` value names: exactly one strong tag made by [`of`].
pub fn parse_if_match(value: &str) -> Option<Uuid> {
    let tag = value.trim();
    let inner = tag.strip_prefix('"')?.strip_suffix('"')?;
    if inner.len() != 32 || !inner.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Uuid::try_parse(inner).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_round_trip_and_nothing_else_parses() {
        let revision = Uuid::now_v7();
        let tag = of(revision);
        assert_eq!(parse_if_match(&tag), Some(revision));
        assert_eq!(parse_if_match(&format!(" {tag} ")), Some(revision));
        for bad in [
            "*".to_owned(),
            format!("W/{tag}"),
            revision.simple().to_string(),
            format!("{tag}, {tag}"),
            format!("\"{}\"", revision.hyphenated()),
            "\"\"".to_owned(),
            String::new(),
        ] {
            assert_eq!(parse_if_match(&bad), None, "{bad}");
        }
    }
}
