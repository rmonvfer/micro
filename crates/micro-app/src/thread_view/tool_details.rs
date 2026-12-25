use super::*;
use crate::highlight;
use crate::theme::{DynamicSpacing, LabelSize};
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
        .text_size(LabelSize::Small.rems())
        .line_height(relative(1.625))
        .text_color(theme.text_muted)
}

fn detail_card(body: Div, status: ToolStatus, theme: &Theme) -> Div {
    let border = if status == ToolStatus::Failed {
        theme.error_foreground().opacity(0.45)
    } else {
        theme.border_variant.opacity(0.8)
    };
    body.rounded(crate::theme::sizes::RADIUS_MD)
        .border_1()
        .border_color(border)
        .overflow_hidden()
        .when(
            matches!(
                status,
                ToolStatus::Failed | ToolStatus::Stopped | ToolStatus::Declined
            ),
            |card| card.border_dashed(),
        )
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
        .bg(theme.code_background())
        .child(
            div()
                .w_full()
                .min_w_0()
                .pr(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base06))
                .child(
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
                .pr(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base06))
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
                .pr(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base04))
                .border_t_1()
                .border_color(theme.hairline())
                .child(
                    labeled_block(format!("tool-exit-{}", call.id))
                        .text_color(theme.error())
                        .child(format!("exit {exit}")),
                ),
        );
    }
    detail_card(body, call.status, theme)
}

fn argument_rows(call: &ToolCall, theme: &Theme, font: &SharedString) -> Option<Div> {
    let arguments = call.arguments.as_object()?;
    let show = |key: &str| key != "command" || command(call).is_none();
    if !arguments.keys().any(|key| show(key)) {
        return None;
    }
    Some(
        mono(theme, font)
            .w_full()
            .pr(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base06))
            .bg(theme.code_background())
            .text_color(theme.code_foreground())
            .children(
                arguments
                    .iter()
                    .filter(|(key, _)| show(key))
                    .map(|(key, value)| {
                        let value_text = value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{value:#}"));
                        let prefix = if value_text.contains('\n') {
                            format!("{key}\n")
                        } else {
                            format!("{key} ")
                        };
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
                                        (
                                            range.start + prefix.len()..range.end + prefix.len(),
                                            style,
                                        )
                                    }),
                            );
                        }
                        let text = format!("{prefix}{value_text}");
                        div()
                            .min_w_0()
                            .w_full()
                            .child(StyledText::new(text).with_highlights(spans))
                    }),
            ),
    )
}

fn raw_body(
    call: &ToolCall,
    text: impl IntoElement,
    handle: &ScrollHandle,
    theme: &Theme,
    font: &SharedString,
) -> impl IntoElement {
    let id = format!("tool-output-{}", call.id);
    div()
        .w_full()
        .min_w_0()
        .pr(theme.spacing(DynamicSpacing::Base08))
        .py(theme.spacing(DynamicSpacing::Base06))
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
        let mut column = work_log::WorkLogRow::detail(theme)
            .debug_selector(move || id.clone())
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base04));
        let full = self.full_transcript(cx);
        let edits = edit_lines(call);
        let show_arguments = full
            || tool_label::is_dynamic(&call.name)
            || (call.output.is_empty() && edits.is_empty() && call.nested.is_empty());
        if show_arguments {
            if let Some(arguments) = argument_rows(call, theme, &font) {
                column = column.child(arguments);
            } else if !call.arguments.is_object() && !call.arguments.is_null() {
                column = column.child(mono(theme, &font).child(call.arguments.to_string()));
            }
        }
        let visibility = self.thread.read(cx).transcript_visibility(cx);
        for nested in &call.nested {
            if tool_visible(nested, visibility) {
                column = column.child(self.render_step(nested, theme, cx));
            }
        }
        if let Some(command) = command(call) {
            if handle.max_offset().y + handle.offset().y <= px(8.) {
                handle.scroll_to_bottom();
            }
            column = column.child(shell_body(call, command, theme, &handle, &font));
        } else if let Some(excerpt) = file_read_result::FileReadResult::from_call(call) {
            let cwd = self.thread.read(cx).cwd();
            column = column.child(excerpt.render(&call.id, &cwd, &handle, theme, &font));
        } else {
            if !edits.is_empty() {
                column = column.child(diff_box(call, &edits, theme, &font));
            }
            if !call.output.is_empty() {
                column = column.child(raw_body(call, call.output.clone(), &handle, theme, &font));
            }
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
            .px(theme.spacing(DynamicSpacing::Base08))
            .bg(color.opacity(0.1))
            .child(
                div()
                    .w(LabelSize::Default.rems())
                    .flex_none()
                    .text_color(color)
                    .child(marker),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(theme.text)
                    .child(text.to_owned()),
            )
    };
    detail_card(
        mono(theme, font).bg(theme.code_background()),
        call.status,
        theme,
    )
    .child(
        div()
            .id(SharedString::from(format!("tool-diff-{}", call.id)))
            .max_h(px(320.))
            .overflow_y_scroll()
            .py(theme.spacing(DynamicSpacing::Base04))
            .children(lines.iter().map(|line| match line {
                EditLine::Context(text) => row(" ", text, theme.text_muted),
                EditLine::Removed(text) => row("−", text, theme.error()),
                EditLine::Added(text) => row("+", text, theme.success()),
            })),
    )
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
            SettingsStore::update(cx, |settings| {
                settings.tool_call_visibility = ToolCallVisibility::ShowAll;
            });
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
        let group = cx.debug_bounds("tool-group-0").expect("grouped tool calls");
        cx.simulate_click(group.center(), gpui::Modifiers::default());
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
            assert_eq!(
                details.left(),
                cx.debug_bounds("step-shell-marker").unwrap().center().x
            );
            assert!(header.bottom() <= command.top());
            assert!(command.bottom() <= output.top() && output.bottom() <= exit.top());
            assert_eq!(command.left(), output.left());
            assert_eq!(command.left(), exit.left());
            assert!(output.right() <= px(width));
            assert_eq!(output.size.height, px(320.));
            assert!(cx.update(|window, cx| {
                let expected = cx.theme().error_foreground().opacity(0.45);
                window.painted_quads().iter().any(|quad| {
                    quad.border_style == gpui::BorderStyle::Dashed && quad.border_color == expected
                })
            }));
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
        assert_eq!(
            details.left(),
            cx.debug_bounds("step-shell-marker").unwrap().center().x
        );
        assert_eq!(viewport.size.height, px(256.));
        assert!(viewport.top() > details.top());
        let scroll = view.read_with(cx, |view, _| view.detail_scrolls["excerpt"].clone());
        assert_eq!(scroll.offset().y, px(0.));
        assert!(scroll.max_offset().y > px(500.));
    }
}
