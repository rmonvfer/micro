//! The menus that open over the composer: the add menu, the slash command
//! palette, lists micro offers, and the access and effort popovers. Holds
//! their shared look and the matching, labels and mentions behind them.

use std::{ops::Range, path::Path, rc::Rc};

use gpui::{
    div, prelude::*, px, App, Div, ElementId, FontWeight, HighlightStyle, Pixels, ScrollHandle,
    SharedString, StyledText, Window,
};
use micro_types::ThinkingLevel;

use crate::{
    components::{icon, RowIcon},
    engine::{CommandSource, SlashCommand},
    fuzzy::{match_strings, StringMatchCandidate},
    theme::{self, Theme},
};

/// Height of one row in a composer menu.
pub const ROW_HEIGHT: Pixels = px(30.);
/// Text size of a menu row's title and description.
pub const ROW_TEXT: Pixels = px(13.);
/// Tallest a composer menu grows before it scrolls.
pub const PANEL_MAX_HEIGHT: Pixels = px(360.);
const MAX_MATCHES: usize = 500;

/// How a reasoning effort reads in the interface.
pub fn effort_label(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "Off",
        ThinkingLevel::Minimal => "Minimal",
        ThinkingLevel::Low => "Low",
        ThinkingLevel::Medium => "Medium",
        ThinkingLevel::High => "High",
        ThinkingLevel::XHigh => "Extra High",
        ThinkingLevel::Max => "Max",
        ThinkingLevel::Ultra => "Ultra",
    }
}

/// The command name being typed: what follows a leading `/` while no
/// whitespace has been typed yet.
pub fn slash_query(text: &str) -> Option<&str> {
    let query = text.strip_prefix('/')?;
    (!query.contains(char::is_whitespace)).then_some(query)
}

/// One string that matched a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Matched {
    /// Index of the string among those matched against.
    pub index: usize,
    /// Byte ranges of the matched characters.
    pub highlights: Vec<Range<usize>>,
}

/// Fuzzy-match `query` against `names`. Names that start with the query
/// come first, in their given order; the other matches follow, best first.
/// An empty query keeps every name, in order.
pub fn match_names<'a>(names: impl IntoIterator<Item = &'a str>, query: &str) -> Vec<Matched> {
    let names: Vec<&str> = names.into_iter().collect();
    let candidates: Vec<StringMatchCandidate> = names
        .iter()
        .enumerate()
        .map(|(index, name)| StringMatchCandidate::new(index, name))
        .collect();
    let query_lower = query.to_lowercase();
    let (mut prefixed, rest): (Vec<Matched>, Vec<Matched>) =
        match_strings(&candidates, query, false, true, MAX_MATCHES)
            .into_iter()
            .map(|found| Matched {
                index: found.candidate_id,
                highlights: found.ranges().collect(),
            })
            .partition(|matched| {
                names[matched.index]
                    .to_lowercase()
                    .starts_with(&query_lower)
            });
    prefixed.sort_by_key(|matched| matched.index);
    prefixed.extend(rest);
    prefixed
}

/// What choosing a slash command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SlashAccept {
    /// Put this in the composer for the user to finish.
    Insert(String),
    /// Run this command line now.
    Run(String),
}

/// A command taking an argument goes into the composer to be completed;
/// one without runs at once.
pub fn slash_accept(command: &SlashCommand) -> SlashAccept {
    match command.argument {
        Some(_) => SlashAccept::Insert(slash_completion(command)),
        None => SlashAccept::Run(format!("/{}", command.name)),
    }
}

/// The composer text that completes a command's name.
pub fn slash_completion(command: &SlashCommand) -> String {
    format!("/{} ", command.name)
}

/// The description shown beside a command, with how full the context is
/// for `/compact`.
pub fn slash_detail(command: &SlashCommand, context_used: Option<f32>) -> String {
    match (command.source, command.name.as_str(), context_used) {
        (CommandSource::Micro, "compact", Some(used)) => format!(
            "Compact this chat's context ({}% full)",
            (used * 100.).round() as u32
        ),
        _ => sentence_case(&command.description),
    }
}

