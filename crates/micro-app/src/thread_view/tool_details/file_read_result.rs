use super::*;
use crate::components::TruncateText;
use crate::theme::{DynamicSpacing, LabelSize};

pub(super) struct FileReadResult<'a> {
    path: &'a str,
    first: usize,
    last: usize,
    lines: Vec<&'a str>,
}

impl<'a> FileReadResult<'a> {
    pub(super) fn from_call(call: &'a ToolCall) -> Option<Self> {
        if call.name != "read"
            || matches!(
                call.status,
                ToolStatus::Failed | ToolStatus::Stopped | ToolStatus::Declined
            )
        {
            return None;
        }
        let path = call.arguments.get("path")?.as_str()?;
        let mut lines = Vec::new();
        let mut first: Option<usize> = None;
        for line in call.output.lines() {
            let (number, text) = line.split_once('\t')?;
            let number: usize = number.trim_start().parse().ok()?;
            if number == 0 || first.get_or_insert(number).checked_add(lines.len())? != number {
                return None;
            }
            lines.push(text);
        }
        let first = first?;
        Some(Self {
            path,
            first,
            last: first + (lines.len() - 1),
            lines,
        })
    }

    pub(super) fn render(
        self,
        id: &str,
        cwd: &Path,
        handle: &ScrollHandle,
        theme: &Theme,
        font: &SharedString,
    ) -> Div {
        let path = Path::new(self.path);
        let path = path.strip_prefix(cwd).unwrap_or(path).to_string_lossy();
        let (directory, name) = path
            .rsplit_once('/')
            .map_or(("", path.as_ref()), |(directory, name)| {
                (&path[..directory.len() + 1], name)
            });
        let range = if self.first == self.last {
            format!("L{}", self.first)
        } else {
            format!("L{}-{}", self.first, self.last)
        };
        let header = div()
            .min_w_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .border_b_1()
            .border_color(theme.hairline())
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base06))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .truncate_text()
                            .text_color(theme.text_muted)
                            .child(directory.to_owned()),
                    )
                    .child(
                        div()
                            .max_w_full()
                            .flex_shrink_0()
                            .truncate_text()
                            .text_color(theme.text)
                            .child(name.to_owned()),
                    ),
            )
            .child(div().flex_none().child(range));
        let language = highlight::language_for_path(self.path);
        let source = self.lines.join("\n");
        let spans = highlight::highlight(&source, language.as_deref(), theme);
        let per_line = highlight::split_by_line(&spans, self.lines.iter().map(|line| line.len()));
        let digits = self.last.to_string().len();
        let id = format!("tool-output-{id}");
        let contents = div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .aria_label("File contents")
            .tab_index(0)
            .track_scroll(handle)
            .overflow_y_scroll()
            .max_h(px(256.))
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base06))
            .w_full()
            .min_w_0()
            .children(self.lines.into_iter().zip(per_line).enumerate().map(
                |(index, (line, spans))| {
                    div()
                        .min_w_0()
                        .w_full()
                        .flex()
                        .items_start()
                        .gap(theme.spacing(DynamicSpacing::Base12))
                        .child(
                            div()
                                .flex_none()
                                .text_color(theme.text_muted.opacity(0.8))
                                .child(format!("{:>digits$}", self.first + index)),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .min_h(LabelSize::Small.rems() * 1.625)
                                .flex_1()
                                .text_color(theme.code_foreground())
                                .child(StyledText::new(line.to_owned()).with_highlights(spans)),
                        )
                },
            ));
        mono(theme, font)
            .min_w_0()
            .w_full()
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.code_background())
            .overflow_hidden()
            .child(header)
            .child(contents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::Transcript;
    use micro_types::AgentEvent;
    use serde_json::json;

    #[test]
    fn file_reads_use_actual_numbers_and_leave_truncated_or_failed_results_intact() {
        let mut transcript = Transcript::default();
        transcript.apply(AgentEvent::ToolStart {
            id: "read".into(),
            name: "read".into(),
            arguments: json!({"path":"src/lib.rs","offset":42}),
        });
        let Some(Entry::Tool(mut call)) = transcript.entries.pop() else {
            unreachable!()
        };
        call.output = "    42\tfn main() {\n    43\t\treturn;\n    44\t}\n".into();
        let result = FileReadResult::from_call(&call).unwrap();
        assert_eq!((result.first, result.last), (42, 44));
        assert_eq!(result.lines, ["fn main() {", "\treturn;", "}"]);
        call.status = ToolStatus::Failed;
        assert!(FileReadResult::from_call(&call).is_none());
        call.status = ToolStatus::Done;
        call.output = "    42\tpartial\n… 40 characters omitted …\n    46\tlater".into();
        assert!(FileReadResult::from_call(&call).is_none());
    }
}
