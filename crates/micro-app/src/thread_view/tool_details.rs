use super::*;
use crate::highlight;
use gpui::{Div, StyledText};
use std::borrow::Cow;

mod file_read_result;
mod terminal_output;

pub(super) fn can_expand(call: &ToolCall) -> bool {
    command(call).is_some()
        || !call.output.trim().is_empty()
        || !call.nested.is_empty()
        || call
            .arguments
            .as_object()
            .is_some_and(|arguments| !arguments.is_empty())
}

fn command(call: &ToolCall) -> Option<&str> {
    if call.name == "bash" {
        call.arguments.get("command")?.as_str()
    } else {
        None
    }
}

fn visible_command(command: &str) -> Cow<'_, str> {
    let source = command.trim();
    let control = |c: char| matches!(c, '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\x7f');
    if !source.contains(control) {
        return Cow::Borrowed(source);
    }
    source
        .chars()
        .map(|c| match c {
            '\x7f' => '␡',
            c if control(c) => char::from_u32(0x2400 + c as u32).unwrap_or(c),
            c => c,
        })
        .collect::<String>()
        .into()
}

struct ShellResult<'a> {
    output: &'a str,
    exit: Option<i32>,
}

impl<'a> ShellResult<'a> {
    fn from_call(call: &'a ToolCall) -> Self {
        let output = call.output.trim_end();
        let failure = (call.status == ToolStatus::Failed)
            .then(|| output.split_once('\n'))
            .flatten()
            .and_then(|(first, rest)| {
                Some((first.strip_prefix("exit code ")?.parse().ok()?, rest))
            });
        let (output, exit) = failure.map_or((output, None), |(code, rest)| (rest, Some(code)));
        Self {
            output: if output == "(no output)" { "" } else { output },
            exit,
        }
    }
}

fn labeled_block(id: String) -> Div {
    div()
        .debug_selector(move || id.clone())
        .min_w_0()
        .w_full()
        .flex_none()
}

fn mono(theme: &Theme, font: &SharedString) -> Div {
    div()
        .min_w_0()
        .font_family(font.clone())
        .text_size(px(11.))
        .line_height(relative(1.625))
        .text_color(theme.text_muted)
}

fn shell_body(
    call: &ToolCall,
    command: &str,
    theme: &Theme,
    handle: &ScrollHandle,
    font: &SharedString,
) -> Div {
    let output = ShellResult::from_call(call);
    let command = visible_command(command);
    let highlighted = highlight::highlight(&command, Some("sh"), theme);
    let mut body = mono(theme, font)
        .flex()
        .flex_col()
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.code_background())
        .overflow_hidden()
        .child(
            div().w_full().min_w_0().px(px(10.)).py(px(6.)).child(
                labeled_block(format!("tool-command-{}", call.id))
                    .text_color(theme.code_foreground())
                    .child(StyledText::new(command.into_owned()).with_highlights(highlighted)),
            ),
        );
    if !output.output.is_empty() || call.status != ToolStatus::Running {
        let id = format!("tool-output-{}", call.id);
        let mut area = div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .min_w_0()
            .w_full()
            .max_h(px(320.))
            .track_scroll(handle)
            .overflow_y_scroll();
        if output.output.is_empty() {
            area = area.italic().child("No output.");
        } else {
            area = area.child(terminal_output::styled(output.output, theme));
        }
        body = body.child(
            div()
                .w_full()
                .min_w_0()
                .px(px(10.))
                .py(px(6.))
                .border_t_1()
                .border_color(theme.hairline())
                .child(area),
        );
    }
    if let Some(exit) = output.exit {
        body = body.child(
            div()
                .w_full()
                .min_w_0()
                .px(px(10.))
                .py(px(4.))
                .border_t_1()
                .border_color(theme.hairline())
                .child(
                    labeled_block(format!("tool-exit-{}", call.id))
                        .text_color(theme.error())
                        .child(format!("exit {exit}")),
                ),
        );
    }
    body
}

