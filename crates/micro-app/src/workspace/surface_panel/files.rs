//! Project file navigation and previews for right-panel surfaces.

mod source;

use crate::components::FadeText;
use std::{
    cell::Cell,
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::{ensure, Context as _, Result};
use gpui::{
    div, img, list, prelude::*, px, uniform_list, App, ClickEvent, Context, EventEmitter,
    FocusHandle, Focusable, ListAlignment, ListState, ObjectFit, Pixels, Render, ScrollEvent,
    SharedString, Subscription, Task, Window,
};
use unicode_width::UnicodeWidthStr;

use crate::{
    components::{
        button, icon, icon_button, tooltip, tree_row_icon, DragPreview, IconButton, ListItem,
        RowIcon,
    },
    composer::{Composer, ComposerEvent, ProjectFileDrag},
    markdown::{Markdown, MarkdownStyle, TextMatches},
    mentions::{FileIndex, IndexEntry},
    settings::SettingsStore,
    sidebar::navigation_selection,
    text_input::{TextInput, TextInputEvent},
    theme::{
        self, sizes::LIST_INDENT, ActiveThemeExt as _, ButtonSize, DynamicSpacing, IconSize,
        LabelSize, Theme,
    },
};

const MAX_TEXT_BYTES: u64 = 512 * 1024;

pub(super) struct OpenFile(pub PathBuf);

pub(super) struct FilesSurface {
    pub root: PathBuf,
    children: BTreeMap<String, Vec<IndexEntry>>,
    expanded: HashSet<String>,
    visible: Vec<(IndexEntry, usize)>,
    search: gpui::Entity<TextInput>,
    query: String,
    selected: Option<String>,
    _subscription: gpui::Subscription,
    loading: bool,
    error: Option<String>,
    task: Option<Task<()>>,
    focus: FocusHandle,
}

impl EventEmitter<OpenFile> for FilesSurface {}

impl FilesSurface {
    pub fn new(root: PathBuf, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search files", cx));
        let subscription = cx.subscribe(&search, |this: &mut Self, input, event, cx| {
            match event {
                TextInputEvent::Changed => this.query = input.read(cx).text().trim().to_lowercase(),
                TextInputEvent::Cancelled => {
                    input.update(cx, |field, cx| field.set_text("", cx));
                    this.query.clear();
                }
                TextInputEvent::Confirmed => {
                    if let Some((entry, _)) = this.visible.iter().find(|(entry, _)| !entry.is_dir) {
                        this.selected = Some(entry.path.clone());
                        cx.emit(OpenFile(this.root.join(&entry.path)));
                    }
                    return;
                }
            }
            this.update_rows();
            cx.notify();
        });
        let mut files = Self {
            root,
            search,
            query: String::new(),
            selected: None,
            _subscription: subscription,
            children: BTreeMap::new(),
            expanded: HashSet::new(),
            visible: Vec::new(),
            loading: false,
            error: None,
            task: None,
            focus: cx.focus_handle(),
        };
        files.refresh(cx);
        files
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let root = self.root.clone();
        let job = cx.background_executor().spawn(async move {
            let mut by_parent = BTreeMap::<String, Vec<IndexEntry>>::new();
            for entry in FileIndex::try_build(&root)?.entries() {
                by_parent
                    .entry(entry.dir().to_owned())
                    .or_default()
                    .push(entry.clone());
            }
            Ok::<_, std::io::Error>(by_parent)
        });
        self.task = Some(cx.spawn(async move |entity, cx| {
            let children = job.await;
            let _ = entity.update(cx, |this, cx| {
                match children {
                    Ok(children) => this.children = children,
                    Err(error) => this.error = Some(format!("{}: {error}", this.root.display())),
                }
                this.loading = false;
                this.update_rows();
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn update_rows(&mut self) {
        self.visible = visible_entries(&self.children, &self.expanded, &self.query);
    }

    fn row(
        &self,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (entry, depth) = &self.visible[index];
        let path = entry.path.clone();
        let folder = entry.is_dir;
        let expanded = self.expanded.contains(&path) || !self.query.is_empty();
        let selected = self.selected.as_ref() == Some(&path);
        let indent_padding = DynamicSpacing::Base06.rems(cx);
        let drag_label: SharedString = entry.name().to_owned().into();
        let drag_icon = if folder {
            RowIcon::Directory
        } else {
            RowIcon::File(path.clone().into())
        };
        let row_background = if selected {
            navigation_selection(theme)
        } else {
            theme.tab_active_background
        };
        ListItem::new(("project-file", index))
            .selected(selected)
            .indent(*depth)
            .render(theme)
            .when(index == 0, |row| {
                row.debug_selector(|| "files-first-row".into())
            })
            .when(index + 1 == self.visible.len(), |row| {
                row.debug_selector(|| "files-last-row".into())
            })
            .h(theme::PANEL_HEADER_HEIGHT.rems(cx))
            .when(selected, |row| row.bg(row_background))
            .cursor_pointer()
            .aria_label(entry.name().to_owned())
            .text_size(LabelSize::Default.rems())
            .children((0..*depth).map(|level| {
                div()
                    .absolute()
                    .left(indent_padding + LIST_INDENT * level as f32)
                    .top_0()
                    .bottom_0()
                    .w(px(1.))
                    .bg(theme.border_variant)
            }))
            .tooltip(tooltip(path.clone()))
            .on_drag(
                ProjectFileDrag(self.root.join(&path)),
                move |_, _, _, cx| {
                    cx.new(|_| DragPreview {
                        icon: drag_icon.clone(),
                        label: drag_label.clone(),
                    })
                },
            )
            .child(tree_row_icon(&path, folder.then_some(expanded), theme))
            .child(
                FadeText::new(entry.name().to_owned(), row_background)
                    .group(
                        "list-item",
                        theme.tab_active_background.blend(theme.ghost_hover),
                        theme
                            .tab_active_background
                            .blend(theme.ghost_element_active),
                    )
                    .render()
                    .flex_1(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if folder {
                    if !this.expanded.remove(&path) {
                        this.expanded.insert(path.clone());
                    }
                    this.update_rows();
                    cx.notify();
                } else {
                    this.selected = Some(path.clone());
                    cx.emit(OpenFile(this.root.join(&path)));
                }
            }))
    }
}

fn visible_entries(
    children: &BTreeMap<String, Vec<IndexEntry>>,
    expanded: &HashSet<String>,
    query: &str,
) -> Vec<(IndexEntry, usize)> {
    let mut matches = HashSet::new();
    if !query.is_empty() {
        for entry in children
            .values()
            .flatten()
            .filter(|entry| entry.path.to_lowercase().contains(query))
        {
            matches.insert(entry.path.as_str());
            for (end, _) in entry.path.match_indices('/') {
                matches.insert(&entry.path[..end]);
            }
        }
    }
    let mut visible = Vec::new();
    let mut pending = Vec::new();
    let push = |pending: &mut Vec<(IndexEntry, usize)>, parent: &str, depth| {
        if let Some(entries) = children.get(parent) {
            pending.extend(entries.iter().rev().map(|entry| (entry.clone(), depth)));
        }
    };
    push(&mut pending, "", 0);
    while let Some((entry, depth)) = pending.pop() {
        if !query.is_empty() && !matches.contains(entry.path.as_str()) {
            continue;
        }
        if entry.is_dir && (!query.is_empty() || expanded.contains(&entry.path)) {
            push(&mut pending, &entry.path, depth + 1);
        }
        visible.push((entry, depth));
    }
    visible
}

impl Focusable for FilesSurface {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }
}

impl Render for FilesSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let search_focused = self.search.focus_handle(cx).is_focused(window);
        let rows = uniform_list(
            "files-tree",
            self.visible.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let theme = cx.theme().clone();
                range.map(|index| this.row(index, &theme, cx)).collect()
            }),
        )
        .min_h_0()
        .flex_1()
        .mx(theme.spacing(DynamicSpacing::Base06))
        .mb(theme.spacing(DynamicSpacing::Base04));
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .text_size(LabelSize::Small.rems())
            .bg(theme.tab_active_background)
            .child(
                div()
                    .debug_selector(|| "files-search-toolbar".into())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .h(theme.panel_toolbar_height())
                    .px(theme.spacing(DynamicSpacing::Base06))
                    .child(
                        crate::components::input_frame(search_focused, &theme)
                            .id("files-search")
                            .debug_selector(|| "files-search-field".into())
                            .flex_1()
                            .min_w_0()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .px(theme.spacing(DynamicSpacing::Base06))
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| {
                                window.focus(&this.search.focus_handle(cx), cx)
                            }))
                            .child(icon("search", IconSize::Small.rems(), theme.text_muted))
                            .child(div().min_w_0().flex_1().child(self.search.clone())),
                    )
                    .when(self.query.is_empty() && self.children.len() > 1, |bar| {
                        bar.child(
                            IconButton::new(
                                "files-fold-all",
                                if self.expanded.is_empty() {
                                    "chevrons-up-down"
                                } else {
                                    "chevrons-down-up"
                                },
                            )
                            .size(ButtonSize::Medium)
                            .render(&theme)
                            .tooltip(tooltip(if self.expanded.is_empty() {
                                "Expand all folders"
                            } else {
                                "Collapse all folders"
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.expanded.is_empty() {
                                    this.expanded.extend(
                                        this.children
                                            .keys()
                                            .filter(|path| !path.is_empty())
                                            .cloned(),
                                    );
                                } else {
                                    this.expanded.clear();
                                }
                                this.update_rows();
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        IconButton::new("refresh-files", "rotate-ccw")
                            .size(ButtonSize::Medium)
                            .render(&theme)
                            .debug_selector(|| "files-refresh-button".into())
                            .tooltip(tooltip("Refresh files"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
                    ),
            )
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .id("files-load-error")
                        .debug_selector(|| "files-load-error".into())
                        .role(gpui::Role::Button)
                        .tab_index(0)
                        .cursor_pointer()
                        .p(theme.spacing(crate::theme::DynamicSpacing::Base16))
                        .text_size(LabelSize::Small.rems())
                        .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
                        .text_color(theme.status.error)
                        .child(format!("{error}. Click to retry."))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
            })
            .when(self.visible.is_empty() && self.error.is_none(), |view| {
                view.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .p(theme.spacing(DynamicSpacing::Base16))
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .when(self.loading, |body| {
                            body.child(crate::components::spinner(
                                "indexing-files",
                                IconSize::Medium.px(&theme),
                                theme.text_muted,
                            ))
                            .child("Loading files…")
                        })
                        .when(!self.loading && !self.query.is_empty(), |body| {
                            body.child("No matching files").child(
                                button("clear-file-filter", None, "Clear search", &theme).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.search.update(cx, |field, cx| field.set_text("", cx));
                                        this.query.clear();
                                        this.update_rows();
                                        window.focus(&this.search.focus_handle(cx), cx);
                                        cx.notify();
                                    }),
                                ),
                            )
                        })
                        .when(!self.loading && self.query.is_empty(), |body| {
                            body.child("No files in this project").child(
                                button("reveal-project", Some("folder"), "Open folder", &theme)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.open_with_system(&this.root)
                                    })),
                            )
                        }),
                )
            })
            .child(rows)
    }
}