/// The icon beside a command in the palette.
pub fn command_icon(command: &SlashCommand) -> &'static str {
    match command.source {
        CommandSource::Skill => "book-open",
        CommandSource::Prompt => "file-input",
        CommandSource::Extension => "puzzle",
        CommandSource::Micro => match command.name.as_str() {
            "help" => "circle-help",
            "model" => "cpu",
            "provider" => "server",
            "login" => "log-in",
            "logout" => "log-out",
            "auth" => "key-round",
            "sessions" | "resume" => "history",
            "session" | "debug" => "info",
            "clone" | "copy" => "copy",
            "fork" => "git-fork",
            "thinking" => "brain",
            "theme" => "palette",
            "tree" => "list-tree",
            "name" => "pencil",
            "skills" => "book-open",
            "import" => "file-input",
            "export" => "file-output",
            "share" => "share",
            "bug" => "bug",
            "remote" => "smartphone",
            "changelog" => "file-text",
            "reload" => "refresh-cw",
            "trust" => "shield-check",
            "mcp" => "plug",
            "sandbox" => "shield",
            "set" | "settings" => "settings-2",
            "hotkeys" => "keyboard",
            "new" => "square-pen",
            "clear" => "eraser",
            "bill" => "receipt",
            "why-miss" | "request" => "scan-search",
            "compact" => "minimize-2",
            "cwd" => "folder",
            "quit" => "log-out",
            _ => "code",
        },
    }
}

/// `text` with its first letter capitalized.
fn sentence_case(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// An `@` mention of `path`: relative to `cwd` when inside it, absolute
/// otherwise, quoted when it holds whitespace.
pub fn mention(path: &Path, cwd: &Path) -> String {
    let shown = match path.strip_prefix(cwd) {
        Ok(relative) if !relative.as_os_str().is_empty() => relative,
        _ => path,
    };
    let shown = shown.to_string_lossy();
    match shown.contains(char::is_whitespace) {
        true => format!("@\"{shown}\""),
        false => format!("@{shown}"),
    }
}

/// `text` with `mentions` appended, separated by spaces and followed by one.
pub fn with_mentions(text: &str, mentions: &[String]) -> String {
    if mentions.is_empty() {
        return text.to_string();
    }
    let mut result = text.to_string();
    if !result.is_empty() && !result.ends_with(char::is_whitespace) {
        result.push(' ');
    }
    result.push_str(&mentions.join(" "));
    result.push(' ');
    result
}

/// The card a composer menu or popover sits on.
pub fn popover(_radius: Pixels, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(theme::RADIUS_LG)
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.menu_surface())
        .shadow(crate::components::elevated_shadow())
        .font_family(theme::UI_FONT_FAMILY)
        .overflow_hidden()
}

/// A muted line naming what follows.
pub fn caption(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(24.))
        .px(px(14.))
        .text_size(px(11.5))
        .text_color(theme.text_placeholder)
        .child(text.into())
}

/// One row of a composer menu.
#[derive(Clone, Debug, Default)]
pub struct MenuRow {
    pub icon: Option<RowIcon>,
    pub title: SharedString,
    /// Byte ranges of the title that matched the query.
    pub highlights: Vec<Range<usize>>,
    pub detail: Option<SharedString>,
    pub checked: bool,
}

/// A run of rows under an optional caption.
#[derive(Clone, Debug, Default)]
pub struct MenuSection {
    pub caption: Option<SharedString>,
    pub rows: Vec<MenuRow>,
}

/// Rows across every section.
pub fn row_count(sections: &[MenuSection]) -> usize {
    sections.iter().map(|section| section.rows.len()).sum()
}