fn argument_rows(call: &ToolCall, theme: &Theme, font: &SharedString) -> Option<Div> {
    let arguments = call.arguments.as_object()?;
    if arguments.is_empty() {
        return None;
    }
    Some(
        mono(theme, font)
            .w_full()
            .px(px(10.))
            .py(px(6.))
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.code_background())
            .text_color(theme.code_foreground())
            .children(arguments.iter().map(|(key, value)| {
                let value_text = value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string());
                let prefix = format!("{key} ");
                let mut spans = vec![(
                    0..prefix.len(),
                    gpui::HighlightStyle {
                        color: Some(theme.text_muted),
                        ..Default::default()
                    },
                )];
                if !value.is_string() {
                    spans.extend(
                        highlight::highlight(&value_text, Some("json"), theme)
                            .into_iter()
                            .map(|(range, style)| {
                                (range.start + prefix.len()..range.end + prefix.len(), style)
                            }),
                    );
                }
                let text = format!("{prefix}{value_text}");
                div()
                    .min_w_0()
                    .w_full()
                    .child(StyledText::new(text).with_highlights(spans))
            })),
    )
}

fn raw_body(
    call: &ToolCall,
    text: String,
    handle: &ScrollHandle,
    theme: &Theme,
    font: &SharedString,
) -> impl IntoElement {
    let id = format!("tool-output-{}", call.id);
    div()
        .w_full()
        .min_w_0()
        .px(px(10.))
        .py(px(6.))
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.code_background())
        .overflow_hidden()
        .child(
            mono(theme, font)
                .id(SharedString::from(id.clone()))
                .debug_selector(move || id.clone())
                .w_full()
                .max_h(px(256.))
                .track_scroll(handle)
                .overflow_y_scroll()
                .text_color(if call.status == ToolStatus::Failed {
                    theme.error()
                } else {
                    theme.code_foreground()
                })
                .child(text),
        )
}

impl ThreadView {
    pub(super) fn render_step_details(
        &mut self,
        call: &ToolCall,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let font = SharedString::from(SettingsStore::get(cx).code_font_family.clone());
        let handle = self
            .detail_scrolls
            .entry(call.id.clone())
            .or_default()
            .clone();
        let id = format!("tool-details-{}", call.id);
        let mut column = div()
            .debug_selector(move || id.clone())
            .min_w_0()
            .flex()
            .flex_col()
            .ml(px(4.))
            .mt(px(2.))
            .gap(px(6.));
        let compact = matches!(call.name.as_str(), "edit" | "multi_edit" | "write");
        column = if compact {
            column.mb(px(2.))
        } else {
            column.mb(px(6.)).pb(px(8.))
        };
        if let Some(hub) = crate::plugin::PluginHub::get(cx)
            && let Some(entry) = hub
                .read(cx)
                .registry()
                .tool_renderers
                .iter()
                .find(|r| r.id == call.name)
                .cloned()
        {
            let props = serde_json::json!({
                "call": {
                    "id": call.id,
                    "name": call.name,
                    "arguments": call.arguments,
                    "output": call.output,
                    "status": format!("{:?}", call.status).to_lowercase(),
                }
            });
            if let Some(existing) = self.caches.plugin_tool_views.get(&call.id).cloned() {
                if self.caches.plugin_tool_props.get(&call.id) != Some(&props) {
                    self.caches
                        .plugin_tool_props
                        .insert(call.id.clone(), props.clone());
                    let hub = hub.clone();
                    let view = existing.clone();
                    cx.defer(move |cx| {
                        hub.update(cx, |hub, cx| hub.update_props(&view, props, cx));
                    });
                }
                return column.child(existing).into_any_element();
            } else if self.caches.plugin_tool_pending.insert(call.id.clone()) {
                let call_id = call.id.clone();
                let hub = hub.clone();
                let weak = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.caches.plugin_tool_pending.remove(&call_id);
                        if let Some(mounted) = hub.update(cx, |hub, cx| {
                            hub.mount("tool_renderer", &entry, props.clone(), cx)
                        }) {
                            this.caches
                                .plugin_tool_views
                                .insert(call_id.clone(), mounted);
                            this.caches.plugin_tool_props.insert(call_id, props);
                            cx.notify();
                        }
                    });
                });
            }
        }
        if let Some(command) = command(call) {
            if handle.max_offset().y + handle.offset().y <= px(8.) {
                handle.scroll_to_bottom();
            }
            return column
                .child(shell_body(call, command, theme, &handle, &font))
                .into_any_element();
        }
        if let Some(excerpt) = file_read_result::FileReadResult::from_call(call) {
            let cwd = self.thread.read(cx).cwd();
            return column
                .child(excerpt.render(&call.id, &cwd, &handle, theme, &font))
                .into_any_element();
        }
        let edits = edit_lines(call);
        let show_arguments = tool_label::is_dynamic(&call.name);
        if !edits.is_empty() {
            column = column.child(diff_box(call, &edits, theme, &font));
        }
        if show_arguments && let Some(arguments) = argument_rows(call, theme, &font) {
            column = column.child(arguments);
        }
        for nested in &call.nested {
            if tool_visible(nested, SettingsStore::get(cx).tool_call_visibility) {
                column = column.child(self.render_step(nested, theme, cx));
            }
        }
        if !call.output.is_empty() {
            column = column.child(raw_body(call, call.output.clone(), &handle, theme, &font));
        } else if !show_arguments
            && edits.is_empty()
            && call.nested.is_empty()
            && let Some(arguments) = argument_rows(call, theme, &font)
        {
            column = column.child(arguments);
        }
        column.into_any_element()
    }
}