struct TextPreview {
    lines: Vec<SharedString>,
    snapshot: Option<source::Snapshot>,
}

pub(super) struct FileComment(pub String);

struct LineComment {
    line: usize,
    excerpt: String,
    input: gpui::Entity<TextInput>,
    _subscription: Subscription,
}

struct SourceEditor {
    input: gpui::Entity<Composer>,
    draft: Arc<source::Draft>,
    _subscription: Subscription,
}

#[allow(clippy::large_enum_variant)]
enum Preview {
    Loading,
    Text(TextPreview),
    Image(PathBuf),
    Unavailable(String),
}

pub(super) struct FilePreview {
    pub path: PathBuf,
    attachment_name: Option<String>,
    root: PathBuf,
    content: Preview,
    editor: Option<SourceEditor>,
    editing: bool,
    markdown: Option<Markdown>,
    rendered: bool,
    line_comment: Option<LineComment>,
    pub(super) review_subscription: Option<Subscription>,
    focus: FocusHandle,
    task: Option<Task<()>>,
    lines: ListState,
    default_wrap: bool,
    wrap_override: Option<bool>,
    scroll_left: Pixels,
    widest_line: Rc<Cell<Pixels>>,
    _settings: Subscription,
    _drafts: Subscription,
}

const PREVIEW_LINE_HEIGHT: Pixels = px(19.);
const LINE_NUMBER_WIDTH: Pixels = px(48.);
const LINE_NUMBER_GAP: Pixels = px(12.);