/// The position of row `row` among the list's children, captions included.
fn child_index(sections: &[MenuSection], row: usize) -> usize {
    let mut rows_before = 0;
    let mut children_before = 0;
    for section in sections {
        let captioned = usize::from(section.caption.is_some());
        if row < rows_before + section.rows.len() {
            return children_before + captioned + row - rows_before;
        }
        rows_before += section.rows.len();
        children_before += captioned + section.rows.len();
    }
    children_before.saturating_sub(1)
}

/// Called with the index of a row, counted across sections.
pub type RowHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A scrolling list of captioned sections. `selected` counts rows across
/// sections; with `reveal`, the list scrolls to show it.
pub struct MenuList {
    pub id: &'static str,
    pub sections: Vec<MenuSection>,
    pub selected: usize,
    pub reveal: bool,
    pub on_click: RowHandler,
    pub on_hover: RowHandler,
}

impl MenuList {
    pub fn render(mut self, scroll: &ScrollHandle, theme: &Theme) -> impl IntoElement {
        if self.reveal {
            scroll.scroll_to_item(child_index(&self.sections, self.selected));
        }
        let mut children = Vec::new();
        let mut index = 0;
        for section in std::mem::take(&mut self.sections) {
            if let Some(text) = section.caption {
                children.push(caption(text, theme).into_any_element());
            }
            for row in section.rows {
                children.push(
                    self.render_row(index, row, index == self.selected, theme)
                        .into_any_element(),
                );
                index += 1;
            }
        }
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .max_h(PANEL_MAX_HEIGHT)
            .py(px(4.))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .children(children)
    }

