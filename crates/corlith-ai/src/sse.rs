//! An incremental decoder for `text/event-stream` bodies (the WHATWG server-sent events
//! format), shared by every streaming provider.

/// One dispatched event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SseEvent {
    /// The `event:` field; empty when the server sent none.
    pub event: String,
    /// The `data:` lines joined with `\n`.
    pub data: String,
}

/// Feeds arbitrary byte chunks in and yields complete events. Lines longer than `max_line`
/// bytes (or an event whose data grows past it) are an error, so a broken server cannot make
/// the decoder buffer without bound.
#[derive(Debug)]
pub(crate) struct SseDecoder {
    buffer: Vec<u8>,
    /// How much of `buffer` is known to hold no line break, so each byte is searched once
    /// (a line trickling in byte by byte must not cost quadratic time).
    scanned: usize,
    event: String,
    data: Option<Vec<String>>,
    data_len: usize,
    max_line: usize,
}

impl SseDecoder {
    pub(crate) fn new(max_line: usize) -> Self {
        Self {
            buffer: Vec::new(),
            scanned: 0,
            event: String::new(),
            data: None,
            data_len: 0,
            max_line,
        }
    }

    /// Add `chunk` and return every event it completed.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, String> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        // Lines are taken from `start` on and drained once at the end, so a chunk of many
        // short lines costs linear time too.
        let mut start = 0;
        while let Some(end) = self.buffer[self.scanned..]
            .iter()
            .position(|&b| b == b'\n' || b == b'\r')
            .map(|offset| offset + self.scanned)
        {
            // A `\r` at the very end might be the first half of `\r\n`: wait for more.
            if self.buffer[end] == b'\r' && end + 1 == self.buffer.len() {
                break;
            }
            let skip = if self.buffer[end] == b'\r' && self.buffer.get(end + 1) == Some(&b'\n') {
                2
            } else {
                1
            };
            let line = std::str::from_utf8(&self.buffer[start..end])
                .map_err(|_| "the event stream is not UTF-8")?
                .to_owned();
            start = end + skip;
            self.scanned = start;
            if let Some(event) = self.line(&line)? {
                events.push(event);
            }
        }
        self.buffer.drain(..start);
        // Everything left is one unfinished line (or a lone trailing `\r`, searched again).
        self.scanned = self.buffer.len().saturating_sub(1);
        if self.buffer.len() > self.max_line {
            return Err(format!(
                "an event-stream line exceeded the limit of {} bytes",
                self.max_line
            ));
        }
        Ok(events)
    }

    /// The event left when the stream ends without a final blank line.
    pub(crate) fn finish(&mut self) -> Result<Option<SseEvent>, String> {
        self.scanned = 0;
        if !self.buffer.is_empty() {
            let rest = std::mem::take(&mut self.buffer);
            let line = String::from_utf8(rest).map_err(|_| "the event stream is not UTF-8")?;
            let line = line.trim_end_matches('\r').to_owned();
            if let Some(event) = self.line(&line)? {
                return Ok(Some(event));
            }
        }
        self.line("")
    }

    fn line(&mut self, line: &str) -> Result<Option<SseEvent>, String> {
        if line.is_empty() {
            let event = std::mem::take(&mut self.event);
            self.data_len = 0;
            return Ok(self.data.take().map(|lines| SseEvent {
                event,
                data: lines.join("\n"),
            }));
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => value.clone_into(&mut self.event),
            "data" => {
                self.data_len += value.len() + 1;
                if self.data_len > self.max_line {
                    return Err(format!(
                        "an event exceeded the limit of {} bytes",
                        self.max_line
                    ));
                }
                self.data
                    .get_or_insert_with(Vec::new)
                    .push(value.to_owned());
            }
            _ => {} // `id`, `retry` and unknown fields are not used.
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(name: &str, data: &str) -> SseEvent {
        SseEvent {
            event: name.into(),
            data: data.into(),
        }
    }

    #[test]
    fn decodes_events_across_arbitrary_chunk_boundaries() {
        let stream = "event: a\r\ndata: {\"x\":1}\r\n\r\n: comment\n\ndata: one\ndata:\ndata: two\n\nevent: b\rdata: z\r\rretry: 5\nid: 1\nnofield\n\n";
        let expected = vec![
            event("a", "{\"x\":1}"),
            event("", "one\n\ntwo"),
            event("b", "z"),
        ];
        for size in [1, 2, 3, 7, stream.len()] {
            let mut decoder = SseDecoder::new(1024);
            let mut events = Vec::new();
            for chunk in stream.as_bytes().chunks(size) {
                events.extend(decoder.push(chunk).expect("decodes"));
            }
            assert_eq!(decoder.finish().expect("finish"), None, "chunk size {size}");
            assert_eq!(events, expected, "chunk size {size}");
        }
    }

    #[test]
    fn unterminated_last_event_is_returned_by_finish() {
        let mut decoder = SseDecoder::new(1024);
        assert!(decoder.push(b"data: [DONE]").expect("ok").is_empty());
        assert_eq!(decoder.finish().expect("ok"), Some(event("", "[DONE]")));
        let mut decoder = SseDecoder::new(1024);
        assert!(decoder.push(b"data: x\n").expect("ok").is_empty());
        assert_eq!(decoder.finish().expect("ok"), Some(event("", "x")));
        let mut decoder = SseDecoder::new(1024);
        assert_eq!(decoder.finish().expect("ok"), None);
    }

    #[test]
    fn limits_and_encoding_errors() {
        let mut decoder = SseDecoder::new(8);
        assert!(decoder.push(b"data: 0123456789").is_err(), "long line");
        let mut decoder = SseDecoder::new(8);
        assert!(
            decoder.push(b"data: 01234\ndata: 56789\n").is_err(),
            "big event"
        );
        let mut decoder = SseDecoder::new(64);
        assert!(decoder.push(b"data: \xff\n").is_err());
        let mut decoder = SseDecoder::new(64);
        decoder.push(b"data: \xff").expect("buffered");
        assert!(decoder.finish().is_err());
    }
}
