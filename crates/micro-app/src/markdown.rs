//! Markdown parsing and rendering for assistant messages.
//!
//! Source text is parsed once into a tree of blocks whose inline styles are
//! stored semantically (bold, code, link, ...). Colors are resolved from the
//! theme at render time so theme switches apply without reparsing.

mod code_block;

const BODY_LINE_HEIGHT: f32 = 1.5;
const CODE_TEXT_RATIO: f32 = 0.875;

use crate::settings::{BrowserLinkTarget, SettingsStore};
use crate::theme::{DynamicSpacing, IconSize, LabelSize};
use std::{cell::RefCell, mem, ops::Range};

use code_block::{fence_title, MarkdownCodeBlock};

use gpui::{
    canvas, div, prelude::*, px, relative, AnyElement, App, ElementId, FontStyle, FontWeight,
    HighlightStyle, InteractiveText, Pixels, Point, Role, ScrollHandle, SharedString,
    StrikethroughStyle, StyledText, UnderlineStyle, Window,
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::{
    components::icon,
    composer_glass::ComposerGlass,
    highlight,
    theme::{self, Appearance, Theme},
};

type TextPositionHandler = dyn FnOnce(Point<Pixels>, &mut Window, &mut App);

pub(super) struct TextReveal {
    byte: usize,
    after_layout: Box<TextPositionHandler>,
}

impl TextReveal {
    pub(super) fn new(
        byte: usize,
        after_layout: impl FnOnce(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            byte,
            after_layout: Box::new(after_layout),
        }
    }

    pub(super) fn overlay(self, text: &StyledText, horizontal: Option<ScrollHandle>) -> AnyElement {
        let layout = text.layout().clone();
        canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                if let Some(mut point) = layout.position_for_index(self.byte) {
                    window.defer(cx, move |window, cx| {
                        if let Some(scroll) = horizontal {
                            let bounds = scroll.bounds();
                            let min = bounds.left() + px(16.);
                            let max = bounds.right() - px(16.);
                            if min < max {
                                let offset = scroll.offset();
                                let delta = point.x - point.x.clamp(min, max);
                                let x = (offset.x - delta).clamp(-scroll.max_offset().x, px(0.));
                                if x != offset.x {
                                    scroll.set_offset(gpui::point(x, offset.y));
                                    point.x += x - offset.x;
                                    window.refresh();
                                }
                            }
                        }
                        (self.after_layout)(point, window, cx);
                    });
                }
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }
}

#[derive(Default)]
pub(super) struct TextMatches {
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub reveal: Option<TextReveal>,
}

/// Sizes and fonts the reader chose for rendered markdown.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownStyle {
    pub text_size: Pixels,
    pub code_font: SharedString,
}

impl Default for MarkdownStyle {
    fn default() -> Self {
        Self {
            text_size: LabelSize::Default.rems().to_pixels(px(16.)),
            code_font: SharedString::new_static(theme::FONT_FAMILY),
        }
    }
}

const BULLETS: [&str; 3] = ["•", "◦", "▪"];

/// Parsed markdown, ready to render. Parse once per text change, render every frame.
pub struct Markdown {
    source: String,
    blocks: Vec<Block>,
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, PartialEq)]
enum Block {
    Paragraph(Inline),
    Heading {
        level: u8,
        content: Inline,
    },
    BlockQuote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    CodeBlock(CodeBlock),
    Table {
        alignments: Vec<Alignment>,
        header: Vec<Inline>,
        rows: Vec<Vec<Inline>>,
    },
    Rule,
}

#[derive(Debug, Default, PartialEq)]
struct ListItem {
    checked: Option<bool>,
    blocks: Vec<Block>,
}

type CachedHighlights = (Appearance, Vec<(Range<usize>, HighlightStyle)>);

#[derive(Debug)]
struct CodeBlock {
    language: Option<String>,
    title: Option<String>,
    code: SharedString,
    /// Syntax highlights computed for the last appearance rendered.
    highlights: RefCell<Option<CachedHighlights>>,
}

impl PartialEq for CodeBlock {
    fn eq(&self, other: &Self) -> bool {
        self.language == other.language && self.title == other.title && self.code == other.code
    }
}