    fn render_row(
        &self,
        index: usize,
        row: MenuRow,
        selected: bool,
        theme: &Theme,
    ) -> impl IntoElement {
        let on_click = self.on_click.clone();
        let on_hover = self.on_hover.clone();
        let highlight = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        let highlights: Vec<_> = row
            .highlights
            .iter()
            .map(|range| (range.clone(), highlight))
            .collect();
        let hover_fill = theme.control_hover();
        let active_fill = theme.control_active();
        let hairline = theme.hairline();
        div()
            .id(ElementId::NamedInteger(self.id.into(), index as u64))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(ROW_HEIGHT)
            .mx(px(4.))
            .px(px(10.))
            .rounded(theme::RADIUS_MD)
            .border_1()
            .border_color(if selected {
                hairline
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .when(selected, |row| row.bg(hover_fill))
            .hover(move |row| row.bg(hover_fill).border_color(hairline))
            .active(move |row| row.bg(active_fill).border_color(hairline))
            .on_click(move |_, window, cx| on_click(index, window, cx))
            .on_hover(move |hovered, window, cx| {
                if *hovered {
                    on_hover(index, window, cx)
                }
            })
            .children(
                row.icon
                    .map(|icon| icon.render(px(16.), theme.text_muted, theme)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .text_size(ROW_TEXT)
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(260.))
                            .truncate()
                            .text_color(theme.text)
                            .child(StyledText::new(row.title).with_highlights(highlights)),
                    )
                    .children(row.detail.map(|detail| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.text_placeholder)
                            .child(detail)
                    })),
            )
            .when(row.checked, |line| {
                line.child(icon("check", theme::ICON_XSMALL, theme.text))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn command(name: &str, argument: Option<&str>, source: CommandSource) -> SlashCommand {
        SlashCommand {
            name: name.into(),
            argument: argument.map(str::to_string),
            description: "summarize the conversation to reclaim context".into(),
            source,
        }
    }

    #[test]
    fn prefix_matches_lead_in_their_given_order() {
        let names = [
            "clone",
            "copywriting",
            "compact",
            "mongodb-connection",
            "copy",
        ];
        let order: Vec<usize> = match_names(names, "co")
            .into_iter()
            .map(|matched| matched.index)
            .collect();
        assert_eq!(&order[..3], &[1, 2, 4]);
        assert_eq!(order.len(), 5);
    }

    #[test]
    fn efforts_read_as_words() {
        assert_eq!(effort_label(ThinkingLevel::Medium), "Medium");
        assert_eq!(effort_label(ThinkingLevel::XHigh), "Extra High");
        assert_eq!(effort_label(ThinkingLevel::Off), "Off");
        assert_eq!(effort_label(ThinkingLevel::Max), "Max");
        assert_eq!(effort_label(ThinkingLevel::Ultra), "Ultra");
    }

    #[test]
    fn slash_query_stops_at_whitespace() {
        assert_eq!(slash_query("/"), Some(""));
        assert_eq!(slash_query("/com"), Some("com"));
        assert_eq!(slash_query("/model gpt"), None);
        assert_eq!(slash_query("hello"), None);
        assert_eq!(slash_query(" /model"), None);
    }

    #[test]
    fn names_filter_by_fuzzy_match() {
        let names = ["help", "compact", "copy", "model"];
        let all = match_names(names, "");
        assert_eq!(
            all.iter().map(|found| found.index).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        let found = match_names(names, "cpt");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].index, 1);
        let found = match_names(names, "mod");
        assert_eq!(found[0].index, 3);
        assert_eq!(found[0].highlights, vec![0..3]);
        assert!(match_names(names, "xyz").is_empty());
    }

    #[test]
    fn commands_with_arguments_are_completed_not_run() {
        let resume = command("resume", Some("[id]"), CommandSource::Micro);
        let compact = command("compact", None, CommandSource::Micro);
        assert_eq!(
            slash_accept(&resume),
            SlashAccept::Insert("/resume ".into())
        );
        assert_eq!(slash_accept(&compact), SlashAccept::Run("/compact".into()));
    }

    #[test]
    fn compact_says_how_full_the_context_is() {
        let compact = command("compact", None, CommandSource::Micro);
        assert_eq!(
            slash_detail(&compact, Some(0.618)),
            "Compact this chat's context (62% full)"
        );
        assert_eq!(
            slash_detail(&compact, None),
            "Summarize the conversation to reclaim context"
        );
        let skill = command("compact", None, CommandSource::Skill);
        assert_eq!(
            slash_detail(&skill, Some(0.5)),
            "Summarize the conversation to reclaim context"
        );
    }

    #[test]
    fn mentions_are_relative_inside_the_workspace() {
        let cwd = PathBuf::from("/work/app");
        assert_eq!(
            mention(Path::new("/work/app/src/main.rs"), &cwd),
            "@src/main.rs"
        );
        assert_eq!(mention(Path::new("/etc/hosts"), &cwd), "@/etc/hosts");
        assert_eq!(mention(Path::new("/work/app"), &cwd), "@/work/app");
        assert_eq!(
            mention(Path::new("/work/app/My Notes.md"), &cwd),
            "@\"My Notes.md\""
        );
    }

    #[test]
    fn mentions_append_with_single_spaces() {
        let mentions = vec!["@a.rs".to_string(), "@b.rs".to_string()];
        assert_eq!(with_mentions("", &mentions), "@a.rs @b.rs ");
        assert_eq!(with_mentions("look at", &mentions), "look at @a.rs @b.rs ");
        assert_eq!(with_mentions("look at ", &mentions), "look at @a.rs @b.rs ");
        assert_eq!(with_mentions("keep", &[]), "keep");
    }

    #[test]
    fn rows_map_to_children_past_captions() {
        let section = |caption: Option<&str>, rows: usize| MenuSection {
            caption: caption.map(SharedString::from),
            rows: vec![MenuRow::default(); rows],
        };
        let sections = vec![section(Some("Add"), 1), section(Some("Skills"), 2)];
        assert_eq!(child_index(&sections, 0), 1);
        assert_eq!(child_index(&sections, 1), 3);
        assert_eq!(child_index(&sections, 2), 4);
        let plain = vec![section(None, 3)];
        assert_eq!(child_index(&plain, 2), 2);
    }
}
