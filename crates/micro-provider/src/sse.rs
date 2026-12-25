//! A minimal server-sent-events reader over an HTTP response body.

use futures::Stream;
use futures::StreamExt;
use std::ops::ControlFlow;

/// One dispatched SSE event.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

/// Incremental, pure Server-Sent Events parser.
#[derive(Debug, Default)]
pub struct SseParser {
    buffer: Vec<u8>,
    current: SseEvent,
    has_field: bool,
}

impl SseParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of bytes, invoking `on_event` for each completed event.
    /// Returns [`ControlFlow::Break`] as soon as `on_event` requests cancellation.
    pub fn feed<F>(&mut self, chunk: &[u8], mut on_event: F) -> ControlFlow<()>
    where
        F: FnMut(SseEvent) -> ControlFlow<()>,
    {
        self.buffer.extend_from_slice(chunk);

        while let Some(newline) = self.buffer.iter().position(|byte| *byte == b'\n') {
            let raw = self.buffer.drain(..=newline).collect::<Vec<u8>>();
            self.process_line(&raw, &mut on_event)?;
        }
        ControlFlow::Continue(())
    }

    /// Flush any trailing line that lacked a final `\n` and dispatch any pending event.
    pub fn finish<F>(&mut self, mut on_event: F) -> ControlFlow<()>
    where
        F: FnMut(SseEvent) -> ControlFlow<()>,
    {
        if !self.buffer.is_empty() {
            let raw = std::mem::take(&mut self.buffer);
            self.process_line(&raw, &mut on_event)?;
        }
        if self.has_field {
            self.has_field = false;
            on_event(std::mem::take(&mut self.current))?;
        }
        ControlFlow::Continue(())
    }

    fn process_line<F>(&mut self, raw: &[u8], on_event: &mut F) -> ControlFlow<()>
    where
        F: FnMut(SseEvent) -> ControlFlow<()>,
    {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim_end_matches(['\r', '\n']);

        if line.is_empty() {
            if self.has_field {
                self.has_field = false;
                return on_event(std::mem::take(&mut self.current));
            }
            return ControlFlow::Continue(());
        }

        if let Some(value) = line.strip_prefix("event:") {
            self.current.event = Some(value.trim().to_string());
            self.has_field = true;
        } else if let Some(value) = line.strip_prefix("data:") {
            if !self.current.data.is_empty() {
                self.current.data.push('\n');
            }
            self.current
                .data
                .push_str(value.strip_prefix(' ').unwrap_or(value));
            self.has_field = true;
        }
        ControlFlow::Continue(())
    }
}

/// Read an SSE byte stream until completion or until `on_event` returns [`ControlFlow::Break`].
pub async fn read_sse_stream<S, B, E, F>(mut stream: S, mut on_event: F) -> Result<(), E>
where
    S: Stream<Item = Result<B, E>> + Unpin,
    B: AsRef<[u8]>,
    F: FnMut(SseEvent) -> ControlFlow<()>,
{
    let mut parser = SseParser::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        if parser.feed(bytes.as_ref(), &mut on_event).is_break() {
            return Ok(());
        }
    }

    let _ = parser.finish(&mut on_event);
    Ok(())
}

/// Read an SSE body to completion or early cancellation, invoking `on_event` for each event.
pub async fn read_sse<F>(response: reqwest::Response, on_event: F) -> Result<(), reqwest::Error>
where
    F: FnMut(SseEvent) -> ControlFlow<()>,
{
    read_sse_stream(response.bytes_stream(), on_event).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    async fn read_chunks(chunks: &[&[u8]]) -> Vec<SseEvent> {
        let items: Vec<Result<Vec<u8>, ()>> = chunks.iter().map(|c| Ok(c.to_vec())).collect();
        let mut events = Vec::new();
        read_sse_stream(stream::iter(items), |event| {
            events.push(event);
            ControlFlow::Continue(())
        })
        .await
        .unwrap();
        events
    }

    #[tokio::test]
    async fn splits_events_on_blank_lines() {
        let events =
            read_chunks(&[b"event: a\ndata: {\"x\":1}\n\nevent: b\ndata: {\"y\":2}\n\n"]).await;
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event.as_deref(), Some("a"));
        assert_eq!(events[0].data, "{\"x\":1}");
        assert_eq!(events[1].data, "{\"y\":2}");
    }

    #[tokio::test]
    async fn joins_multiline_data_payloads() {
        let events = read_chunks(&[b"data: one\ndata: two\n\n"]).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "one\ntwo");
    }

    #[tokio::test]
    async fn ignores_comments_and_unknown_fields() {
        let events = read_chunks(&[b": keep-alive\nid: 7\ndata: payload\n\n"]).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "payload");
    }

    #[tokio::test]
    async fn flushes_trailing_eof_line_without_newline() {
        let events = read_chunks(&[b"event: done\ndata: ", b"{\"ok\":true}"]).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("done"));
        assert_eq!(events[0].data, "{\"ok\":true}");
    }

    #[tokio::test]
    async fn stops_reading_stream_on_early_break() {
        let polled = Arc::new(AtomicUsize::new(0));
        let polled_clone = Arc::clone(&polled);
        let chunks: Vec<&'static [u8]> =
            vec![b"data: first\n\n", b"data: second\n\n", b"data: third\n\n"];
        let stream = stream::iter(chunks).map(move |chunk| {
            polled_clone.fetch_add(1, Ordering::SeqCst);
            Ok::<_, ()>(chunk)
        });

        let mut events = Vec::new();
        read_sse_stream(stream, |event| {
            events.push(event);
            ControlFlow::Break(())
        })
        .await
        .unwrap();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "first");
        assert_eq!(polled.load(Ordering::SeqCst), 1);
    }
}
