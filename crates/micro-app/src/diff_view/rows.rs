use super::*;

impl Row {
    pub(super) fn file(&self) -> usize {
        match *self {
            Row::File { file }
            | Row::Note { file, .. }
            | Row::Hunk { file, .. }
            | Row::Line { file, .. }
            | Row::ShowMore { file, .. }
            | Row::Comment { file, .. }
            | Row::Draft { file } => file,
        }
    }
}

pub(super) fn line_limit(line_limits: &HashMap<String, usize>, path: &str) -> usize {
    line_limits.get(path).copied().unwrap_or(INITIAL_LINES)
}

pub(super) fn total_lines(file: &FileDiff) -> usize {
    file.hunks.iter().map(|hunk| hunk.lines.len()).sum()
}

/// The list rows for `files`: a header per file, then, unless collapsed, a
/// note or its hunks up to the file's line limit and a "show more" row for
/// the rest. Comments and the draft follow the line they end on.
pub(super) fn flatten_rows(
    files: &[Arc<FileDiff>],
    collapsed: &HashSet<String>,
    line_limits: &HashMap<String, usize>,
    inlines: &Inlines<'_>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    for (file_index, file) in files.iter().enumerate() {
        rows.push(Row::File { file: file_index });
        if collapsed.contains(&file.path) {
            continue;
        }
        if file.binary || file.hunks.is_empty() {
            let note = if file.binary {
                FileNote::Binary
            } else {
                FileNote::NoTextChanges
            };
            rows.push(Row::Note {
                file: file_index,
                note,
            });
            continue;
        }
        let limit = line_limit(line_limits, &file.path);
        let file_inlines = inlines.get(file.path.as_str());
        let mut shown = 0;
        'hunks: for (hunk_index, hunk) in file.hunks.iter().enumerate() {
            if shown >= limit {
                break;
            }
            rows.push(Row::Hunk {
                file: file_index,
                hunk: hunk_index,
            });
            for (line_index, line) in hunk.lines.iter().enumerate() {
                if shown >= limit {
                    break 'hunks;
                }
                rows.push(Row::Line {
                    file: file_index,
                    hunk: hunk_index,
                    line: line_index,
                    index: shown,
                });
                shown += 1;
                let below = file_inlines
                    .zip(LineAnchor::of(line))
                    .and_then(|(file_inlines, anchor)| file_inlines.get(&anchor));
                for inline in below.into_iter().flatten() {
                    rows.push(match *inline {
                        Inline::Comment(id) => Row::Comment {
                            file: file_index,
                            id,
                        },
                        Inline::Draft => Row::Draft { file: file_index },
                    });
                }
            }
        }
        let remaining = total_lines(file) - shown;
        if remaining > 0 {
            rows.push(Row::ShowMore {
                file: file_index,
                count: remaining.min(MORE_LINES_STEP),
            });
        }
    }
    rows
}

/// The first `lines` lines of `file`, prepared for display and highlighted
/// one hunk at a time so the parser keeps its state from line to line.
pub(super) fn highlight_file(file: &FileDiff, lines: usize, theme: &Theme) -> Vec<RenderedLine> {
    let language = highlight::language_for_path(&file.path);
    let mut rendered = Vec::with_capacity(lines);
    for hunk in &file.hunks {
        let remaining = lines - rendered.len();
        if remaining == 0 {
            break;
        }
        let texts: Vec<String> = hunk
            .lines
            .iter()
            .take(remaining)
            .map(|line| expand_tabs(&line.text))
            .collect();
        let highlights = match language.as_deref() {
            Some(language) => {
                let ranges = highlight::highlight(&texts.join("\n"), Some(language), theme);
                highlight::split_by_line(&ranges, texts.iter().map(String::len))
            }
            None => vec![Vec::new(); texts.len()],
        };
        rendered.extend(
            texts
                .into_iter()
                .zip(highlights)
                .map(|(text, highlights)| RenderedLine {
                    text: text.into(),
                    highlights,
                }),
        );
    }
    rendered
}

pub(super) fn expand_tabs(text: &str) -> String {
    if !text.contains('\t') {
        return text.to_string();
    }
    text.replace('\t', &" ".repeat(TAB_WIDTH))
}

/// A small bordered button labelled with text.
pub(super) fn text_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.control_hover();
    let active = theme.control_active();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.))
        .px(px(8.))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(theme.control_border())
        .bg(theme.control_fill())
        .cursor_pointer()
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text)
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .child(label.into())
}

/// A borderless button holding one small icon in `color`.
pub(super) fn tinted_icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    color: Hsla,
    theme: &Theme,
) -> Stateful<Div> {
    let hover = theme.control_hover();
    let active = theme.control_active();
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(theme::RADIUS_MD)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .child(icon(name, theme::ICON_SMALL, color))
}

/// A small filled button for the main action of a bar; dimmed and inert
/// when not `enabled`.
pub(super) fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: &Theme,
) -> Stateful<Div> {
    let primary = theme.controls.primary;
    let rim = primary.blend(gpui::black().opacity(0.16));
    let hover = primary.blend(gpui::white().opacity(0.10));
    let active = primary.blend(gpui::black().opacity(0.12));
    let button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .h(px(24.))
        .px(px(10.))
        .rounded(theme::RADIUS_MD)
        .border_1()
        .border_color(rim)
        .bg(primary)
        .text_size(theme::TEXT_SMALL)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.controls.on_primary)
        .child(label.into());
    if enabled {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
    } else {
        button.opacity(0.45)
    }
}

