use micro_types::{ContentBlock, Message};
use std::fmt::Write as _;

pub fn render(messages: &[Message]) -> String {
    let mut document = String::from(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\
         <title>Micro conversation</title><style>\
         :root{color-scheme:light dark}body{max-width:52rem;margin:auto;padding:2rem 1rem;font:1rem system-ui}\
         article{padding:1rem 0;border-top:1px solid GrayText}h2{font-size:1rem}\
         pre{white-space:pre-wrap;overflow-wrap:anywhere}img{max-width:100%;height:auto}\
         </style></head><body><main><h1>Micro conversation</h1>",
    );
    for message in messages {
        let title = match message {
            Message::User { .. } => "Prompt",
            Message::Assistant(_) => "Assistant",
            Message::ToolResult { .. } => "Tool result",
        };
        let _ = write!(document, "<article><h2>{title}</h2>");
        for block in message.content() {
            match block {
                ContentBlock::Text { text } => print_text(&mut document, text),
                ContentBlock::Thinking { thinking, .. } => {
                    document.push_str("<details><summary>Thinking</summary>");
                    print_text(&mut document, thinking);
                    document.push_str("</details>");
                }
                ContentBlock::ToolCall {
                    name, arguments, ..
                } => {
                    document.push_str("<details><summary>");
                    escape(&mut document, name);
                    document.push_str("</summary>");
                    print_text(&mut document, &arguments.to_string());
                    document.push_str("</details>");
                }
                ContentBlock::Image { data, mime_type }
                    if matches!(
                        mime_type.as_str(),
                        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                    ) && data.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')
                    }) =>
                {
                    let _ = write!(
                        document,
                        "<img alt=\"Attached image\" src=\"data:{mime_type};base64,{data}\">"
                    );
                }
                ContentBlock::Image { .. } => print_text(&mut document, "Unsupported image"),
                ContentBlock::File { attachment } => print_text(&mut document, &attachment.name),
                ContentBlock::RedactedThinking { .. } => {}
            }
        }
        document.push_str("</article>");
    }
    document.push_str("</main></body></html>");
    document
}

fn print_text(document: &mut String, text: &str) {
    document.push_str("<pre>");
    escape(document, text);
    document.push_str("</pre>");
}

fn escape(document: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => document.push_str("&amp;"),
            '<' => document.push_str("&lt;"),
            '>' => document.push_str("&gt;"),
            '"' => document.push_str("&quot;"),
            '\'' => document.push_str("&#39;"),
            other => document.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_markup_is_rendered_as_text() {
        let document = render(&[Message::user("<script>alert('hello')</script>")]);
        assert!(document.contains("&lt;script&gt;alert(&#39;hello&#39;)&lt;/script&gt;"));
        assert!(!document.contains("<script>"));
    }
}