/// A run of text with styled spans. Spans are sorted, non-overlapping, and
/// only cover text that differs from the surrounding default style.
#[derive(Debug, Default, PartialEq)]
struct Inline {
    text: SharedString,
    spans: Vec<(Range<usize>, InlineStyle)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strikethrough: bool,
    code: bool,
    link: Option<SharedString>,
}

impl InlineStyle {
    fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

impl Markdown {
    pub fn new(source: &str) -> Self {
        Self {
            source: source.to_string(),
            blocks: BlockBuilder::parse(source),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    #[cfg(test)]
    #[allow(dead_code)]
    pub fn render(
        &self,
        id: impl Into<ElementId>,
        theme: &Theme,
        style: &MarkdownStyle,
    ) -> AnyElement {
        self.render_with_matches(id, theme, style, &|_| TextMatches::default())
    }

    pub(super) fn visit_text(&self, mut visit: impl FnMut(usize, &str)) {
        let mut index = 0;
        for block in &self.blocks {
            block.visit_text(&mut |text| {
                visit(index, text);
                index += 1;
            });
        }
    }

    pub(crate) fn render_with_matches(
        &self,
        id: impl Into<ElementId>,
        theme: &Theme,
        style: &MarkdownStyle,
        matches: &dyn Fn(usize) -> TextMatches,
    ) -> AnyElement {
        self.render_with_capture(id, theme, style, matches, None)
    }

    pub(crate) fn render_with_capture(
        &self,
        id: impl Into<ElementId>,
        theme: &Theme,
        style: &MarkdownStyle,
        matches: &dyn Fn(usize) -> TextMatches,
        capture: Option<&ComposerGlass>,
    ) -> AnyElement {
        let mut renderer = Renderer {
            theme,
            style,
            next_id: 0,
            next_semantic_id: 0,
            matches,
            capture,
            text_index: 0,
        };
        div()
            .id(id)
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(style.text_size)
            .line_height(relative(BODY_LINE_HEIGHT))
            .text_color(theme.text)
            .children(
                self.blocks
                    .iter()
                    .map(|block| renderer.render_block(block, 0)),
            )
            .into_any_element()
    }
}

impl Block {
    fn visit_text(&self, visit: &mut impl FnMut(&str)) {
        match self {
            Self::Paragraph(inline)
            | Self::Heading {
                content: inline, ..
            } => visit(&inline.text),
            Self::BlockQuote(blocks) => {
                for block in blocks {
                    block.visit_text(visit);
                }
            }
            Self::List { items, .. } => {
                for block in items.iter().flat_map(|item| &item.blocks) {
                    block.visit_text(visit);
                }
            }
            Self::CodeBlock(code) => visit(&code.code),
            Self::Table {
                alignments,
                header,
                rows,
            } => {
                let columns = alignments
                    .len()
                    .max(header.len())
                    .max(rows.iter().map(Vec::len).max().unwrap_or(0))
                    .max(1);
                for row in (!header.is_empty())
                    .then_some(header)
                    .into_iter()
                    .chain(rows)
                {
                    for index in 0..columns {
                        visit(row.get(index).map_or("", |cell| cell.text.as_ref()));
                    }
                }
            }
            Self::Rule => {}
        }
    }
}

/// Containers that hold blocks while their children are being parsed.
enum Frame {
    Root(Vec<Block>),
    BlockQuote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<ListItem>,
    },
    Item(ListItem),
}

struct TableBuilder {
    alignments: Vec<Alignment>,
    header: Vec<Inline>,
    rows: Vec<Vec<Inline>>,
    row: Vec<Inline>,
}

struct CodeBuilder {
    language: Option<String>,
    title: Option<String>,
    code: String,
}

/// Turns pulldown-cmark events into a block tree. Tolerates unbalanced
/// events so partially streamed input never panics.
struct BlockBuilder {
    frames: Vec<Frame>,
    text: String,
    spans: Vec<(Range<usize>, InlineStyle)>,
    bold: usize,
    italic: usize,
    strikethrough: usize,
    links: Vec<SharedString>,
    heading: Option<u8>,
    code: Option<CodeBuilder>,
    table: Option<TableBuilder>,
}

impl BlockBuilder {
    fn parse(source: &str) -> Vec<Block> {
        let options =
            Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
        let mut builder = Self {
            frames: vec![Frame::Root(Vec::new())],
            text: String::new(),
            spans: Vec::new(),
            bold: 0,
            italic: 0,
            strikethrough: 0,
            links: Vec::new(),
            heading: None,
            code: None,
            table: None,
        };
        for event in Parser::new_ext(source, options) {
            builder.event(event);
        }
        builder.finish()
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some(code) = &mut self.code {
                    code.code.push_str(&text);
                } else {
                    self.push_text(&text, self.current_style());
                }
            }
            Event::Code(text) | Event::InlineMath(text) => {
                let style = InlineStyle {
                    code: true,
                    ..self.current_style()
                };
                self.push_text(&text, style);
            }
            Event::DisplayMath(text) => {
                self.flush_paragraph();
                self.push_block(Block::CodeBlock(CodeBlock {
                    language: None,
                    title: None,
                    code: text.to_string().into(),
                    highlights: RefCell::new(None),
                }));
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                if let Some(code) = &mut self.code {
                    code.code.push_str(&text);
                } else {
                    self.push_text(&text, self.current_style());
                }
            }
            Event::FootnoteReference(label) => {
                self.push_text(&format!("[{label}]"), self.current_style());
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(code) = &mut self.code {
                    code.code.push('\n');
                } else {
                    self.push_text("\n", self.current_style());
                }
            }
            Event::Rule => {
                self.flush_paragraph();
                self.push_block(Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if let Some(Frame::Item(item)) = self.frames.last_mut() {
                    item.checked = Some(checked);
                }
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.flush_paragraph(),
            Tag::Heading { level, .. } => {
                self.flush_paragraph();
                self.heading = Some(heading_level(level));
            }
            Tag::BlockQuote(_) => {
                self.flush_paragraph();
                self.frames.push(Frame::BlockQuote(Vec::new()));
            }
            Tag::CodeBlock(kind) => {
                self.flush_paragraph();
                let (language, title) = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let (token, meta) =
                            info.split_once(char::is_whitespace).unwrap_or((&info, ""));
                        let language = token
                            .split([',', '{'])
                            .next()
                            .filter(|token| !token.is_empty())
                            .map(str::to_string);
                        (language, fence_title(meta).map(str::to_owned))
                    }
                    CodeBlockKind::Indented => (None, None),
                };
                self.code = Some(CodeBuilder {
                    language,
                    title,
                    code: String::new(),
                });
            }
            Tag::List(start) => {
                self.flush_paragraph();
                self.frames.push(Frame::List {
                    start,
                    items: Vec::new(),
                });
            }
            Tag::Item => {
                self.flush_paragraph();
                self.frames.push(Frame::Item(ListItem::default()));
            }
            Tag::Table(alignments) => {
                self.flush_paragraph();
                self.table = Some(TableBuilder {
                    alignments,
                    header: Vec::new(),
                    rows: Vec::new(),
                    row: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.row.clear();
                }
            }
            Tag::TableCell => self.clear_inline(),
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::Strikethrough => self.strikethrough += 1,
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.links.push(dest_url.to_string().into());
            }
            Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::MetadataBlock(_) => self.flush_paragraph(),
            Tag::Superscript | Tag::Subscript => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.flush_paragraph(),
            TagEnd::Heading(_) => {
                let level = self.heading.take().unwrap_or(1);
                let content = self.take_inline();
                if !content.text.trim().is_empty() {
                    self.push_block(Block::Heading { level, content });
                }
            }
            TagEnd::BlockQuote(_) => {
                self.flush_paragraph();
                if matches!(self.frames.last(), Some(Frame::BlockQuote(_))) {
                    self.close_frame();
                }
            }
            TagEnd::CodeBlock => self.close_code_block(),
            TagEnd::List(_) => {
                self.flush_paragraph();
                if matches!(self.frames.last(), Some(Frame::List { .. })) {
                    self.close_frame();
                }
            }
            TagEnd::Item => {
                self.flush_paragraph();
                if matches!(self.frames.last(), Some(Frame::Item(_))) {
                    self.close_frame();
                }
            }
            TagEnd::Table => self.close_table(),
            TagEnd::TableHead => {
                if let Some(table) = &mut self.table {
                    table.header = mem::take(&mut table.row);
                }
            }
            TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    let row = mem::take(&mut table.row);
                    table.rows.push(row);
                }
            }
            TagEnd::TableCell => {
                let cell = self.take_inline();
                if let Some(table) = &mut self.table {
                    table.row.push(cell);
                }
            }
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Strikethrough => self.strikethrough = self.strikethrough.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                self.links.pop();
            }
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::MetadataBlock(_) => self.flush_paragraph(),
            TagEnd::Superscript | TagEnd::Subscript => {}
        }
    }

    fn current_style(&self) -> InlineStyle {
        InlineStyle {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strikethrough: self.strikethrough > 0,
            code: false,
            link: self.links.last().cloned(),
        }
    }

    fn push_text(&mut self, text: &str, style: InlineStyle) {
        if text.is_empty() {
            return;
        }
        let range = self.text.len()..self.text.len() + text.len();
        self.text.push_str(text);
        if style.is_plain() {
            return;
        }
        match self.spans.last_mut() {
            Some((last_range, last_style))
                if last_range.end == range.start && *last_style == style =>
            {
                last_range.end = range.end;
            }
            _ => self.spans.push((range, style)),
        }
    }

    fn take_inline(&mut self) -> Inline {
        Inline {
            text: mem::take(&mut self.text).into(),
            spans: mem::take(&mut self.spans),
        }
    }

    fn clear_inline(&mut self) {
        self.text.clear();
        self.spans.clear();
    }

    /// Emit buffered inline content as a paragraph. Tight list items carry
    /// text without paragraph tags, so this also runs at block boundaries.
    fn flush_paragraph(&mut self) {
        if self.text.trim().is_empty() {
            self.clear_inline();
            return;
        }
        let trimmed_len = self.text.trim_end().len();
        self.text.truncate(trimmed_len);
        self.spans.retain_mut(|(range, _)| {
            range.end = range.end.min(trimmed_len);
            range.start < range.end
        });
        let inline = self.take_inline();
        if let Some(table) = &mut self.table {
            table.row.push(inline);
        } else {
            self.push_block(Block::Paragraph(inline));
        }
    }

    fn push_block(&mut self, block: Block) {
        match self.frames.last_mut() {
            Some(Frame::Root(blocks) | Frame::BlockQuote(blocks)) => blocks.push(block),
            Some(Frame::Item(item)) => item.blocks.push(block),
            Some(Frame::List { items, .. }) => match items.last_mut() {
                Some(item) => item.blocks.push(block),
                None => items.push(ListItem {
                    checked: None,
                    blocks: vec![block],
                }),
            },
            None => self.frames.push(Frame::Root(vec![block])),
        }
    }

    /// Pop the innermost container and attach it to its parent.
    fn close_frame(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        match frame {
            Frame::Root(blocks) => {
                self.frames.push(Frame::Root(blocks));
            }
            Frame::BlockQuote(blocks) => self.push_block(Block::BlockQuote(blocks)),
            Frame::List { start, items } => self.push_block(Block::List { start, items }),
            Frame::Item(item) => match self.frames.last_mut() {
                Some(Frame::List { items, .. }) => items.push(item),
                _ => {
                    for block in item.blocks {
                        self.push_block(block);
                    }
                }
            },
        }
    }

    fn close_code_block(&mut self) {
        let Some(mut code) = self.code.take() else {
            return;
        };
        if code.code.ends_with('\n') {
            code.code.pop();
        }
        self.push_block(Block::CodeBlock(CodeBlock {
            language: code.language,
            title: code.title,
            code: code.code.into(),
            highlights: RefCell::new(None),
        }));
    }

    fn close_table(&mut self) {
        self.clear_inline();
        let Some(mut table) = self.table.take() else {
            return;
        };
        if !table.row.is_empty() {
            let row = mem::take(&mut table.row);
            table.rows.push(row);
        }
        self.push_block(Block::Table {
            alignments: table.alignments,
            header: table.header,
            rows: table.rows,
        });
    }

    fn finish(mut self) -> Vec<Block> {
        self.close_code_block();
        self.close_table();
        self.flush_paragraph();
        while self.frames.len() > 1 {
            self.close_frame();
        }
        match self.frames.pop() {
            Some(Frame::Root(blocks)) => blocks,
            _ => Vec::new(),
        }
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Builds elements for one render pass, handing out element ids that are
/// stable as long as the block tree is unchanged.
struct Renderer<'a> {
    theme: &'a Theme,
    style: &'a MarkdownStyle,
    next_id: usize,
    next_semantic_id: usize,
    matches: &'a dyn Fn(usize) -> TextMatches,
    capture: Option<&'a ComposerGlass>,
    text_index: usize,
}