/// The row around a comment card or box, lined up with the code.
pub(super) fn comment_container() -> Div {
    div()
        .w_full()
        .pl(CODE_INDENT)
        .pr(px(12.))
        .pt(px(4.))
        .pb(px(6.))
}

/// "+12 −3" in the added and removed colors.
pub(super) fn line_counts(additions: usize, deletions: usize, colors: &DiffColors) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(4.))
        .font_family(theme::FONT_FAMILY)
        .text_size(px(11.))
        .child(div().text_color(colors.added).child(format!(
            "+{}",
            crate::usage::format_tokens(additions as u64)
        )))
        .child(div().text_color(colors.removed).child(format!(
            "−{}",
            crate::usage::format_tokens(deletions as u64)
        )))
}

/// The file name in full color after its dimmed directory, plus the
/// previous path for renames.
pub(super) fn path_label(file: &FileDiff, theme: &Theme) -> Div {
    let (directory, name) = match file.path.rfind('/') {
        Some(split) => (&file.path[..=split], &file.path[split + 1..]),
        None => ("", file.path.as_str()),
    };
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .when(!directory.is_empty(), |label| {
            label.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_color(theme.text_muted)
                    .child(directory.to_string()),
            )
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(name.to_string()),
        )
        .when_some(file.old_path.clone(), |label, old_path| {
            label.child(
                div()
                    .flex_none()
                    .pl(px(6.))
                    .text_color(theme.text_placeholder)
                    .child(format!("← {old_path}")),
            )
        })
}

pub(super) fn status_badge(status: FileStatus, theme: &Theme, colors: &DiffColors) -> Div {
    let (label, color) = match status {
        FileStatus::Added => ("A", colors.added),
        FileStatus::Untracked => ("?", colors.added),
        FileStatus::Deleted => ("D", colors.removed),
        FileStatus::Modified => ("M", theme.text_accent),
        FileStatus::Renamed => ("R", colors.renamed),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded(theme::RADIUS_SM)
        .bg(color.opacity(0.12))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(label)
}

pub(super) fn hunk_header(header: &str, theme: &Theme, wrap: bool, index: usize) -> Stateful<Div> {
    code_text(div())
        .id(("diff-hunk", index))
        .flex_none()
        .w_full()
        .px(px(8.))
        .py(px(2.5))
        .when(wrap, |row| row.whitespace_normal())
        .when(!wrap, |row| row.whitespace_nowrap().overflow_x_scroll())
        .bg(theme.element_background)
        .text_color(theme.text_muted)
        .child(header.to_string())
}

pub(super) fn diff_row(
    line: &DiffLine,
    prepared: Option<&RenderedLine>,
    theme: &Theme,
    colors: &DiffColors,
    horizontal_scroll: Option<(Pixels, Rc<Cell<Pixels>>)>,
) -> Div {
    let (background, marker, marker_color) = match line.kind {
        LineKind::Added => (Some(colors.added.opacity(0.08)), "+", colors.added),
        LineKind::Removed => (Some(colors.removed.opacity(0.08)), "−", colors.removed),
        LineKind::Context => (None, "", theme.text_muted),
    };
    let text = match prepared {
        Some(prepared) => {
            StyledText::new(prepared.text.clone()).with_highlights(prepared.highlights.clone())
        }
        None => StyledText::new(expand_tabs(&line.text)),
    };
    let code = div().flex_1().min_w_0().text_color(theme.text);
    let code = match horizontal_scroll {
        None => code.whitespace_normal().child(text),
        Some((offset, widest)) => code
            .flex()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .ml(-offset)
                    .whitespace_nowrap()
                    .child(text),
            )
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    widest.set(widest.get().max(bounds.size.width));
                }
            }),
    };
    code_text(div())
        .flex()
        .flex_none()
        .w_full()
        .items_start()
        .min_h(LINE_HEIGHT)
        .when_some(background, |row, background| row.bg(background))
        .child(gutter(line.old_line, theme))
        .child(gutter(line.new_line, theme))
        .child(
            div()
                .flex()
                .flex_none()
                .justify_center()
                .w(MARKER_WIDTH)
                .text_color(marker_color)
                .child(marker),
        )
        .child(code)
}

/// Monospace text at the diff's size and line height.
pub(super) fn code_text(element: Div) -> Div {
    element
        .font(theme::terminal_font(FontWeight::NORMAL, FontStyle::Normal))
        .text_size(px(12.))
        .line_height(LINE_HEIGHT)
}

pub(super) fn gutter(number: Option<u32>, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .justify_end()
        .w(GUTTER_WIDTH)
        .pr(px(8.))
        .text_color(theme.text_placeholder)
        .when_some(number, |gutter, number| gutter.child(number.to_string()))
}

pub(super) fn file_note(text: &'static str, theme: &Theme) -> Div {
    div()
        .px(px(12.))
        .py(px(8.))
        .text_color(theme.text_muted)
        .child(text)
}

pub(super) fn centered_note(text: &'static str, color: Hsla) -> Div {
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .text_color(color)
        .child(text)
}
