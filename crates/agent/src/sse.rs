//! Incremental server-sent event parsing.
//!
//! Lines are read as bytes and decoded with `from_utf8_lossy` *after* a full
//! line has been assembled, so a multi-byte character split across socket
//! reads cannot corrupt the stream or panic.

use crate::AgentError;
use std::io::{BufRead, BufReader, Read};

/// Callback for one SSE event: the optional event name and joined data payload.
type SseHandler<'a> = dyn FnMut(Option<&str>, &str) -> Result<bool, AgentError> + 'a;

/// Read SSE lines until the stream ends or the callback asks to stop.
///
/// Each dispatch receives the optional `event:` name and the `data:` payload
/// (multiple `data:` lines are joined with a newline as the SSE spec requires).
pub(crate) fn read_events<R: Read>(reader: R, on: &mut SseHandler<'_>) -> Result<(), AgentError> {
    let mut reader = BufReader::new(reader);
    let mut line = Vec::new();
    let mut event: Option<String> = None;
    let mut data: Vec<String> = Vec::new();
    let mut first = true;

    loop {
        line.clear();
        let read = reader
            .read_until(b'\n', &mut line)
            .map_err(AgentError::from)?;
        let at_eof = read == 0;

        if !at_eof {
            let raw = String::from_utf8_lossy(&line);
            let mut text = raw.as_ref();
            if first {
                text = text.strip_prefix('\u{feff}').unwrap_or(text);
                first = false;
            }
            let text = text.trim_end_matches('\n').trim_end_matches('\r');

            if text.is_empty() {
                if dispatch(&mut event, &mut data, on)? {
                    return Ok(());
                }
                continue;
            }
            if text.starts_with(':') {
                continue;
            }
            if let Some(value) = text.strip_prefix("data:") {
                data.push(value.strip_prefix(' ').unwrap_or(value).to_string());
                continue;
            }
            if let Some(value) = text.strip_prefix("event:") {
                event = Some(value.strip_prefix(' ').unwrap_or(value).to_string());
                continue;
            }
            // `id:`, `retry:` and unknown fields are valid but unused here.
            continue;
        }

        // EOF: flush an event that was not terminated by a blank line.
        if dispatch(&mut event, &mut data, on)? {
            return Ok(());
        }
        if at_eof {
            return Ok(());
        }
    }
}

fn dispatch(
    event: &mut Option<String>,
    data: &mut Vec<String>,
    on: &mut SseHandler<'_>,
) -> Result<bool, AgentError> {
    if data.is_empty() {
        *event = None;
        return Ok(false);
    }
    let joined = data.join("\n");
    data.clear();
    let name = event.take();
    on(name.as_deref(), &joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn sse_parser_joins_multiline_data_and_handles_utf8() {
        let input = concat!(
            "\u{feff}: a comment\r\n",
            "event: content_block_delta\r\n",
            "data: {\"type\":\"content_block_delta\",\r\n",
            "data: \"text\":\"héllo 🚀\"}\r\n",
            "\r\n",
            "data: [DONE]\r\n",
            "\r\n",
            "data: caf\u{00e9}\r\n",
            "\r\n",
        );
        let mut seen: Vec<(Option<String>, String)> = Vec::new();
        read_events(&mut Cursor::new(input.as_bytes()), &mut |name, data| {
            seen.push((name.map(str::to_string), data.to_string()));
            Ok(false)
        })
        .unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].0.as_deref(), Some("content_block_delta"));
        assert!(seen[0].1.contains("héllo 🚀"), "{:?}", seen[0].1);
        assert_eq!(seen[1].1, "[DONE]");
        assert_eq!(seen[2].1, "café");
    }

    #[test]
    fn sse_parser_replaces_invalid_utf8_instead_of_panicking() {
        let input: &[u8] = b"data: caf\xE9\n\n";
        let mut got = String::new();
        read_events(&mut Cursor::new(input), &mut |_, data| {
            got.push_str(data);
            Ok(false)
        })
        .unwrap();
        assert!(got.starts_with("caf"), "{got}");
        assert!(got.contains('\u{fffd}'), "{got}");
    }

    #[test]
    fn sse_parser_stops_when_callback_returns_true() {
        let input = "data: one\n\ndata: two\n\n";
        let mut seen = 0;
        read_events(&mut Cursor::new(input.as_bytes()), &mut |_, _| {
            seen += 1;
            Ok(seen == 1)
        })
        .unwrap();
        assert_eq!(seen, 1);
    }
}