fn diff_box(
    call: &ToolCall,
    lines: &[EditLine],
    theme: &Theme,
    font: &SharedString,
) -> impl IntoElement {
    let row = |marker: &'static str, text: &str, color: Hsla| {
        div()
            .w_full()
            .flex_none()
            .flex()
            .items_start()
            .px(px(8.))
            .bg(color.opacity(0.1))
            .child(div().w(px(14.)).flex_none().text_color(color).child(marker))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(theme.text)
                    .child(text.to_owned()),
            )
    };
    mono(theme, font)
        .id(SharedString::from(format!("tool-diff-{}", call.id)))
        .max_h(px(320.))
        .overflow_y_scroll()
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.code_background())
        .py(px(4.))
        .children(lines.iter().map(|line| match line {
            EditLine::Context(text) => row(" ", text, theme.text_muted),
            EditLine::Removed(text) => row("−", text, theme.error()),
            EditLine::Added(text) => row("+", text, theme.success()),
        }))
}

/// A line of an edit's before-and-after, for showing what it changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum EditLine {
    Context(String),
    Removed(String),
    Added(String),
}

/// The lines an edit or write replaced and put in, aligned with Myers diff (`micro_text::diff`).
pub(super) fn edit_lines(call: &ToolCall) -> Vec<EditLine> {
    let string = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let pair = |old: String, new: String| {
        micro_text::diff::diff_lines(&old, &new)
            .into_iter()
            .map(|change| match change {
                micro_text::diff::Change::Equal(line) => EditLine::Context(line.to_string()),
                micro_text::diff::Change::Delete(line) => EditLine::Removed(line.to_string()),
                micro_text::diff::Change::Insert(line) => EditLine::Added(line.to_string()),
            })
            .collect::<Vec<_>>()
    };
    match call.name.as_str() {
        "edit" => pair(
            string(&call.arguments, "old_string"),
            string(&call.arguments, "new_string"),
        ),
        "multi_edit" => call
            .arguments
            .get("edits")
            .and_then(serde_json::Value::as_array)
            .map(|edits| {
                edits
                    .iter()
                    .flat_map(|edit| pair(string(edit, "old_string"), string(edit, "new_string")))
                    .collect()
            })
            .unwrap_or_default(),
        "write" => pair(String::new(), string(&call.arguments, "content")),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::store::ThreadState;
    use crate::transcript::Transcript;
    #[cfg(feature = "dev-control")]
    use gpui::size;
    use micro_types::AgentEvent;
    use serde_json::json;

    fn bash_call(command: &str, output: &str, status: ToolStatus) -> ToolCall {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::ToolStart {
            id: "shell".into(),
            name: "bash".into(),
            arguments: json!({"command": command}),
        });
        let Some(Entry::Tool(mut call)) = transcript.entries.pop() else {
            unreachable!()
        };
        call.output = output.into();
        call.status = status;
        call
    }

    #[test]
    fn shell_command_displays_control_characters_and_keeps_source_layout() {
        assert_eq!(
            visible_command("  printf \x1b[A\n\tcat \x7f  "),
            "printf ␛[A\n\tcat ␡"
        );
    }

    #[test]
    fn shell_result_preserves_all_lines_and_separates_only_real_failure_markers() {
        let output = (1..=90)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let failure = format!("exit code 12\n{output}");
        let mut call = bash_call("build", &failure, ToolStatus::Failed);
        let result = ShellResult::from_call(&call);
        assert_eq!(result.output, output);
        assert_eq!(result.exit, Some(12));
        call.status = ToolStatus::Done;
        assert_eq!(ShellResult::from_call(&call).output, failure);
        assert_eq!(ShellResult::from_call(&call).exit, None);
        let running = bash_call("build", "", ToolStatus::Running);
        assert!(can_expand(&running));
        assert!(ShellResult::from_call(&running).output.is_empty());
        let silent = bash_call("build", "exit code 4\n(no output)", ToolStatus::Failed);
        assert_eq!(ShellResult::from_call(&silent).exit, Some(4));
        assert!(ShellResult::from_call(&silent).output.is_empty());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn expanded_shell_wraps_and_scrolls_in_the_transcript_at_both_widths() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let command = format!("printf %s {}", "long_identifier".repeat(12));
        let body = (1..=85)
            .map(|i| format!("output {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let output = format!("exit code 13\n{body}");
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = ThreadState::new("Commands", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread.clone(), window, cx);
            thread.update(cx, |thread, cx| {
                thread.shut_down();
                thread.status = ThreadStatus::Idle;
                thread.transcript.apply(AgentEvent::ToolStart {
                    id: "excerpt".into(),
                    name: "read".into(),
                    arguments: json!({"path":"src/lib.rs"}),
                });
                thread.transcript.apply(AgentEvent::ToolEnd {
                    id: "excerpt".into(),
                    name: "read".into(),
                    is_error: false,
                    output: (41..99)
                        .map(|i| format!("{i:>6}\tconst INDEX_{i}: u32 = {i};\n"))
                        .collect(),
                });
                thread.transcript.entries.push(Entry::Tool(bash_call(
                    &command,
                    &output,
                    ToolStatus::Failed,
                )));
                cx.emit(ThreadEvent::Updated);
            });
            view
        });
        cx.run_until_parked();
        let header = cx.debug_bounds("step-shell").expect("collapsed command");
        assert!(cx.debug_bounds("tool-details-shell").is_none());
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        let mut heights = Vec::new();
        for width in [1024., 360.] {
            cx.simulate_resize(size(px(width), px(900.)));
            cx.update(|_, cx| {
                view.update(cx, |view, cx| view.set_canvas_width(px(width), false, cx))
            });
            cx.run_until_parked();
            let header = cx.debug_bounds("step-shell").unwrap();
            let details = cx.debug_bounds("tool-details-shell").unwrap();
            let command = cx.debug_bounds("tool-command-shell").unwrap();
            let output = cx.debug_bounds("tool-output-shell").unwrap();
            let exit = cx.debug_bounds("tool-exit-shell").unwrap();
            assert_eq!(details.left() - header.left(), px(4.));
            assert!(header.bottom() <= command.top());
            assert!(command.bottom() <= output.top() && output.bottom() <= exit.top());
            assert_eq!(command.left(), output.left());
            assert_eq!(command.left(), exit.left());
            assert!(output.right() <= px(width));
            assert_eq!(output.size.height, px(320.));
            heights.push(command.size.height);
            let scroll = view.read_with(cx, |view, _| view.detail_scrolls["shell"].clone());
            assert!(scroll.max_offset().y > px(850.));
            assert_eq!(scroll.offset().y, -scroll.max_offset().y);
            scroll.set_offset(point(px(0.), -px(100.)));
            cx.update(|_, cx| view.update(cx, |_, cx| cx.notify()));
            cx.run_until_parked();
            assert_eq!(scroll.offset().y, -px(100.));
            scroll.scroll_to_bottom();
        }
        assert!(
            heights[1] > heights[0],
            "narrow command should wrap: {heights:?}"
        );
        let header = cx.debug_bounds("step-shell").unwrap();
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("tool-details-shell").is_none());
        let header = cx.debug_bounds("step-excerpt").unwrap();
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        let details = cx.debug_bounds("tool-details-excerpt").unwrap();
        let viewport = cx.debug_bounds("tool-output-excerpt").unwrap();
        assert_eq!(details.left() - header.left(), px(4.));
        assert_eq!(viewport.size.height, px(256.));
        assert!(viewport.top() > details.top());
        let scroll = view.read_with(cx, |view, _| view.detail_scrolls["excerpt"].clone());
        assert_eq!(scroll.offset().y, px(0.));
        assert!(scroll.max_offset().y > px(500.));
    }
}