impl FilePreview {
    pub fn new(root: PathBuf, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let mut preview = Self::loading(root, path, cx);
        preview.refresh(false, cx);
        preview
    }

    pub(super) fn for_attachment(
        path: PathBuf,
        name: String,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut preview = Self::loading(PathBuf::new(), path, cx);
        let lines: Vec<_> = text.lines().map(preview_line_text).collect();
        preview.lines.reset(lines.len());
        preview.content = Preview::Text(TextPreview {
            lines,
            snapshot: None,
        });
        preview.attachment_name = Some(name);
        preview
    }

    pub(super) fn name(&self) -> String {
        self.attachment_name
            .clone()
            .unwrap_or_else(|| crate::store::project_name(&self.path))
    }

    pub(super) fn is_attachment(&self) -> bool {
        self.attachment_name.is_some()
    }

    fn loading(root: PathBuf, path: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            root,
            path,
            attachment_name: None,
            content: Preview::Loading,
            editor: None,
            editing: false,
            markdown: None,
            rendered: false,
            line_comment: None,
            review_subscription: None,
            focus: cx.focus_handle(),
            task: None,
            lines: ListState::new(0, ListAlignment::Top, px(120.)),
            default_wrap: SettingsStore::get(cx).diff_word_wrap,
            wrap_override: None,
            scroll_left: Pixels::ZERO,
            widest_line: Rc::default(),
            _settings: cx.observe_global::<SettingsStore>(|preview, cx| {
                let was_wrapped = preview.word_wrap();
                preview.default_wrap = SettingsStore::get(cx).diff_word_wrap;
                if preview.word_wrap() != was_wrapped {
                    preview.reflow(cx);
                }
            }),
            _drafts: cx.observe_global::<source::DraftRegistry>(|preview, cx| {
                preview.sync_saved_draft(cx);
            }),
        }
    }

    fn word_wrap(&self) -> bool {
        self.wrap_override.unwrap_or(self.default_wrap)
    }

    fn reflow(&mut self, cx: &mut Context<Self>) {
        self.scroll_left = Pixels::ZERO;
        self.lines.remeasure();
        cx.notify();
    }

    fn refresh(&mut self, media_retry: bool, cx: &mut Context<Self>) {
        if self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.draft.state().dirty())
        {
            self.retry_save(cx);
            return;
        }
        if let Preview::Image(path) = &self.content {
            gpui::ImageSource::from(path.clone()).remove_asset(cx);
        }
        let root = self.root.clone();
        let path = self.path.clone();
        self.content = Preview::Loading;
        let job = cx
            .background_executor()
            .spawn(async move { read_preview(&root, &path) });
        self.task = Some(cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |this, cx| {
                this.content = match result {
                    Ok(preview) => preview,
                    Err(error) => {
                        if media_retry {
                            crate::toast::error("Could not read file", format!("{error:#}"), cx);
                        }
                        Preview::Unavailable(error.to_string())
                    }
                };
                this.lines.reset(match &this.content {
                    Preview::Text(text) => text.lines.len(),
                    _ => 0,
                });
                this.scroll_left = Pixels::ZERO;
                this.widest_line.set(Pixels::ZERO);
                this.editor = None;
                this.editing = false;
                this.update_markdown();
                if cx
                    .try_global::<source::DraftRegistry>()
                    .is_some_and(|drafts| {
                        drafts
                            .entries
                            .contains_key(&(this.root.clone(), this.path.clone()))
                    })
                {
                    this.open_editor(None, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn open_editor(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        if self.editor.is_none() {
            let key = (self.root.clone(), self.path.clone());
            let cached = cx
                .try_global::<source::DraftRegistry>()
                .and_then(|drafts| drafts.entries.get(&key))
                .cloned();
            let draft = cached.or_else(|| {
                let Preview::Text(text) = &self.content else {
                    return None;
                };
                text.snapshot
                    .as_ref()
                    .filter(|snapshot| snapshot.writable())
                    .cloned()
                    .map(source::Draft::new)
                    .map(Arc::new)
            });
            let Some(draft) = draft else {
                return;
            };
            let input = cx.new(|cx| Composer::for_source(&draft.state().text, cx));
            let subscription = cx.subscribe(&input, |preview, input, event: &ComposerEvent, cx| {
                if matches!(event, ComposerEvent::Changed) {
                    let Some(editor) = &preview.editor else {
                        return;
                    };
                    let draft = editor.draft.clone();
                    let revision = draft.edit(input.read(cx).text().to_owned());
                    preview.save_after(draft, revision, Duration::from_millis(450), cx);
                }
            });
            self.editor = Some(SourceEditor {
                input,
                draft,
                _subscription: subscription,
            });
        }
        self.editing = true;
        self.rendered = false;
        self.line_comment = None;
        if let (Some(window), Some(editor)) = (window, &self.editor) {
            window.focus(&editor.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn save_after(
        &mut self,
        draft: Arc<source::Draft>,
        revision: u64,
        delay: Duration,
        cx: &mut Context<Self>,
    ) {
        let key = (self.root.clone(), self.path.clone());
        cx.default_global::<source::DraftRegistry>()
            .entries
            .insert(key.clone(), draft.clone());
        let background = cx.background_executor().clone();
        cx.spawn(async move |_, cx| {
            background.timer(delay).await;
            let saving = draft.clone();
            background.spawn(async move { saving.save(revision) }).await;
            let state = draft.state();
            if state.revision != revision {
                return;
            }
            cx.update(|app| {
                let entries = &mut app.global_mut::<source::DraftRegistry>().entries;
                if !state.dirty()
                    && entries
                        .get(&key)
                        .is_some_and(|cached| Arc::ptr_eq(cached, &draft))
                {
                    entries.remove(&key);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn sync_saved_draft(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let state = editor.draft.state();
        if !matches!(&self.content, Preview::Text(text) if text.snapshot.as_ref().is_some_and(|previous| previous.text == state.snapshot.text))
        {
            let lines: Vec<_> = state.snapshot.text.lines().map(preview_line_text).collect();
            self.lines.reset(lines.len());
            self.content = Preview::Text(TextPreview {
                lines,
                snapshot: Some(state.snapshot),
            });
            self.update_markdown();
        }
        cx.notify();
    }

    fn retry_save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let draft = editor.draft.clone();
        let revision = draft.retry();
        self.save_after(draft, revision, Duration::ZERO, cx);
    }

    fn update_markdown(&mut self) {
        self.markdown = match &self.content {
            Preview::Text(text)
                if self
                    .path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        matches!(
                            extension.to_ascii_lowercase().as_str(),
                            "md" | "markdown" | "mdown"
                        )
                    }) =>
            {
                text.snapshot
                    .as_ref()
                    .map(|snapshot| Markdown::new(&snapshot.text))
            }
            _ => None,
        };
        if self.markdown.is_none() {
            self.rendered = false;
        }
    }

    fn begin_line_comment(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Preview::Text(text) = &self.content else {
            return;
        };
        let Some(excerpt) = text
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.text.lines().nth(line))
        else {
            return;
        };
        let mut characters = excerpt.chars();
        let mut excerpt: String = characters.by_ref().take(2_048).collect();
        if characters.next().is_some() {
            excerpt.push('…');
        }
        let input = cx.new(|cx| TextInput::new("Comment on this line", cx));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |preview, _, event, window, cx| match event {
                    TextInputEvent::Confirmed => preview.send_line_comment(window, cx),
                    TextInputEvent::Cancelled => preview.close_line_comment(window, cx),
                    TextInputEvent::Changed => {}
                },
            );
        window.focus(&input.focus_handle(cx), cx);
        self.line_comment = Some(LineComment {
            line,
            excerpt,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn send_line_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(comment) = &self.line_comment else {
            return;
        };
        let message = comment.input.read(cx).text().trim();
        if message.is_empty() {
            return;
        }
        let path = self.path.strip_prefix(&self.root).unwrap_or(&self.path);
        let prompt = format!(
            "Review comment at {}:{}\nLine: {}\n\n{}",
            path.display(),
            comment.line + 1,
            comment.excerpt,
            message
        );
        cx.emit(FileComment(prompt));
        self.close_line_comment(window, cx);
    }

    fn close_line_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.line_comment = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn render_line_comment(
        &self,
        comment: &LineComment,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        div()
            .flex_none()
            .px(theme.spacing(crate::theme::DynamicSpacing::Base08))
            .py(theme.spacing(crate::theme::DynamicSpacing::Base08))
            .border_b_1()
            .border_color(theme.border_variant)
            .bg(theme.panel_background)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(crate::theme::DynamicSpacing::Base06))
                    .p(theme.spacing(crate::theme::DynamicSpacing::Base08))
                    .rounded(theme::sizes::RADIUS_LG)
                    .border_1()
                    .border_color(theme.border_variant)
                    .bg(theme.card_surface())
                    .child(
                        div()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(format!("Comment on line {}", comment.line + 1)),
                    )
                    .child(
                        crate::components::input_frame(
                            comment.input.focus_handle(cx).is_focused(window),
                            theme,
                        )
                        .child(comment.input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(theme.spacing(crate::theme::DynamicSpacing::Base06))
                            .child(
                                button("cancel-file-comment", None, "Cancel", theme).on_click(
                                    cx.listener(|preview, _, window, cx| {
                                        preview.close_line_comment(window, cx)
                                    }),
                                ),
                            )
                            .child(
                                button("send-file-comment", None, "Send to agent", theme).on_click(
                                    cx.listener(|preview, _, window, cx| {
                                        preview.send_line_comment(window, cx)
                                    }),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn render_line(&self, index: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Preview::Text(text) = &self.content else {
            return div().into_any_element();
        };
        let theme = cx.theme().clone();
        let wrapped = self.word_wrap();
        let source = text.lines[index].clone();
        let code = div()
            .flex_1()
            .min_w_0()
            .text_color(theme.text)
            .debug_selector(move || format!("file-preview-code-{index}"));
        let code = if wrapped {
            code.whitespace_normal().child(source)
        } else {
            let widest = self.widest_line.clone();
            code.flex()
                .overflow_hidden()
                .child(
                    div()
                        .flex_none()
                        .ml(-self.scroll_left)
                        .whitespace_nowrap()
                        .child(source),
                )
                .on_children_prepainted(move |children, _, _| {
                    if let Some(text) = children.first() {
                        widest.set(widest.get().max(text.size.width));
                    }
                })
        };
        div()
            .flex()
            .flex_none()
            .w_full()
            .items_start()
            .min_h(PREVIEW_LINE_HEIGHT)
            .gap(LINE_NUMBER_GAP)
            .font_family(theme::FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .line_height(PREVIEW_LINE_HEIGHT)
            .child(
                div()
                    .id(("file-review-line", index))
                    .flex_none()
                    .w(LINE_NUMBER_WIDTH)
                    .text_right()
                    .text_color(theme.text_placeholder)
                    .debug_selector(move || format!("file-preview-number-{index}"))
                    .child((index + 1).to_string())
                    .when(text.snapshot.is_some(), |number| {
                        number
                            .cursor_pointer()
                            .tooltip(tooltip("Comment on this line"))
                            .on_click(cx.listener(move |preview, _, window, cx| {
                                preview.begin_line_comment(index, window, cx);
                            }))
                    }),
            )
            .child(code)
            .when(!wrapped, |row| {
                row.on_scroll(cx.listener(Self::scroll_horizontally))
            })
            .into_any_element()
    }

    fn scroll_horizontally(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(PREVIEW_LINE_HEIGHT);
        let distance = if event.modifiers.shift && delta.x == Pixels::ZERO {
            delta.y
        } else if delta.x.abs() > delta.y.abs() {
            delta.x
        } else {
            return;
        };
        let available =
            (self.lines.viewport_bounds().size.width - LINE_NUMBER_WIDTH - LINE_NUMBER_GAP)
                .max(Pixels::ZERO);
        let limit = (self.widest_line.get() - available).max(Pixels::ZERO);
        let left = (self.scroll_left - distance).clamp(Pixels::ZERO, limit);
        if self.scroll_left != left {
            self.scroll_left = left;
            cx.notify();
        }
        cx.stop_propagation();
    }
}

pub(crate) fn attachment_preview_text(file: File, size: u64) -> std::io::Result<Option<String>> {
    if size > MAX_TEXT_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(MAX_TEXT_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(std::io::Error::other("The saved attachment has changed"));
    }
    Ok(if bytes.contains(&0) {
        None
    } else {
        String::from_utf8(bytes).ok()
    })
}

fn read_preview(root: &Path, path: &Path) -> Result<Preview> {
    let requested = path.to_owned();
    let workspace = root.to_owned();
    let root = fs::canonicalize(root).context("The workspace folder could not be accessed.")?;
    const READ_FAILURE: &str =
        "The file could not be accessed or read. It may be missing or inaccessible.";
    let path = fs::canonicalize(path).context(READ_FAILURE)?;
    ensure!(
        path.starts_with(root),
        "The path resolves to a location outside the workspace."
    );
    let metadata = fs::metadata(&path).context(READ_FAILURE)?;
    ensure!(
        metadata.is_file(),
        "The path is a directory or special file, not a regular file."
    );
    let file = File::open(&path).context(READ_FAILURE)?;
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    ) {
        return Ok(Preview::Image(path));
    }
    let mut text = Vec::new();
    ensure!(
        metadata.len() <= MAX_TEXT_BYTES,
        "This file is too large to preview"
    );
    file.take(MAX_TEXT_BYTES + 1)
        .read_to_end(&mut text)
        .context(READ_FAILURE)?;
    ensure!(
        text.len() as u64 <= MAX_TEXT_BYTES,
        "This file is too large to preview"
    );
    ensure!(
        !text.contains(&0),
        "The file is binary and cannot be displayed as text."
    );
    let text = std::str::from_utf8(&text).context("No text preview for this file encoding")?;
    Ok(Preview::Text(TextPreview {
        lines: text.lines().map(preview_line_text).collect(),
        snapshot: Some(source::Snapshot::from_read(
            workspace,
            requested,
            path,
            metadata,
            text.to_owned(),
        )),
    }))
}

fn preview_line_text(line: &str) -> SharedString {
    let Some((first, rest)) = line.split_once('\t') else {
        return line.to_owned().into();
    };
    let mut expanded = String::with_capacity(line.len());
    expanded.push_str(first);
    let mut column = first.width();
    for segment in rest.split('\t') {
        let spaces = 4 - column % 4;
        expanded.push_str(&"    "[..spaces]);
        expanded.push_str(segment);
        column += spaces + segment.width();
    }
    expanded.into()
}

impl EventEmitter<FileComment> for FilePreview {}

impl Focusable for FilePreview {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.as_ref().filter(|_| self.editing).map_or_else(
            || self.focus.clone(),
            |editor| editor.input.focus_handle(cx),
        )
    }
}

impl Render for FilePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let path = self.path.clone();
        let body = if let Some(editor) = self.editor.as_ref().filter(|_| self.editing) {
            editor.input.clone().into_any_element()
        } else if let Some(markdown) = self.markdown.as_ref().filter(|_| self.rendered) {
            div()
                .id("rendered-markdown")
                .debug_selector(|| "rendered-markdown".into())
                .size_full()
                .overflow_y_scroll()
                .p(theme.spacing(crate::theme::DynamicSpacing::Base12))
                .child(markdown.render_with_matches(
                    "file-markdown",
                    &theme,
                    &MarkdownStyle::default(),
                    &|_| TextMatches::default(),
                ))
                .into_any_element()
        } else {
            match &self.content {
                Preview::Text(text) if !text.lines.is_empty() => list(
                    self.lines.clone(),
                    cx.processor(|preview, index, _, cx| preview.render_line(index, cx)),
                )
                .size_full()
                .into_any_element(),
                Preview::Image(path) => {
                    let view = cx.entity().downgrade();
                    let theme = theme.clone();
                    img(path.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .with_fallback(move || {
                            let view = view.clone();
                            div()
                                .size_full()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(theme.spacing(crate::theme::DynamicSpacing::Base12))
                                .px(theme.spacing(crate::theme::DynamicSpacing::Base24))
                                .id("media-preview-error")
                                .role(gpui::Role::Alert)
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(
                                    div()
                                        .text_color(theme.status.error)
                                        .child("Unable to load file preview."),
                                )
                                .child(
                                    crate::components::button(
                                        "retry-image-preview",
                                        None,
                                        "Try again",
                                        &theme,
                                    )
                                    .debug_selector(|| "retry-image-preview".into())
                                    .on_click(
                                        move |_, _, cx| {
                                            let _ = view.update(cx, |preview, cx| {
                                                preview.refresh(true, cx)
                                            });
                                        },
                                    ),
                                )
                                .into_any_element()
                        })
                        .into_any_element()
                }
                Preview::Unavailable(message) => div()
                    .id("file-read-error")
                    .debug_selector(|| "file-read-error".into())
                    .role(gpui::Role::Alert)
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .px(theme.spacing(crate::theme::DynamicSpacing::Base24))
                    .child(
                        div()
                            .my_auto()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(theme.spacing(crate::theme::DynamicSpacing::Base12))
                            .py(theme.spacing(crate::theme::DynamicSpacing::Base24))
                            .text_center()
                            .text_size(LabelSize::Small.rems())
                            .line_height(crate::components::UI_LABEL_LINE_HEIGHT)
                            .text_color(theme.text_muted)
                            .child(div().text_color(theme.status.error).child(message.clone()))
                            .child(
                                div().child("Attempted path").child(
                                    div()
                                        .font_family(theme::FONT_FAMILY)
                                        .text_color(theme.text)
                                        .child(path.display().to_string()),
                                ),
                            )
                            .child(
                                div().child("Workspace folder").child(
                                    div()
                                        .font_family(theme::FONT_FAMILY)
                                        .child(self.root.display().to_string()),
                                ),
                            )
                            .child("Check the link’s path or locate the file in Files."),
                    )
                    .into_any_element(),
                content => div()
                    .p(theme.spacing(crate::theme::DynamicSpacing::Base12))
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(match content {
                        Preview::Loading => "Loading file…",
                        _ => "Empty file",
                    })
                    .into_any_element(),
            }
        };
        let draft = self.editor.as_ref().map(|editor| editor.draft.state());
        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme.editor_background)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .h(theme.panel_toolbar_height())
                    .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
                    .pr(theme.spacing(DynamicSpacing::Base06))
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .border_b_1()
                    .border_color(theme.border_variant)
                    .bg(theme.tab_active_background)
                    .child(
                        FadeText::new(self.name(), theme.tab_active_background)
                            .render()
                            .id("preview-path")
                            .flex_1()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .tooltip(tooltip(path.display().to_string())),
                    )
                    .when(self.markdown.is_some() && !self.editing, |header| {
                        header.child(button("preview-markdown-toggle", None, if self.rendered { "Source" } else { "Rendered" }, &theme)
                            .debug_selector(|| "preview-markdown-toggle".into())
                                .on_click(cx.listener(|preview, _, _, cx| {
                                preview.rendered = !preview.rendered;
                                preview.line_comment = None;
                                cx.notify();
                            })))
                    })
                    .when(matches!(&self.content, Preview::Text(text) if text.snapshot.as_ref().is_some_and(source::Snapshot::writable)), |header| {
                        header.child(button("edit-file-source", None, if self.editing { "Done" } else { "Edit" }, &theme)
                            .on_click(cx.listener(|preview, _, window, cx| {
                                if preview.editing {
                                    preview.editing = false;
                                    window.focus(&preview.focus, cx);
                                    cx.notify();
                                } else {
                                    preview.open_editor(Some(window), cx);
                                }
                            })))
                    })
                    .when(matches!(self.content, Preview::Text(_)) && !self.editing && !self.rendered, |header| {
                        let wrapped = self.word_wrap();
                        let label = if wrapped {
                            "Disable word wrap"
                        } else {
                            "Enable word wrap"
                        };
                        header.child(
                            IconButton::new("file-preview-word-wrap", "text-wrap")
                            .toggled(wrapped)
                            .render(&theme)
                            .debug_selector(|| "file-preview-word-wrap".into())
                            .aria_label(label)
                            .tooltip(tooltip(label))
                            .on_click(cx.listener(
                                move |preview, _, _, cx| {
                                    preview.wrap_override = Some(!wrapped);
                                    preview.reflow(cx);
                                },
                            )),
                        )
                    })
                    .child(
                        icon_button("refresh-file-preview", "rotate-ccw", &theme)
                            .aria_label("Refresh file preview")
                            .tooltip(tooltip("Refresh file preview"))
                            .on_click(cx.listener(|preview, _, _, cx| preview.refresh(false, cx))),
                    )
                    .child(
                        icon_button("open-preview-file", "file-output", &theme)
                            .tooltip(tooltip("Open in default application"))
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                    ),
            )
            .children(draft.as_ref().filter(|draft| draft.dirty()).map(|draft| {
                div().flex_none().px(theme.spacing(DynamicSpacing::Base06) * 2.).py(theme.spacing(crate::theme::DynamicSpacing::Base06)).text_size(LabelSize::Small.rems()).text_color(theme.text_muted)
                    .child(draft.error.clone().unwrap_or_else(|| "Saving…".into()))
                    .when(draft.error.is_some(), |status| {
                        status.child(div().flex().gap(theme.spacing(crate::theme::DynamicSpacing::Base04))
                            .child(button("retry-file-save", None, "Retry", &theme)
                                .on_click(cx.listener(|preview, _, _, cx| preview.retry_save(cx))))
                            .child(button("copy-file-draft", None, "Copy draft", &theme)
                                .on_click(cx.listener(|preview, _, _, cx| {
                                    if let Some(editor) = &preview.editor {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(editor.draft.state().text));
                                    }
                                }))))
                    })
            }))
            .children(self.line_comment.as_ref().map(|comment| self.render_line_comment(comment, window, &theme, cx)))
            .child(div().flex_1().min_h_0().min_w_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[cfg(feature = "dev-control")]
    use crate::{store::ThreadState, thread::Thread, thread_view::ThreadView};
    #[cfg(feature = "dev-control")]
    use gpui::{point, size, Entity, Modifiers, MouseButton, TestAppContext};

    #[cfg(feature = "dev-control")]
    struct TreeAndChat {
        files: Entity<FilesSurface>,
        view: Entity<ThreadView>,
        thread: Entity<Thread>,
    }

    #[cfg(feature = "dev-control")]
    impl Render for TreeAndChat {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .flex()
                .size_full()
                .child(div().w(px(180.)).flex_none().child(self.files.clone()))
                .child(div().flex_1().min_w_0().child(self.view.clone()))
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn project_tree_file_can_be_dragged_to_the_composer() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("example.rs"), "fn main() {}\n").unwrap();

        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(temp.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(temp.path()), cx);
        });
        let (both, cx) = app.add_window_view(|window, cx| {
            let files = cx.new(|cx| FilesSurface::new(root.clone(), cx));
            let thread = cx.new(|_| Thread::new(root.clone(), ThreadState::new("Drag", None)));
            let view = cx.new(|cx| ThreadView::new(thread.clone(), window, cx));
            TreeAndChat {
                files,
                view,
                thread,
            }
        });
        cx.simulate_resize(size(px(820.), px(600.)));
        both.update(cx, |both, cx| {
            both.view
                .update(cx, |view, cx| view.set_canvas_width(px(640.), false, cx));
        });
        cx.run_until_parked();

        let from = cx.debug_bounds("files-last-row").unwrap().center();
        let to = cx.debug_bounds("message-editor").unwrap().center();
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(
            from + point(px(8.), px(0.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();

        both.read_with(cx, |both, cx| {
            let files = &both.thread.read(cx).state.draft.files;
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "example.rs");
            assert_eq!(
                fs::read_to_string(&files[0].path).unwrap(),
                "fn main() {}\n"
            );
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn file_panel_reuses_pending_drafts_renders_markdown_and_sends_a_line_comment() {
        let project = tempfile::tempdir().unwrap();
        let path = project.path().join("README.md");
        fs::write(&path, "# Readme\r\n\r\nOriginal").unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::bind_keys(cx);
        });
        let (preview, cx) =
            app.add_window_view(|_, cx| FilePreview::new(project.path().into(), path.clone(), cx));
        cx.run_until_parked();
        let rendered_toggle = cx.debug_bounds("preview-markdown-toggle").unwrap().center();
        cx.simulate_click(rendered_toggle, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("rendered-markdown").is_some());
        let source_toggle = cx.debug_bounds("preview-markdown-toggle").unwrap().center();
        cx.simulate_click(source_toggle, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("rendered-markdown").is_none());
        let observed = Rc::new(std::cell::RefCell::new(Vec::new()));
        let _subscription = cx.update(|_, app| {
            let observed = observed.clone();
            app.subscribe(&preview, move |_, comment: &FileComment, _| {
                observed.borrow_mut().push(comment.0.clone())
            })
        });
        cx.update(|window, app| {
            preview.update(app, |view, cx| {
                assert!(view.markdown.is_some());
                view.begin_line_comment(2, window, cx);
                let input = view.line_comment.as_ref().unwrap().input.clone();
                input.update(cx, |input, cx| input.set_text("Update this paragraph", cx));
                view.send_line_comment(window, cx);
                view.open_editor(Some(window), cx);
                let editor = view.editor.as_ref().unwrap().input.clone();
                editor.update(cx, |editor, cx| editor.set_text("# Readme\n\nEdited", cx));
            })
        });
        cx.run_until_parked();
        assert_eq!(
            observed.borrow().as_slice(),
            ["Review comment at README.md:3\nLine: Original\n\nUpdate this paragraph"]
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "# Readme\r\n\r\nOriginal"
        );

        let (reopened, reopened_cx) =
            app.add_window_view(|_, cx| FilePreview::new(project.path().into(), path.clone(), cx));
        reopened_cx.run_until_parked();
        reopened.read_with(reopened_cx, |view, app| {
            assert_eq!(
                view.editor.as_ref().unwrap().input.read(app).text(),
                "# Readme\n\nEdited"
            );
        });
        app.executor().advance_clock(Duration::from_millis(450));
        app.run_until_parked();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Readme\r\n\r\nEdited");
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn file_wrap_reflows_visible_source_lines_and_overrides_only_one_preview() {
        let project = tempfile::tempdir().unwrap();
        let path = project.path().join("source.txt");
        let text = format!(
            "{}\n{}end\n\n{}",
            "identifier".repeat(15),
            " ".repeat(115),
            "tail\n".repeat(12_000)
        );
        fs::write(&path, text).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(project.path().join("settings.json"), cx);
            theme::init(cx);
        });
        let (preview, cx) =
            app.add_window_view(|_, cx| FilePreview::new(project.path().into(), path.clone(), cx));
        cx.simulate_resize(gpui::size(px(600.), px(570.)));
        cx.run_until_parked();
        let wide = cx.debug_bounds("file-preview-code-0").unwrap();
        cx.simulate_resize(gpui::size(px(240.), px(570.)));
        cx.run_until_parked();
        let code = cx.debug_bounds("file-preview-code-0").unwrap();
        let number = cx.debug_bounds("file-preview-number-0").unwrap();
        let spaces = cx.debug_bounds("file-preview-code-1").unwrap();
        assert!(code.size.height > wide.size.height && wide.size.height > PREVIEW_LINE_HEIGHT);
        assert!(spaces.size.height > PREVIEW_LINE_HEIGHT);
        assert_eq!(number.top(), code.top());
        assert_eq!(number.size.height, PREVIEW_LINE_HEIGHT);
        assert_eq!(code.bottom(), spaces.top());
        let blank = cx.debug_bounds("file-preview-number-2").unwrap();
        let next = cx.debug_bounds("file-preview-number-3").unwrap();
        assert_eq!(blank.top(), spaces.bottom());
        assert_eq!(next.top(), blank.bottom());
        assert!(cx.debug_bounds("file-preview-number-10000").is_none());

        cx.update(|_, cx| SettingsStore::update(cx, |settings| settings.diff_word_wrap = false));
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("file-preview-code-0").unwrap().size.height,
            PREVIEW_LINE_HEIGHT
        );
        let position = cx.debug_bounds("file-preview-code-0").unwrap().center();
        cx.simulate_event(ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(-160.), Pixels::ZERO)),
            modifiers: gpui::Modifiers::default(),
            touch_phase: gpui::TouchPhase::Moved,
            source: gpui::ScrollSource::Pointer,
        });
        cx.run_until_parked();
        assert_eq!(
            preview.read_with(cx, |preview, _| preview.scroll_left),
            px(160.)
        );
        assert_eq!(cx.debug_bounds("file-preview-number-0").unwrap(), number);
        let toggle = cx.debug_bounds("file-preview-word-wrap").unwrap();
        cx.simulate_click(toggle.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("file-preview-code-0").unwrap(), code);
        assert!(preview.read_with(cx, |preview, cx| preview.word_wrap()
            && !SettingsStore::get(cx).diff_word_wrap));
        preview.update(cx, |preview, cx| {
            preview.lines.scroll_to(gpui::ListOffset {
                item_ix: 10_000,
                offset_in_item: Pixels::ZERO,
            });
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("file-preview-number-10000").is_some());
        assert!(cx.debug_bounds("file-preview-number-0").is_none());
        let (second, other_cx) =
            app.add_window_view(|_, cx| FilePreview::new(project.path().into(), path.clone(), cx));
        other_cx.run_until_parked();
        assert!(!second.read_with(other_cx, |preview, _| preview.word_wrap()));
    }

    #[test]
    fn tabs_align_to_display_columns_and_spaces_are_preserved() {
        assert_eq!(
            preview_line_text(" 界\tA\t\tB  ").as_ref(),
            " 界 A       B  "
        );
        assert_eq!(preview_line_text("e\u{301}\tX").as_ref(), "e\u{301}   X");
    }

    #[test]
    fn search_reveals_nested_files_without_expanding_the_tree() {
        let index = FileIndex::from_files([
            "src/ui/view.rs".into(),
            "src/main.rs".into(),
            "README.md".into(),
        ]);
        let mut children = BTreeMap::<String, Vec<IndexEntry>>::new();
        for entry in index.entries() {
            children
                .entry(entry.dir().into())
                .or_default()
                .push(entry.clone());
        }
        let expanded = HashSet::new();
        let hidden = visible_entries(&children, &expanded, "");
        assert_eq!(hidden.len(), 2);
        let matches = visible_entries(&children, &expanded, "view.rs");
        assert_eq!(
            matches
                .iter()
                .map(|(entry, depth)| (entry.path.as_str(), *depth))
                .collect::<Vec<_>>(),
            [("src", 0), ("src/ui", 1), ("src/ui/view.rs", 2)]
        );
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn failed_directory_and_text_read_can_be_retried_in_the_same_panels() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("project");
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(temp.path().join("settings.json"), cx);
            crate::theme::init(cx);
        });
        let (tree, cx) = app.add_window_view(|_, cx| FilesSurface::new(root.clone(), cx));
        cx.run_until_parked();
        assert!(tree.read_with(cx, |tree, _| tree.error.is_some()));
        let action = cx.debug_bounds("files-load-error").unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("readme"), "visible").unwrap();
        cx.simulate_click(action.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        tree.read_with(cx, |tree, _| {
            assert!(tree.error.is_none());
            assert_eq!(tree.visible[0].0.path, "readme");
        });

        let path = root.join("missing");
        let (view, cx) =
            app.add_window_view(|_, cx| FilePreview::new(root.clone(), path.clone(), cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("file-read-error").is_some());
        fs::write(&path, "recovered").unwrap();
        view.update(cx, |preview, cx| preview.refresh(false, cx));
        cx.run_until_parked();
        view.read_with(cx, |preview, _| {
            assert!(
                matches!(&preview.content, Preview::Text(text) if text.lines[0].as_ref() == "recovered")
            )
        });
        assert!(cx.debug_bounds("file-read-error").is_none());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn a_failed_media_retry_reports_the_read_failure_without_closing_the_preview() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("broken.png");
        fs::write(&path, "invalid image content").unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(temp.path().join("settings.json"), cx);
            crate::theme::init(cx);
        });
        let (view, cx) =
            app.add_window_view(|_, cx| FilePreview::new(temp.path().into(), path.clone(), cx));
        cx.run_until_parked();
        let retry = cx
            .debug_bounds("retry-image-preview")
            .expect("image failure has a retry action");
        fs::remove_file(&path).unwrap();
        cx.simulate_click(retry.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(view.read_with(cx, |preview, cx| matches!(
            preview.content,
            Preview::Unavailable(_)
        ) && cx
            .has_global::<crate::toast::Toasts>()));
        assert!(cx.debug_bounds("file-read-error").is_some());
    }

    #[test]
    fn previews_read_real_text_and_handle_binary_large_and_external_files() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let text = root.join("source.rs");
        fs::write(&text, "one\n\ttwo\n").unwrap();
        let Preview::Text(preview) = read_preview(root, &text).unwrap() else {
            panic!("expected text");
        };
        assert_eq!(
            preview
                .lines
                .iter()
                .map(|line| line.as_ref())
                .collect::<Vec<_>>(),
            ["one", "    two"]
        );
        let binary = root.join("data");
        fs::write(&binary, b"\0binary").unwrap();
        assert!(read_preview(root, &binary).is_err());
        File::create(root.join("large"))
            .unwrap()
            .set_len(MAX_TEXT_BYTES + 1)
            .unwrap();
        assert!(read_preview(root, &root.join("large")).is_err());
        let elsewhere = tempfile::NamedTempFile::new().unwrap();
        symlink(elsewhere.path(), root.join("outside")).unwrap();
        assert!(read_preview(root, &root.join("outside")).is_err());
    }
}