impl Renderer<'_> {
    fn next_text_matches(
        &mut self,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
    ) -> TextMatches {
        let TextMatches {
            highlights: extra,
            reveal,
        } = (self.matches)(self.text_index);
        self.text_index += 1;
        let highlights = if extra.is_empty() {
            highlights
        } else {
            gpui::combine_highlights(highlights, extra).collect()
        };
        TextMatches { highlights, reveal }
    }

    fn next_id(&mut self, name: &'static str) -> ElementId {
        self.next_id += 1;
        ElementId::named_usize(name, self.next_id)
    }

    fn semantic_id(&mut self, role: &'static str) -> ElementId {
        self.next_semantic_id += 1;
        ElementId::named_usize(role, self.next_semantic_id)
    }

    fn render_block(&mut self, block: &Block, depth: usize) -> AnyElement {
        let theme = self.theme;
        match block {
            Block::Paragraph(inline) => self.render_inline(inline, Alignment::None),
            Block::Heading { level, content } => self.render_heading(*level, content),
            Block::BlockQuote(blocks) => div()
                .id(self.semantic_id("markdown-quote"))
                .role(Role::Blockquote)
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .w_full()
                .min_w_0()
                .pl(theme.spacing(DynamicSpacing::Base12))
                .border_l_1()
                .border_color(theme.text_accent.opacity(0.52))
                .children(blocks.iter().map(|block| self.render_block(block, depth)))
                .into_any_element(),
            Block::List { start, items } => self.render_list(*start, items, depth),
            Block::CodeBlock(code_block) => self.render_code_block(code_block),
            Block::Table {
                alignments,
                header,
                rows,
            } => self.render_table(alignments, header, rows),
            Block::Rule => div()
                .w_full()
                .h(px(1.))
                .my(theme.spacing(DynamicSpacing::Base04))
                .bg(self.theme.hairline())
                .into_any_element(),
        }
    }

    fn render_inline(&mut self, inline: &Inline, alignment: Alignment) -> AnyElement {
        let theme = self.theme;
        let mut highlights = Vec::with_capacity(inline.spans.len());
        let mut font_overrides = Vec::new();
        let mut link_ranges = Vec::new();
        let mut link_urls = Vec::new();
        for (range, style) in &inline.spans {
            let mut highlight = HighlightStyle::default();
            if style.bold {
                highlight.font_weight = Some(FontWeight::BOLD);
            }
            if style.italic {
                highlight.font_style = Some(FontStyle::Italic);
            }
            if style.strikethrough {
                highlight.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                });
            }
            if style.code {
                highlight.background_color =
                    Some(theme.editor_background.blend(theme.text.opacity(0.075)));
                font_overrides.push((range.clone(), self.style.code_font.clone()));
            }
            if let Some(url) = &style.link {
                highlight.color = Some(theme.text_accent);
                highlight.underline = Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(theme.text_accent),
                    wavy: false,
                });
                link_ranges.push(range.clone());
                link_urls.push(url.clone());
            }
            highlights.push((range.clone(), highlight));
        }

        let TextMatches { highlights, reveal } = self.next_text_matches(highlights);
        let text = StyledText::new(inline.text.clone())
            .with_highlights(highlights)
            .with_font_family_overrides(font_overrides);
        let overlay = reveal.map(|reveal| reveal.overlay(&text, None));
        let capture = self
            .capture
            .filter(|_| matches!(alignment, Alignment::Left | Alignment::None))
            .map(|capture| capture.capture(&text));
        let container = div().w_full().min_w_0().relative();
        if link_ranges.is_empty() {
            return container
                .child(text)
                .children(overlay)
                .children(capture)
                .into_any_element();
        }
        let interactive = InteractiveText::new(self.next_id("markdown-text"), text).on_click(
            link_ranges,
            move |index, window, cx| {
                if let Some(url) = link_urls.get(index) {
                    let preview = cx.try_global::<SettingsStore>().is_some_and(|_| {
                        SettingsStore::get(cx).browser_link_target == BrowserLinkTarget::Preview
                    });
                    if preview && (url.starts_with("https://") || url.starts_with("http://")) {
                        window.dispatch_action(
                            Box::new(crate::workspace::OpenBrowserLink(url.to_string())),
                            cx,
                        );
                    } else {
                        cx.open_url(url);
                    }
                }
            },
        );
        container
            .child(interactive)
            .children(overlay)
            .children(capture)
            .into_any_element()
    }

    fn render_heading(&mut self, level: u8, content: &Inline) -> AnyElement {
        let (size, weight) = match level {
            1 => (self.style.text_size * 1.45, FontWeight::SEMIBOLD),
            2 => (self.style.text_size * 1.25, FontWeight::SEMIBOLD),
            3 => (self.style.text_size * 1.125, FontWeight::SEMIBOLD),
            4 => (self.style.text_size, FontWeight::SEMIBOLD),
            5 => (self.style.text_size, FontWeight::MEDIUM),
            _ => (self.style.text_size * 0.925, FontWeight::MEDIUM),
        };
        let theme = self.theme;
        div()
            .id(self.semantic_id("markdown-heading"))
            .role(Role::Heading)
            .aria_level(usize::from(level))
            .w_full()
            .min_w_0()
            .text_size(size)
            .font_weight(weight)
            .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
            .pt(theme.spacing(DynamicSpacing::Base02))
            .when(level == 6, |heading| heading.text_color(theme.text_muted))
            .child(self.render_inline(content, Alignment::None))
            .into_any_element()
    }

    fn render_list(&mut self, start: Option<u64>, items: &[ListItem], depth: usize) -> AnyElement {
        let theme = self.theme;
        let minimum_marker_width = IconSize::Small.px(theme).max(px(16.));
        let marker_width = start
            .map(|start| start.saturating_add(items.len().saturating_sub(1) as u64))
            .map_or(minimum_marker_width, |last| {
                let digits = last.checked_ilog10().unwrap_or(0) + 1;
                (self.style.text_size * (digits as f32 * 0.62 + 0.25)).max(minimum_marker_width)
            });
        let mut list = div()
            .id(self.semantic_id("markdown-list"))
            .role(Role::List)
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .w_full()
            .min_w_0();
        for (index, item) in items.iter().enumerate() {
            let marker = match (item.checked, start) {
                (Some(checked), _) => div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .mt(theme.spacing(DynamicSpacing::Base03))
                    .size(IconSize::Small.rems())
                    .rounded(theme::sizes::RADIUS_SM)
                    .border_1()
                    .border_color(if checked {
                        theme.text_accent
                    } else {
                        theme.control_border()
                    })
                    .when(checked, |checkbox| {
                        checkbox.child(icon("check", IconSize::XSmall.px(theme), theme.text_accent))
                    })
                    .into_any_element(),
                (None, Some(start)) => div()
                    .text_color(theme.text_muted)
                    .child(format!("{}.", start.saturating_add(index as u64)))
                    .into_any_element(),
                (None, None) => div()
                    .text_color(theme.text_muted)
                    .child(BULLETS[depth % BULLETS.len()])
                    .into_any_element(),
            };
            let content = div()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base04))
                .flex_1()
                .min_w_0()
                .children(
                    item.blocks
                        .iter()
                        .map(|block| self.render_block(block, depth + 1)),
                );
            list = list.child(
                div()
                    .id(self.semantic_id("markdown-list-item"))
                    .role(Role::ListItem)
                    .flex()
                    .items_start()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .w_full()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_end()
                            .w(marker_width)
                            .child(marker),
                    )
                    .child(content),
            );
        }
        list.into_any_element()
    }

    fn render_code_block(&mut self, code_block: &CodeBlock) -> AnyElement {
        let theme = self.theme;
        let highlights = {
            let mut cache = code_block.highlights.borrow_mut();
            let cached = cache
                .as_ref()
                .filter(|(appearance, _)| *appearance == theme.appearance)
                .map(|(_, highlights)| highlights.clone());
            match cached {
                Some(highlights) => highlights,
                None => {
                    let highlights = highlight::highlight(
                        &code_block.code,
                        code_block.language.as_deref(),
                        theme,
                    );
                    *cache = Some((theme.appearance, highlights.clone()));
                    highlights
                }
            }
        };

        let id = self.next_id("markdown-code");
        let matches = self.next_text_matches(highlights);
        MarkdownCodeBlock {
            id,
            index: self.next_id,
            language: code_block.language.as_deref().unwrap_or("text").to_owned(),
            title: code_block.title.clone(),
            code: code_block.code.clone(),
            matches,
            capture: self.capture.cloned(),
            font: self.style.code_font.clone(),
            text_size: self.style.text_size * CODE_TEXT_RATIO,
            theme: theme.clone(),
        }
        .into_any_element()
    }

    fn render_table(
        &mut self,
        alignments: &[Alignment],
        header: &[Inline],
        rows: &[Vec<Inline>],
    ) -> AnyElement {
        let theme = self.theme;
        let column_count = alignments
            .len()
            .max(header.len())
            .max(rows.iter().map(Vec::len).max().unwrap_or(0))
            .max(1);
        let table_id = self.next_id("markdown-table");
        let table_index = self.next_id;
        let empty = Inline::default();
        let row_count = rows.len() + usize::from(!header.is_empty());
        let mut grid = div()
            .id("grid")
            .role(Role::Table)
            .aria_row_count(row_count)
            .aria_column_count(column_count)
            .flex()
            .flex_col()
            .w_full()
            .min_w(gpui::rems(6.) * column_count as f32)
            .text_size(self.style.text_size * 0.9)
            .line_height(relative(BODY_LINE_HEIGHT));

        let all_rows = (!header.is_empty())
            .then_some(header)
            .into_iter()
            .chain(rows.iter().map(Vec::as_slice));
        for (row_index, row) in all_rows.enumerate() {
            let is_header = row_index == 0 && !header.is_empty();
            let cell_role = if is_header {
                Role::ColumnHeader
            } else {
                Role::Cell
            };
            let mut cells = div()
                .id(("row", row_index))
                .role(Role::Row)
                .grid()
                .grid_cols(column_count as u16)
                .w_full()
                .min_w_0()
                .when(is_header, |row| {
                    row.bg(theme.panel_background)
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!is_header && row_index % 2 == 0, |row| {
                    row.bg(theme.text.opacity(0.025))
                });
            for column in 0..column_count {
                let cell = row.get(column).unwrap_or(&empty);
                let alignment = alignments.get(column).copied().unwrap_or(Alignment::None);
                cells = cells.child(
                    div()
                        .id(("cell", column))
                        .role(cell_role)
                        .debug_selector(move || {
                            format!("markdown-table-cell-{table_index}-{row_index}-{column}")
                        })
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .py(theme.spacing(DynamicSpacing::Base04))
                        .min_w_0()
                        .border_color(theme.border_variant)
                        .when(column > 0, |cell| cell.border_l_1())
                        .when(row_index > 0, |cell| cell.border_t_1())
                        .map(|cell| match alignment {
                            Alignment::Center => cell.text_center(),
                            Alignment::Right => cell.text_right(),
                            Alignment::Left | Alignment::None => cell,
                        })
                        .child(self.render_inline(cell, alignment)),
                );
            }
            grid = grid.child(cells);
        }
        div()
            .w_full()
            .min_w_0()
            .border_1()
            .border_color(theme.border_variant)
            .rounded(theme::sizes::RADIUS_MD)
            .bg(theme.card_surface())
            .overflow_hidden()
            .child(
                div()
                    .id(table_id)
                    .debug_selector(move || format!("markdown-table-scroll-{table_index}"))
                    .w_full()
                    .min_w_0()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .child(grid),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Inline {
        Inline {
            text: text.to_string().into(),
            spans: Vec::new(),
        }
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(plain(text))
    }

    fn code_block(language: Option<&str>, title: Option<&str>, code: &str) -> Block {
        Block::CodeBlock(CodeBlock {
            language: language.map(str::to_string),
            title: title.map(str::to_string),
            code: code.to_string().into(),
            highlights: RefCell::new(None),
        })
    }

    #[test]
    fn parses_headings_paragraphs_and_rules() {
        let markdown = Markdown::new("# Title\n\nSome text\nnext line\n\n---\n\n###### Small");
        assert_eq!(
            markdown.source(),
            "# Title\n\nSome text\nnext line\n\n---\n\n###### Small"
        );
        assert_eq!(
            markdown.blocks,
            vec![
                Block::Heading {
                    level: 1,
                    content: plain("Title"),
                },
                paragraph("Some text\nnext line"),
                Block::Rule,
                Block::Heading {
                    level: 6,
                    content: plain("Small"),
                },
            ]
        );
    }

    #[test]
    fn records_inline_styles_as_spans() {
        let markdown = Markdown::new("a **b** *c* ~~d~~ `e` [f](https://x.dev)");
        let [Block::Paragraph(inline)] = markdown.blocks.as_slice() else {
            panic!("expected one paragraph, got {:?}", markdown.blocks);
        };
        assert_eq!(inline.text.as_ref(), "a b c d e f");
        let styles: Vec<(&str, InlineStyle)> = inline
            .spans
            .iter()
            .map(|(range, style)| (&inline.text[range.clone()], style.clone()))
            .collect();
        assert_eq!(
            styles,
            vec![
                (
                    "b",
                    InlineStyle {
                        bold: true,
                        ..InlineStyle::default()
                    }
                ),
                (
                    "c",
                    InlineStyle {
                        italic: true,
                        ..InlineStyle::default()
                    }
                ),
                (
                    "d",
                    InlineStyle {
                        strikethrough: true,
                        ..InlineStyle::default()
                    }
                ),
                (
                    "e",
                    InlineStyle {
                        code: true,
                        ..InlineStyle::default()
                    }
                ),
                (
                    "f",
                    InlineStyle {
                        link: Some("https://x.dev".into()),
                        ..InlineStyle::default()
                    }
                ),
            ]
        );
    }

    #[test]
    fn parses_fenced_and_unterminated_code_blocks() {
        let markdown = Markdown::new("```rust\nfn main() {}\n```\n\n```python title=x\nprint(1)\n");
        assert_eq!(
            markdown.blocks,
            vec![
                code_block(Some("rust"), None, "fn main() {}"),
                code_block(Some("python"), Some("x"), "print(1)"),
            ]
        );

        let streaming = Markdown::new("Intro\n\n```");
        assert_eq!(
            streaming.blocks,
            vec![paragraph("Intro"), code_block(None, None, "")]
        );
    }

    #[test]
    fn parses_nested_and_task_lists() {
        let markdown = Markdown::new("1. one\n   - nested\n2. two\n\n- [x] done\n- [ ] todo\n");
        assert_eq!(
            markdown.blocks,
            vec![
                Block::List {
                    start: Some(1),
                    items: vec![
                        ListItem {
                            checked: None,
                            blocks: vec![
                                paragraph("one"),
                                Block::List {
                                    start: None,
                                    items: vec![ListItem {
                                        checked: None,
                                        blocks: vec![paragraph("nested")],
                                    }],
                                },
                            ],
                        },
                        ListItem {
                            checked: None,
                            blocks: vec![paragraph("two")],
                        },
                    ],
                },
                Block::List {
                    start: None,
                    items: vec![
                        ListItem {
                            checked: Some(true),
                            blocks: vec![paragraph("done")],
                        },
                        ListItem {
                            checked: Some(false),
                            blocks: vec![paragraph("todo")],
                        },
                    ],
                },
            ]
        );
    }

    #[test]
    fn parses_tables_and_block_quotes() {
        let markdown = Markdown::new("| a | b |\n|:--|--:|\n| 1 | 2 |\n\n> quoted\n");
        assert_eq!(
            markdown.blocks,
            vec![
                Block::Table {
                    alignments: vec![Alignment::Left, Alignment::Right],
                    header: vec![plain("a"), plain("b")],
                    rows: vec![vec![plain("1"), plain("2")]],
                },
                Block::BlockQuote(vec![paragraph("quoted")]),
            ]
        );
    }

    #[test]
    fn never_panics_on_partial_input() {
        let source =
            "# H\n> - [x] **bold `co\n| a | b |\n|---|\n```rs\nlet x = 1;\n  ~~~\n[link](http";
        for end in (0..=source.len()).filter(|&end| source.is_char_boundary(end)) {
            let markdown = Markdown::new(&source[..end]);
            assert_eq!(markdown.source(), &source[..end]);
        }
    }
}
