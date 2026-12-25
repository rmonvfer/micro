//! A thread on screen: its transcript, the questions it asks, and the
//! composer for the next prompt.
//!
//! The transcript keeps out of the way of what the agent says: assistant
//! text is plain markdown, the user's prompts sit in quiet bubbles, and tool
//! calls read as a short chain of one-line steps that fold into a summary
//! once the work is done.

use micro_runtime::attachments::{self, Attachment};
mod approval;
mod child_composer;
mod composer_controls;
mod context_indicator;
mod draft;
mod effort;
mod file_attachments;
pub(super) use file_attachments::remove_draft_file;
mod follow_ups;
mod image_gallery;
mod proposed_plan;
mod questionnaire;
mod subagent_link;
mod task_update;
mod thread_error_banner;
mod thread_find;
mod tool_details;
mod topbar_scroll_fade;
mod work_log;
pub(super) use thread_find::{OpenThreadFind, PreviousThreadMatch};
use work_log::TurnFold;
mod palettes;
mod render;
mod rows;
use palettes::*;
pub(crate) use palettes::{format_duration, short_model_name, work_duration};
use rows::*;

gpui::actions!(chat, [ToggleModelPicker, ChooseEffort, ChoosePermissions]);

use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    deferred, div, img, list, point, prelude::*, pulsating_between, px, relative, Anchor,
    Animation, AnimationExt, AnyElement, App, ClickEvent, ClipboardItem, Context, Entity,
    EventEmitter, ExternalPaths, FocusHandle, Focusable, FollowMode, FontWeight, Hsla, Image,
    ImageFormat, ListAlignment, ListState, MouseButton, MouseDownEvent, ObjectFit,
    PathPromptOptions, Pixels, Point, ScrollHandle, SharedString, StyledImage, Subscription,
    Window,
};
use micro_types::{clamp_thinking_level, ThinkingLevel};

use crate::{
    compare_view::{attempt_letter, MAX_ATTEMPTS},
    components::{icon, icon_button, spinner, tooltip, ChatLane, RowIcon},
    composer::{Composer, ComposerEvent, PromptHistory},
    composer_menus::{
        self, command_icon, effort_label, match_names, mention, row_count, slash_accept,
        slash_completion, slash_detail, slash_query, with_mentions, MenuList, MenuRow, MenuSection,
        RowHandler, SlashAccept, ROW_HEIGHT, ROW_TEXT,
    },
    engine::{CommandSource, Prompt, SlashCommand},
    git,
    markdown::{Markdown, MarkdownStyle},
    mentions::{self, FileIndex, FileIndexes, FileMatch},
    model_picker::{ModelPickerEvent, ProviderModelPicker as ModelPicker},
    settings::{Density, SettingsStore, ToolCallVisibility},
    store::Access,
    text_input::{TextInput, TextInputEvent},
    theme::{self, ActiveThemeExt, Theme},
    thread::{Thread, ThreadEvent, ThreadStatus},
    tool_label,
    transcript::{Block, Entry, NoticeKind, ToolCall, ToolStatus},
};

/// Finished runs of at least this many tool calls fold into one summary.
const FOLD_AT: usize = 3;
/// Steps of a running group shown before "N earlier steps".
const RUNNING_STEPS_SHOWN: usize = 5;
const PROMPT_PLACEHOLDER: &str = "Ask anything. @ files, / commands";
const STEER_PLACEHOLDER: &str = "Steer the agent while it works…";
const QUEUE_PLACEHOLDER: &str = "Queue a follow-up…";
/// Height of one step in the chain of tool calls.
const STEP_HEIGHT: f32 = 24.;
/// Rows of text the composer's card keeps room for when empty.
const COMPOSER_MIN_TEXT_HEIGHT: f32 = 46.;
const COMPOSER_RADIUS: f32 = 10.;
const TOOLBAR_PADDING: f32 = 8.;
const SEND_SIZE: f32 = 30.;
/// How far popovers sit in from the card's sides, to line up with the
/// chips that open them.
const POPOVER_INSET: f32 = TOOLBAR_PADDING + 1. + SEND_SIZE + 4.;
const EFFORT_WIDTH: f32 = 192.;
const ACCESS_WIDTH: f32 = 288.;
const ATTEMPTS_WIDTH: f32 = 264.;
/// Side of an image attached in the composer.
const ATTACHMENT_SIZE: f32 = 48.;

pub enum ThreadViewEvent {
    OpenTurnDiff(crate::engine::TurnCheckpoint),
    OpenAttachment {
        attachment: micro_types::FileAttachment,
        text: String,
    },
    OpenChildSession {
        session_id: String,
        alternate: bool,
    },
    ChildSessionMenu {
        session_id: String,
        position: Point<Pixels>,
    },
    OpenParentSession(String),
    ChooseProject(Point<Pixels>),
    StartChat,
    SideQuestion {
        text: String,
        images: Vec<usize>,
        files: Vec<PathBuf>,
    },
    /// Run a prompt as parallel attempts, each in a worktree of its own,
    /// one per model; `None` is micro's default model.
    RunAttempts {
        prompt: Prompt,
        models: Vec<Option<(String, String)>>,
    },
}

#[derive(Default)]
struct RenderCaches {
    plugin_tool_views: HashMap<String, Entity<crate::plugin::PluginView>>,
    plugin_tool_props: HashMap<String, serde_json::Value>,
    plugin_tool_pending: HashSet<String>,
    proposed_plan: HashMap<String, (String, Markdown)>,
    follow_up_images: std::cell::RefCell<HashMap<(u64, usize, usize), Arc<Image>>>,
    slash_palette: std::cell::RefCell<Option<palettes::CachedSlashPalette>>,
}

pub struct ThreadView {
    thread: Entity<Thread>,
    list: ListState,
    lane: ChatLane,
    rows: Vec<Row>,
    thread_find: thread_find::ThreadFind,
    composer: Entity<Composer>,
    follow_up_edit: Option<follow_ups::FollowUpEdit>,
    follow_ups_expanded: bool,
    answer: Entity<TextInput>,
    menu: Option<Menu>,
    readonly_focus: FocusHandle,
    access_focus: FocusHandle,
    picker_permissions_trigger: FocusHandle,
    picker_permissions_open: bool,
    access_preview: Option<Access>,
    /// The anchor whose menu a click outside just closed, so that the same
    /// click on the anchor does not open it again.
    menu_dismissed: Option<MenuAnchor>,
    palette_kind: Option<PaletteKind>,
    palette_selected: usize,
    /// Composer text for which escape closed the slash palette.
    palette_dismissed: Option<String>,
    /// Scroll the palette to its selection on the next frame.
    reveal_selection: bool,
    palette_scroll: ScrollHandle,
    effort_focus: FocusHandle,
    effort_highlight: Option<ThinkingLevel>,
    model_picker_subscription: Option<Subscription>,
    /// Parsed markdown per (entry, block), reparsed when its text changes.
    markdown: HashMap<(usize, usize), Rc<Markdown>>,
    /// Tool calls whose details are open, by call id.
    open_steps: HashSet<String>,
    open_compactions: HashSet<String>,
    open_retries: HashSet<String>,
    detail_scrolls: HashMap<String, ScrollHandle>,
    caches: RenderCaches,
    /// Folded runs of tool calls the user opened, by first entry index.
    open_groups: HashSet<usize>,
    toggled_work: HashSet<usize>,
    /// Running groups showing every step, by first entry index.
    unclipped_groups: HashSet<usize>,
    open_thinking: HashSet<(usize, usize)>,
    working_clock: Option<gpui::Task<()>>,
    copied: Option<(usize, Instant)>,
    expanded_error: Option<u64>,
    image_gallery: Option<image_gallery::ImageGallery>,
    image_gallery_focus: FocusHandle,
    /// Images attached to the next prompt.
    images: Vec<PendingImage>,
    next_image_id: usize,
    /// Why the last image could not be attached.
    image_note: Option<SharedString>,
    file_note: Option<SharedString>,
    attachment_intake: VecDeque<file_attachments::AttachmentInput>,
    loading_attachment_paths: bool,
    mention: Option<MentionMatches>,
    history: PromptHistory,
    /// The thread works in a git repository, so prompts can run as
    /// parallel attempts in worktrees.
    in_repository: bool,
    embedded: bool,
    local_branch: Option<String>,
    /// The model of each attempt the next prompt runs as; `None` keeps
    /// the thread's model. One entry sends the prompt here as usual.
    attempt_models: Vec<Option<(String, String)>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ThreadViewEvent> for ThreadView {}

impl ThreadView {
    pub fn new(thread: Entity<Thread>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        thread.update(cx, |thread, cx| thread.refresh_model_metadata(cx));
        let composer = cx.new(|cx| Composer::for_chat(PROMPT_PLACEHOLDER, cx));
        let custom_answer = thread
            .read(cx)
            .questions
            .front()
            .and_then(|question| question.questionnaire.as_ref())
            .map(|batch| batch.custom().to_owned());
        let answer = cx.new(|cx| {
            let mut input = TextInput::new("Type an answer", cx);
            if let Some(custom) = custom_answer {
                input.set_text(custom, cx);
            }
            input
        });
        let toggled_work = HashSet::new();
        let rows = thread_rows(
            thread.read(cx),
            &toggled_work,
            SettingsStore::get(cx).expand_tools,
            SettingsStore::get(cx).tool_call_visibility,
        );
        let list = ListState::new(rows.len(), ListAlignment::Top, px(1600.));
        list.set_follow_mode(FollowMode::Tail);
        let view = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            let _ = view.update(cx, |_, cx| cx.notify());
        });
        let thread_find = thread_find::ThreadFind::new(cx);
        let subscriptions = vec![
            thread_find.bind(window, cx),
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active()
                    && this.composer.focus_handle(cx).contains_focused(window, cx)
                {
                    this.refresh_local_branch(cx);
                }
            }),
            cx.observe_global::<SettingsStore>(|this, cx| {
                this.update_composer_placeholder(cx);
                this.sync_list(cx);
                this.relayout(cx);
            }),
            cx.observe_global::<crate::theme::ActiveTheme>(|this, cx| this.relayout(cx)),
            cx.subscribe_in(&thread, window, |this, _, event, window, cx| match event {
                ThreadEvent::Updated | ThreadEvent::Finished | ThreadEvent::NeedsAnswer => {
                    if matches!(event, ThreadEvent::Finished) {
                        this.refresh_local_branch(cx);
                    }
                    if matches!(event, ThreadEvent::NeedsAnswer | ThreadEvent::Finished)
                        && this
                            .thread
                            .read(cx)
                            .questions
                            .front()
                            .is_none_or(|question| question.questionnaire.is_some())
                    {
                        this.sync_questionnaire_answer(cx);
                    }
                    this.refresh_thread_find(false, cx);
                    this.sync_list(cx);
                    this.update_composer_placeholder(cx);
                    this.refresh_palette(false, cx);
                }
                ThreadEvent::BrowserRequest(_) => {}
                ThreadEvent::SendFailed => this.handle_unsent(cx),
                ThreadEvent::EditDraft(prompt) => {
                    this.load_edit_draft(prompt.clone(), cx);
                    window.focus(&this.composer.read(cx).focus_handle(cx), cx);
                }
                ThreadEvent::StateChanged => cx.notify(),
                ThreadEvent::Draft(draft) => this
                    .composer
                    .update(cx, |composer, cx| composer.set_text(draft.clone(), cx)),
            }),
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &ComposerEvent, window, cx| match event {
                    ComposerEvent::Submit | ComposerEvent::AlternateSubmit => match this
                        .palette_kind
                    {
                        Some(_) => this.accept_palette(false, window, cx),
                        None => this.submit(matches!(event, ComposerEvent::AlternateSubmit), cx),
                    },
                    ComposerEvent::Cancel => this.cancel(window, cx),
                    ComposerEvent::Changed => {
                        if matches!(this.menu, Some(Menu::Add)) {
                            this.menu = None;
                        }
                        let text = this.composer.read(cx).text().to_string();
                        this.save_draft_text(&text, cx);
                        this.history.changed(&text);
                        if slash_query(&text).is_some()
                            && this.palette_dismissed.as_deref() != Some(&text)
                        {
                            this.thread
                                .update(cx, |thread, cx| thread.refresh_draft_commands(cx));
                        }
                        this.refresh_palette(true, cx);
                    }
                    ComposerEvent::MoveUp => this.move_selection(-1, cx),
                    ComposerEvent::MoveDown => this.move_selection(1, cx),
                    ComposerEvent::Tab => this.accept_palette(true, window, cx),
                    ComposerEvent::RecallPrevious => this.recall(true, cx),
                    ComposerEvent::RecallNext => this.recall(false, cx),
                    ComposerEvent::PastedImages(images) => {
                        for image in images {
                            this.add_image(image.bytes.clone(), image.format.mime_type(), cx);
                        }
                    }
                    ComposerEvent::PastedPaths(paths) => {
                        this.attach_paths(paths.clone(), window, cx)
                    }
                    ComposerEvent::PastedText(text) => {
                        this.enqueue_pasted_text(text.clone(), cx);
                    }
                },
            ),
            cx.subscribe_in(
                &answer,
                window,
                |this, input, event: &TextInputEvent, window, cx| {
                    let questionnaire = this
                        .thread
                        .read(cx)
                        .questions
                        .front()
                        .is_some_and(|question| question.questionnaire.is_some());
                    if questionnaire {
                        match event {
                            TextInputEvent::Confirmed => this.confirm_questionnaire(window, cx),
                            TextInputEvent::Changed => {
                                this.set_questionnaire_text(input.read(cx).text().to_owned(), cx)
                            }
                            TextInputEvent::Cancelled => this.cancel_questionnaire(window, cx),
                        }
                        return;
                    }
                    match event {
                        TextInputEvent::Confirmed => {
                            let text = input.read(cx).text().to_string();
                            input.update(cx, |input, cx| input.set_text("", cx));
                            this.thread.update(cx, |thread, cx| thread.reply(text, cx));
                            window.focus(&this.composer.focus_handle(cx), cx);
                        }
                        TextInputEvent::Cancelled => {
                            this.thread
                                .update(cx, |thread, cx| thread.dismiss_question(cx));
                            this.sync_questionnaire_answer(cx);
                        }
                        TextInputEvent::Changed => {}
                    }
                },
            ),
        ];
        if thread.read(cx).state.session_id.is_some() {
            thread.update(cx, |thread, cx| thread.restore_existing_session(cx));
        }
        let in_repository = {
            let thread = thread.read(cx);
            !thread.state.chat && git::is_repository(&thread.project)
        };
        let local_branch = in_repository
            .then(|| git::current_branch(&thread.read(cx).project))
            .flatten();
        let mut view = Self {
            thread,
            list,
            lane: ChatLane::for_width(window.viewport_size().width),
            rows,
            thread_find,
            composer,
            follow_up_edit: None,
            follow_ups_expanded: false,
            answer,
            menu: None,
            readonly_focus: cx.focus_handle(),
            access_focus: cx.focus_handle(),
            picker_permissions_trigger: cx.focus_handle(),
            picker_permissions_open: false,
            access_preview: None,
            menu_dismissed: None,
            palette_kind: None,
            palette_selected: 0,
            palette_dismissed: None,
            reveal_selection: false,
            palette_scroll: ScrollHandle::new(),
            effort_focus: cx.focus_handle(),
            effort_highlight: None,
            model_picker_subscription: None,
            markdown: HashMap::new(),
            open_steps: HashSet::new(),
            open_compactions: HashSet::new(),
            open_retries: HashSet::new(),
            detail_scrolls: HashMap::new(),
            caches: RenderCaches::default(),
            open_groups: HashSet::new(),
            toggled_work,
            unclipped_groups: HashSet::new(),
            open_thinking: HashSet::new(),
            working_clock: None,
            copied: None,
            expanded_error: None,
            image_gallery: None,
            image_gallery_focus: cx.focus_handle(),
            images: Vec::new(),
            next_image_id: 0,
            image_note: None,
            file_note: None,
            attachment_intake: VecDeque::new(),
            loading_attachment_paths: false,
            mention: None,
            history: PromptHistory::default(),
            in_repository,
            embedded: false,
            local_branch,
            attempt_models: vec![None],
            _subscriptions: subscriptions,
        };
        view.restore_draft(cx);
        view.restore_unsent(cx);
        view
    }

    fn refresh_local_branch(&mut self, cx: &mut Context<Self>) {
        if self.in_repository && self.thread.read(cx).state.worktree.is_none() {
            let branch = git::current_branch(&self.thread.read(cx).project);
            if branch != self.local_branch {
                self.local_branch = branch;
                cx.notify();
            }
        }
    }

    /// Bring the list in line with the transcript. Rows before the first
    /// difference keep their measurements; the last row, which may be
    /// streaming, is always measured again.
    fn sync_list(&mut self, cx: &mut Context<Self>) {
        let settings = SettingsStore::get(cx);
        let expanded = settings.expand_tools;
        let visibility = settings.tool_call_visibility;
        let mut rows = thread_rows(
            self.thread.read(cx),
            &self.toggled_work,
            expanded,
            visibility,
        );
        let find_visibility = self.find_visibility(&rows, visibility);
        if visibility != find_visibility {
            rows = thread_rows(
                self.thread.read(cx),
                &self.toggled_work,
                expanded,
                find_visibility,
            );
        }
        self.update_thread_find_work(&rows, find_visibility, cx);
        if let Some(index) = self.thread_find.revealed_work() {
            let mut toggled = self.toggled_work.clone();
            if expanded {
                toggled.remove(&index);
            } else {
                toggled.insert(index);
            }
            rows = thread_rows(self.thread.read(cx), &toggled, expanded, find_visibility);
        }
        let unchanged = self
            .rows
            .iter()
            .zip(&rows)
            .take_while(|(old, new)| old == new)
            .count();
        if rows.len() < self.rows.len() && unchanged < rows.len() {
            self.markdown.clear();
        }
        // The last transcript row may stream while the queue sits below it.
        let tail = if self.rows.last() == Some(&Row::FollowUps) {
            2
        } else {
            1
        };
        let start = unchanged.min(self.rows.len().saturating_sub(tail));
        let edit_focus = self.follow_up_editor_focus(cx);
        self.list.splice_focusable(
            start..self.rows.len(),
            rows[start..].iter().map(|row| match row {
                Row::FollowUps => edit_focus.clone(),
                _ => None,
            }),
        );
        self.rows = rows;
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn draft_text<'a>(&self, cx: &'a gpui::App) -> &'a str {
        self.composer.read(cx).text()
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn side_question_test_draft(
        &mut self,
        text: &str,
        image: Option<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        self.composer
            .update(cx, |composer, cx| composer.set_text(text, cx));
        if let Some(image) = image {
            self.add_image(image, "image/png", cx);
        }
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn side_question_test_ready(&self) -> bool {
        self.images_ready()
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn side_question_test_images(&self) -> usize {
        self.images.len()
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn side_question_test_submit(&mut self, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |_, cx| cx.emit(ComposerEvent::Submit));
    }

    pub(super) fn set_canvas_width(
        &mut self,
        width: Pixels,
        embedded: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_chat_lane(ChatLane::for_width(width), embedded, cx);
    }

    pub(super) fn set_chat_lane(&mut self, lane: ChatLane, embedded: bool, cx: &mut Context<Self>) {
        if self.lane != lane || self.embedded != embedded {
            self.embedded = embedded;
            self.lane = lane;
            self.relayout(cx);
        }
    }

    /// Measure every row again, after something changed height in place.
    fn relayout(&mut self, cx: &mut Context<Self>) {
        self.list.remeasure();
        cx.notify();
    }

    pub(crate) fn add_terminal_selection(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = terminal_selection_draft(self.composer.read(cx).text(), text);
        self.composer
            .update(cx, |composer, cx| composer.set_text(draft, cx));
        window.focus(&self.composer.focus_handle(cx), cx);
    }

    fn update_composer_placeholder(&self, cx: &mut Context<Self>) {
        let thread = self.thread.read(cx);
        let placeholder = if !thread.is_running() {
            PROMPT_PLACEHOLDER
        } else if thread.can_steer()
            && (thread.state.delegated_by.is_some() || !SettingsStore::get(cx).queue_followups)
        {
            STEER_PLACEHOLDER
        } else {
            QUEUE_PLACEHOLDER
        };
        self.composer
            .update(cx, |composer, cx| composer.set_placeholder(placeholder, cx));
    }

    /// Send what the composer holds. A line starting with `/` goes to micro
    /// as a command; otherwise the text starts a turn, or steers the running
    /// one.
    /// Attachments stay for the next prompt when a command runs.
    fn submit(&mut self, alternate: bool, cx: &mut Context<Self>) {
        if self.thread.read(cx).editing_history {
            return;
        }
        let text = self.composer.read(cx).text().to_string();
        let has_files = !self.thread.read(cx).state.draft.files.is_empty();
        if self.file_batch_pending()
            || !self.images_ready()
            || (text.trim().is_empty() && self.images.is_empty() && !has_files)
        {
            return;
        }
        if side_question_text(&text).is_some() {
            cx.emit(ThreadViewEvent::SideQuestion {
                text,
                images: self.images.iter().map(|image| image.id).collect(),
                files: self
                    .thread
                    .read(cx)
                    .state
                    .draft
                    .files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect(),
            });
            return;
        }
        let command = text.trim_start().starts_with('/');
        if !command && !self.prepare_files_for_send(cx) {
            return;
        }
        let running_child = self
            .thread
            .read(cx)
            .child_activity
            .as_ref()
            .filter(|activity| activity.status == micro_types::ChildAgentStatus::Running)
            .map(|activity| activity.session_id.clone());
        if let Some(id) = running_child {
            if command {
                self.thread.update(cx, |thread, cx| {
                    thread.show_error(
                        "Commands are unavailable while the child is running.".into(),
                        cx,
                    )
                });
                return;
            }
            let mut files = self.thread.read(cx).state.draft.files.clone();
            for file in &mut files {
                file.published = true;
            }
            let prompt = Prompt {
                text: text.clone(),
                images: self
                    .images
                    .iter()
                    .filter_map(|image| image.attachment.clone())
                    .collect(),
                files,
            };
            if !self
                .thread
                .update(cx, |thread, cx| thread.send_child_steer(&id, prompt, cx))
            {
                self.thread.update(cx, |thread, cx| thread.show_error("The child finished before accepting the message. Your draft is still available.".into(), cx));
                return;
            }
            self.history.reset();
            self.composer
                .update(cx, |composer, cx| composer.set_text("", cx));
            for image in std::mem::take(&mut self.images) {
                if let Some(stored) = image.stored {
                    self.discard_draft_image(&stored, cx);
                }
            }
            self.image_note = None;
            self.take_files(cx);
            self.list.set_follow_mode(FollowMode::Tail);
            return;
        }
        self.history.reset();
        self.composer
            .update(cx, |composer, cx| composer.set_text("", cx));
        if command {
            self.thread.update(cx, |thread, cx| {
                thread.run_command(text.trim().to_owned(), cx)
            });
        } else {
            let images = std::mem::take(&mut self.images)
                .into_iter()
                .filter_map(|image| {
                    if let Some(stored) = image.stored {
                        self.discard_draft_image(&stored, cx);
                    }
                    image.attachment
                })
                .collect();
            self.image_note = None;
            let files = self.take_files(cx);
            let prompt = Prompt {
                text,
                images,
                files,
            };
            if self.in_repository && !self.embedded && self.attempt_models.len() > 1 {
                let current = self.thread.read(cx).state.model.clone();
                let models = std::mem::replace(&mut self.attempt_models, vec![None])
                    .into_iter()
                    .map(|model| model.or_else(|| current.clone()))
                    .collect();
                cx.emit(ThreadViewEvent::RunAttempts { prompt, models });
                cx.notify();
                return;
            }
            let queue_by_default = SettingsStore::get(cx).queue_followups;
            self.thread.update(cx, |thread, cx| {
                thread.submit_composer_prompt(prompt, queue_by_default, alternate, cx)
            });
        }
        self.list.set_follow_mode(FollowMode::Tail);
    }

    pub(super) fn take_side_question(
        &mut self,
        text: &str,
        images: &[usize],
        files: &[PathBuf],
        cx: &mut Context<Self>,
    ) -> Option<Option<Prompt>> {
        if self.composer.read(cx).text() != text
            || !self.images_ready()
            || self.file_batch_pending()
            || self
                .images
                .iter()
                .map(|image| image.id)
                .ne(images.iter().copied())
            || self
                .thread
                .read(cx)
                .state
                .draft
                .files
                .iter()
                .map(|file| &file.path)
                .ne(files.iter())
        {
            return None;
        }
        let prompt_text = side_question_text(text)?.to_owned();
        let empty = prompt_text.trim().is_empty() && images.is_empty() && files.is_empty();
        if !self.prepare_files_for_send(cx) {
            return None;
        }
        self.history.reset();
        self.composer
            .update(cx, |composer, cx| composer.set_text("", cx));
        let images = std::mem::take(&mut self.images)
            .into_iter()
            .filter_map(|image| {
                if let Some(stored) = image.stored {
                    self.discard_draft_image(&stored, cx);
                }
                image.attachment
            })
            .collect();
        self.image_note = None;
        cx.notify();
        let files = self.take_files(cx);
        Some((!empty).then_some(Prompt {
            text: prompt_text,
            images,
            files,
        }))
    }

    /// Whether every attached image is encoded and ready to send.
    fn images_ready(&self) -> bool {
        self.images.iter().all(|image| image.attachment.is_some())
    }

    /// Attach an image, encoding it in the background. One that cannot be
    /// sent leaves a note in the composer instead.
    pub(super) fn add_image(
        &mut self,
        bytes: Vec<u8>,
        mime_type: &'static str,
        cx: &mut Context<Self>,
    ) {
        let format = ImageFormat::from_mime_type(mime_type);
        let checked = attachments::check(mime_type, bytes.len());
        let (Some(format), Ok(())) = (format, checked.clone()) else {
            let note = match checked {
                Err(rejected) => rejected.message(),
                Ok(()) => attachments::Rejected::UnsupportedType.message(),
            };
            self.image_note = Some(note.into());
            cx.notify();
            return;
        };
        self.image_note = None;
        let stored = self.save_draft_image(&bytes, mime_type, cx);
        self.prepare_image(bytes, format, stored, cx);
    }

    fn prepare_image(
        &mut self,
        bytes: Vec<u8>,
        format: ImageFormat,
        stored: Option<crate::draft::DraftImage>,
        cx: &mut Context<Self>,
    ) {
        let mime_type = format.mime_type();
        let id = self.next_image_id;
        self.next_image_id += 1;
        self.images.push(PendingImage {
            id,
            preview: Arc::new(Image::from_bytes(format, bytes.clone())),
            stored,
            attachment: None,
        });
        cx.spawn(async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move { attachments::prepare(&bytes, mime_type) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match prepared {
                    Ok(attachment) => {
                        if let Some(image) = this.images.iter_mut().find(|image| image.id == id) {
                            image.attachment = Some(attachment);
                        }
                    }
                    Err(rejected) => {
                        if !this.images.iter().any(|image| image.id == id) {
                            return;
                        }
                        this.remove_image(id, cx);
                        this.image_note = Some(rejected.message().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_image(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(index) = self.images.iter().position(|image| image.id == id)
            && let Some(stored) = self.images.remove(index).stored
        {
            self.discard_draft_image(&stored, cx);
        }
        self.image_note = None;
        cx.notify();
    }

    /// Attach picked, dropped, or pasted paths and keep directories as mentions.
    fn attach_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.enqueue_attachment_paths(paths, cx);
        window.focus(&self.composer.focus_handle(cx), cx);
    }

    /// Step through the thread's earlier prompts.
    fn recall(&mut self, back: bool, cx: &mut Context<Self>) {
        let entries = self.prompt_history(cx);
        let current = self.composer.read(cx).text().to_string();
        let recalled = match back {
            true => self.history.previous(&entries, &current),
            false => self.history.next(&entries),
        };
        if let Some(text) = recalled {
            self.composer
                .update(cx, |composer, cx| composer.set_text(text, cx));
        }
    }

    /// The thread's prompts, newest first, without repeats in a row.
    fn prompt_history(&self, cx: &App) -> Vec<String> {
        let mut prompts: Vec<String> = Vec::new();
        for entry in self.thread.read(cx).transcript.entries.iter().rev() {
            if let Entry::User { text, .. } = entry
                && !text.trim().is_empty()
                && prompts.last() != Some(text)
            {
                prompts.push(text.clone());
            }
        }
        prompts
    }

    /// Find the files matching the `@` mention at the cursor, building the
    /// working directory's index when it is missing or stale.
    fn update_mention(&mut self, cx: &mut Context<Self>) {
        let token = {
            let composer = self.composer.read(cx);
            mentions::mention_at(composer.text(), composer.cursor())
        };
        let Some(token) = token else {
            self.mention = None;
            return;
        };
        let cwd = self.thread.read(cx).cwd();
        self.ensure_file_index(&cwd, cx);
        let Some(index) = cx.default_global::<FileIndexes>().get(&cwd) else {
            self.mention = None;
            return;
        };
        let unchanged = self.mention.as_ref().is_some_and(|mention| {
            mention.query == token.query && Arc::ptr_eq(&mention.index, &index)
        });
        if !unchanged {
            let matches = index.search(&token.query, mentions::MAX_RESULTS);
            self.mention = Some(MentionMatches {
                query: token.query,
                index,
                matches,
            });
        }
    }

    fn ensure_file_index(&mut self, cwd: &Path, cx: &mut Context<Self>) {
        if !cx.default_global::<FileIndexes>().begin_build(cwd) {
            return;
        }
        let cwd = cwd.to_path_buf();
        cx.spawn(async move |this, cx| {
            let root = cwd.clone();
            let index = cx
                .background_executor()
                .spawn(async move { FileIndex::build(&root) })
                .await;
            cx.update(|cx| cx.default_global::<FileIndexes>().finish_build(cwd, index));
            let _ = this.update(cx, |this, cx| this.refresh_palette(false, cx));
        })
        .detach();
    }

    /// The mention at the cursor, completed with `mention`.
    fn complete_mention(&mut self, mention: &str, cx: &mut Context<Self>) {
        self.composer.update(cx, |composer, cx| {
            let text = composer.text().to_string();
            let Some(token) = mentions::mention_at(&text, composer.cursor()) else {
                return;
            };
            let (range, inserted) = mentions::completion(&text, &token, mention);
            composer.replace_range(range, &inserted, cx);
        });
    }

    /// Escape closes what is open over the composer, innermost first, and
    /// otherwise stops the agent.
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_permissions_open {
            self.close_access(window, cx);
            return;
        }
        if self.menu.is_some() {
            self.close_menu(window, cx);
            return;
        }
        match self.palette_kind {
            Some(PaletteKind::Choice(_)) => {
                self.thread
                    .update(cx, |thread, cx| thread.dismiss_choice(cx));
            }
            Some(PaletteKind::Slash | PaletteKind::Mention) => {
                self.palette_dismissed = Some(self.composer.read(cx).text().to_string());
                self.refresh_palette(false, cx);
            }
            Some(PaletteKind::Add) | None => {
                if self.thread.read(cx).is_running() {
                    self.thread.update(cx, |thread, cx| thread.stop(cx));
                }
            }
        }
    }

    /// The list over the composer, if any: a list micro offered, the add
    /// menu, or the commands matching a `/` being typed.
    fn palette(&self, cx: &App) -> Option<Palette> {
        let thread = self.thread.read(cx);
        let text = self.composer.read(cx).text();
        if let Some(choice) = &thread.choice {
            let query = text.trim();
            let matched = match_names(choice.items.iter().map(|item| item.label.as_str()), query);
            let default_selection = match query.is_empty() {
                true => choice
                    .items
                    .iter()
                    .position(|item| item.current)
                    .unwrap_or(0),
                false => 0,
            };
            let (rows, actions) = matched
                .into_iter()
                .map(|found| {
                    let item = &choice.items[found.index];
                    let row = MenuRow {
                        icon: None,
                        title: item.label.clone().into(),
                        highlights: found.highlights,
                        detail: (!item.detail.is_empty()).then(|| item.detail.clone().into()),
                        checked: item.current,
                    };
                    (row, PaletteAction::Pick(item.command.clone()))
                })
                .unzip();
            let caption = match &choice.hint {
                Some(hint) => format!("{} · {hint}", choice.title),
                None => choice.title.clone(),
            };
            return Some(Palette {
                kind: PaletteKind::Choice(choice.title.clone()),
                sections: vec![MenuSection {
                    caption: Some(caption.into()),
                    rows,
                }],
                actions,
                default_selection,
            });
        }
        let commands = thread.composer_commands();
        if matches!(self.menu, Some(Menu::Add)) {
            return Some(add_palette(
                commands,
                thread.context_used(),
                (self.in_repository && !self.embedded).then_some(self.attempt_models.len()),
            ));
        }
        if self.palette_dismissed.as_deref() == Some(text) {
            return None;
        }
        match slash_query(text) {
            Some(query) => {
                let revision = thread.revision;
                let command_count = commands.len();
                if let Some(cached) = self.caches.slash_palette.borrow().as_ref()
                    && cached.query == query
                    && cached.thread_revision == revision
                    && cached.command_count == command_count
                    && cached.embedded == self.embedded
                {
                    return cached.palette.clone();
                }
                let mut commands = commands.to_vec();
                if thread.state.delegated_by.is_none()
                    && thread.state.side_chat.is_none()
                    && !self.embedded
                {
                    for (name, description) in [
                        ("side", "Ask a side question in a new side chat"),
                        ("btw", "Same as /side"),
                    ] {
                        if !commands.iter().any(|command| command.name == name) {
                            commands.push(SlashCommand {
                                name: name.into(),
                                argument: Some("question".into()),
                                description: description.into(),
                                source: CommandSource::Micro,
                            });
                        }
                    }
                }
                let built = slash_palette(&commands, query, thread.context_used());
                *self.caches.slash_palette.borrow_mut() = Some(palettes::CachedSlashPalette {
                    query: query.to_owned(),
                    thread_revision: revision,
                    command_count,
                    embedded: self.embedded,
                    palette: built.clone(),
                });
                built
            }
            None => self.mention_palette(),
        }
    }

    /// The files and folders matching the `@` mention being typed.
    fn mention_palette(&self) -> Option<Palette> {
        let mention = self.mention.as_ref()?;
        if mention.matches.is_empty() {
            return None;
        }
        let entries = mention.index.entries();
        let (rows, actions) = mention
            .matches
            .iter()
            .map(|found| {
                let entry = &entries[found.index];
                let row = MenuRow {
                    icon: Some(if entry.is_dir {
                        RowIcon::Directory
                    } else {
                        RowIcon::File(entry.path.clone().into())
                    }),
                    title: entry.name().to_string().into(),
                    highlights: mentions::name_highlights(entry, &found.highlights),
                    detail: (!entry.dir().is_empty()).then(|| entry.dir().to_string().into()),
                    checked: false,
                };
                let action =
                    PaletteAction::Mention(mentions::mention_text(&entry.path, entry.is_dir));
                (row, action)
            })
            .unzip();
        Some(Palette {
            kind: PaletteKind::Mention,
            sections: vec![MenuSection {
                caption: None,
                rows,
            }],
            actions,
            default_selection: 0,
        })
    }

    /// Bring the palette's selection and the composer's key handling in line
    /// with what is open. With `reset`, or when a different palette opens,
    /// the selection returns to its default.
    fn refresh_palette(&mut self, reset: bool, cx: &mut Context<Self>) {
        self.update_mention(cx);
        let palette = self.palette(cx);
        let kind = palette.as_ref().map(|palette| palette.kind.clone());
        if reset || kind != self.palette_kind {
            self.palette_selected = palette
                .as_ref()
                .map_or(0, |palette| palette.default_selection);
            self.reveal_selection = true;
        }
        self.palette_kind = kind;
        let open = palette.is_some();
        self.composer
            .update(cx, |composer, _| composer.set_intercept_navigation(open));
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(palette) = self.palette(cx) else {
            return;
        };
        let count = row_count(&palette.sections) as isize;
        if count == 0 {
            return;
        }
        let current = (self.palette_selected as isize).min(count - 1);
        self.palette_selected = (current + delta).rem_euclid(count) as usize;
        self.reveal_selection = true;
        cx.notify();
    }

    /// Act on the selected row of the palette. Tab completes a command's
    /// name where enter would run it.
    fn accept_palette(&mut self, complete: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(palette) = self.palette(cx) else {
            return;
        };
        let Some(action) = palette.actions.into_iter().nth(self.palette_selected) else {
            return;
        };
        match action {
            PaletteAction::AttachFiles | PaletteAction::AttachFolder => {
                self.close_menu(window, cx);
                self.pick_attachments(matches!(action, PaletteAction::AttachFolder), window, cx);
            }
            PaletteAction::Attempts => {
                self.menu = Some(Menu::Attempts);
                cx.notify();
            }
            PaletteAction::Prefix(prefix) => {
                self.menu = None;
                self.composer.update(cx, |composer, cx| {
                    let rest = composer.text().trim_start().to_string();
                    composer.set_text(format!("{prefix}{rest}"), cx);
                });
            }
            PaletteAction::Command(command) => match (complete, slash_accept(&command)) {
                (false, SlashAccept::Run(line)) => {
                    self.composer
                        .update(cx, |composer, cx| composer.set_text("", cx));
                    self.thread
                        .update(cx, |thread, cx| thread.run_command(line, cx));
                    self.list.set_follow_mode(FollowMode::Tail);
                }
                _ => self.composer.update(cx, |composer, cx| {
                    composer.set_text(slash_completion(&command), cx)
                }),
            },
            PaletteAction::Pick(command) => {
                self.composer
                    .update(cx, |composer, cx| composer.set_text("", cx));
                self.thread
                    .update(cx, |thread, cx| thread.pick(command, cx));
                self.list.set_follow_mode(FollowMode::Tail);
            }
            PaletteAction::Mention(mention) => self.complete_mention(&mention, cx),
        }
        window.focus(&self.composer.focus_handle(cx), cx);
        self.refresh_palette(true, cx);
    }

    /// Attach the files or folder chosen in the native path dialog.
    fn pick_attachments(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update_in(cx, |this, window, cx| this.attach_paths(paths, window, cx));
            }
        })
        .detach();
    }

    /// Open the menu of `anchor`, or close it when it is open.
    fn toggle_menu(&mut self, anchor: MenuAnchor, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_dismissed.take() == Some(anchor) {
            return;
        }
        if self.menu.as_ref().map(Menu::anchor) == Some(anchor) {
            self.close_menu(window, cx);
            return;
        }
        self.close_menu(window, cx);
        match anchor {
            MenuAnchor::Add => {
                self.thread
                    .update(cx, |thread, cx| thread.refresh_draft_commands(cx));
                self.menu = Some(Menu::Add);
                window.focus(&self.composer.focus_handle(cx), cx);
            }
            MenuAnchor::Access => {
                self.menu = Some(Menu::Access);
                self.access_preview = None;
                window.focus(&self.access_focus, cx);
            }
            MenuAnchor::Attempts => self.menu = Some(Menu::Attempts),
            MenuAnchor::Model => self.open_models(window, cx),
        }
        self.refresh_palette(false, cx);
    }

    pub(crate) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        if matches!(menu, Menu::Access | Menu::Models(_) | Menu::AttemptModel(_)) {
            window.focus(&self.composer.focus_handle(cx), cx);
        }
        self.model_picker_subscription = None;
        self.picker_permissions_open = false;
        self.effort_highlight = None;
        self.refresh_palette(false, cx);
    }

    /// Close the open menu after a click outside it, remembering its anchor
    /// for the rest of this click.
    fn dismiss_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(anchor) = self.menu.as_ref().map(Menu::anchor) else {
            return;
        };
        self.menu_dismissed = Some(anchor);
        self.close_menu(window, cx);
        cx.defer_in(window, |this, _, _| this.menu_dismissed = None);
    }

    fn open_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.thread
            .update(cx, |thread, cx| thread.refresh_model_metadata(cx));
        let current = self
            .thread
            .read(cx)
            .model_identity()
            .map(|(provider, id)| (provider.to_owned(), id.to_owned()));
        let picker = cx.new(|cx| ModelPicker::new(current, window, cx).with_effort());
        self.show_models(picker, window, cx);
    }

    fn show_models(
        &mut self,
        picker: Entity<ModelPicker>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&picker.focus_handle(cx), cx);
        self.model_picker_subscription = Some(cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &ModelPickerEvent, window, cx| match event {
                ModelPickerEvent::Picked { provider, id } => {
                    this.thread.update(cx, |thread, cx| {
                        thread.set_model(provider.clone(), id.clone(), cx)
                    });
                    this.focus_effort(window, cx);
                }
                ModelPickerEvent::OpenProviders => {
                    this.close_menu(window, cx);
                    window.dispatch_action(Box::new(crate::workspace::OpenProviders), cx);
                }
                ModelPickerEvent::FocusEffort => this.focus_effort(window, cx),
                ModelPickerEvent::Dismissed => this.close_menu(window, cx),
            },
        ));
        self.menu = Some(Menu::Models(picker));
        cx.notify();
    }

    /// Set how many attempts the next prompt runs as, keeping the models
    /// already chosen for the attempts that remain.
    fn set_attempt_count(&mut self, count: usize, cx: &mut Context<Self>) {
        self.attempt_models
            .resize(count.clamp(1, MAX_ATTEMPTS), None);
        cx.notify();
    }

    /// Open the model list for one attempt; picking returns to the attempts.
    fn open_attempt_model(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .attempt_models
            .get(index)
            .cloned()
            .flatten()
            .or_else(|| self.thread.read(cx).state.model.clone());
        let picker = cx.new(|cx| ModelPicker::new(current, window, cx));
        window.focus(&picker.focus_handle(cx), cx);
        self.model_picker_subscription = Some(cx.subscribe_in(
            &picker,
            window,
            move |this, _, event: &ModelPickerEvent, window, cx| {
                if matches!(event, ModelPickerEvent::OpenProviders) {
                    this.close_menu(window, cx);
                    window.dispatch_action(Box::new(crate::workspace::OpenProviders), cx);
                    return;
                }
                if matches!(event, ModelPickerEvent::FocusEffort) {
                    return;
                }
                if let ModelPickerEvent::Picked { provider, id } = event
                    && let Some(model) = this.attempt_models.get_mut(index)
                {
                    *model = Some((provider.clone(), id.clone()));
                }
                this.model_picker_subscription = None;
                this.menu = Some(Menu::Attempts);
                window.focus(&this.composer.focus_handle(cx), cx);
                cx.notify();
            },
        ));
        self.menu = Some(Menu::AttemptModel(picker));
        cx.notify();
    }

    /// What an attempt's model is called: the thread's own model by its
    /// name, any other by its id.
    fn attempt_model_name(&self, model: Option<&(String, String)>, cx: &App) -> String {
        let thread = self.thread.read(cx);
        let own = thread.state.model.as_ref();
        match model {
            Some((_, id)) if model != own => id.clone(),
            _ => thread.model_label().to_owned(),
        }
    }

    fn markdown_for(&mut self, key: (usize, usize), text: &str) -> Rc<Markdown> {
        match self.markdown.get(&key) {
            Some(parsed) if parsed.source() == text => parsed.clone(),
            _ => {
                let parsed = Rc::new(Markdown::new(text));
                self.markdown.insert(key, parsed.clone());
                parsed
            }
        }
    }
}

impl Focusable for ThreadView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if !self.thread.read(cx).child_accepts_input() {
            self.readonly_focus.clone()
        } else {
            self.composer.focus_handle(cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn sandbox_approval_stays_visible_when_tool_calls_are_hidden() {
        let entries = vec![Entry::SandboxApproval(crate::engine::ApprovalActivity {
            id: "request".into(),
            capability: "network".into(),
            reason: "Read the remote refs".into(),
            command: "git fetch".into(),
            status: crate::engine::ApprovalStatus::Waiting,
        })];
        for visibility in [ToolCallVisibility::HideAll, ToolCallVisibility::Zen] {
            let rows = timeline_rows_visible(&entries, &HashSet::new(), false, true, visibility);
            assert!(rows.contains(&Row::Entry(0)));
        }
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn large_clipboard_text_stages_private_files_and_can_be_pasted_inline() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::new(directory.path()), cx);
            crate::bind_keys(cx);
        });
        let clipboard = app.clone();
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = crate::store::ThreadState::new("Paste", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });

        clipboard.write_to_clipboard(gpui::ClipboardItem::new_string("small paste".into()));
        cx.simulate_keystrokes("cmd-v");
        assert_eq!(
            view.read_with(cx, |view, cx| view.composer.read(cx).text().to_owned()),
            "small paste"
        );

        let large = "é".repeat(16 * 1024);
        clipboard.write_to_clipboard(gpui::ClipboardItem::new_string(large.clone()));
        cx.simulate_keystrokes("cmd-v cmd-v");
        cx.run_until_parked();
        let files = view.read_with(cx, |view, cx| {
            assert_eq!(view.composer.read(cx).text(), "small paste");
            assert!(view
                .file_note
                .as_ref()
                .is_some_and(|note| note.contains("⌘⇧V")));
            view.thread.read(cx).state.draft.files.clone()
        });
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "pasted-text.txt");
        assert_eq!(files[1].name, "pasted-text-2.txt");
        for file in files {
            assert!(!file.published);
            assert_eq!(file.size_bytes, 32 * 1024);
            assert_eq!(std::fs::read_to_string(file.path).unwrap(), large);
        }

        cx.simulate_keystrokes("cmd-a cmd-shift-v");
        cx.run_until_parked();
        view.read_with(cx, |view, cx| {
            assert_eq!(view.composer.read(cx).text(), large);
            assert_eq!(view.thread.read(cx).state.draft.files.len(), 2);
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn fresh_draft_accepts_typing_across_the_visible_composer() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = crate::store::ThreadState::new("Draft", None);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("composer-text-area").unwrap();
        for position in [
            bounds.center(),
            point(bounds.left() + px(4.), bounds.center().y),
            point(bounds.right() - px(4.), bounds.center().y),
            point(bounds.center().x, bounds.top() + px(4.)),
            point(bounds.center().x, bounds.bottom() - px(4.)),
        ] {
            cx.update(|window, cx| window.blur(cx));
            cx.simulate_click(position, gpui::Modifiers::default());
            cx.update(|window, cx| {
                assert!(
                    view.read(cx).composer.focus_handle(cx).is_focused(window),
                    "Click at {position:?} did not focus the composer within {bounds:?}"
                );
            });
            cx.simulate_keystrokes("a");
        }
        assert_eq!(
            view.read_with(cx, |view, cx| view.composer.read(cx).text().to_owned()),
            "aaaaa"
        );
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn restored_unwritten_chat_keeps_its_draft_when_permissions_change() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let old = runtime
            .block_on(store.create_with_id("unwritten", directory.path(), "model"))
            .unwrap();
        assert!(runtime
            .block_on(store.create_with_id("unwritten", directory.path(), "model"))
            .is_err());
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(store.clone(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let mut state = crate::store::ThreadState::new("Previous draft", None);
            state.session_id = Some(old.id().to_owned());
            state.draft.text = "Keep this draft".into();
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        let deadline = Instant::now() + Duration::from_secs(8);
        let thread = view.read_with(cx, |view, _| view.thread.clone());
        loop {
            cx.run_until_parked();
            if thread.read_with(cx, |thread, _| thread.state.session_id.is_none()) {
                break;
            }
            assert!(Instant::now() < deadline, "Draft session check timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        let permissions = cx.debug_bounds("composer-access").unwrap();
        cx.simulate_click(permissions.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let option = cx.debug_bounds("permission-read-only").unwrap();
        cx.simulate_click(option.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("chat-draft-heading").is_some());
        assert_eq!(
            view.read_with(cx, |view, cx| view.draft_text(cx).to_owned()),
            "Keep this draft"
        );
        thread.read_with(cx, |thread, _| {
            assert_eq!(thread.status, ThreadStatus::Dormant);
            assert!(thread.state.session_id.is_none());
            assert!(thread.failure.is_none());
            assert_eq!(thread.state.access, Some(Access::ReadOnly));
        });
        assert!(!runtime.block_on(store.exists(old.id())).unwrap());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn choosing_model_and_access_keeps_the_draft_heading_and_text_until_the_first_message() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let mut state = crate::store::ThreadState::new("Draft", None);
            state.access = Some(Access::AskForApproval);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("chat-draft-heading").is_some());
        let access = cx.debug_bounds("composer-access").unwrap();
        cx.simulate_click(access.center(), gpui::Modifiers::default());
        let read_only = cx.debug_bounds("permission-read-only").unwrap();
        cx.simulate_click(read_only.center(), gpui::Modifiers::default());
        let text_area = cx.debug_bounds("composer-text-area").unwrap();
        cx.simulate_click(text_area.center(), gpui::Modifiers::default());
        cx.simulate_keystrokes("/");
        assert_eq!(
            view.read_with(cx, |view, cx| view.composer.read(cx).text().to_owned()),
            "/"
        );
        cx.update(|_, cx| {
            view.read(cx)
                .composer
                .clone()
                .update(cx, |editor, cx| editor.set_text("Draft prompt", cx));
        });
        let add = cx.debug_bounds("composer-add").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let model = micro_models::Catalog::bundled().models()[0].clone();
        let catalog = crate::engine::AvailableModels {
            models: vec![crate::engine::ModelChoice::from(&model)],
            error: None,
        };
        cx.update(|window, cx| {
            let picker = cx
                .new(|cx| ModelPicker::with_catalog(None, Some(catalog), window, cx).with_effort());
            view.update(cx, |view, cx| {
                view.close_menu(window, cx);
                view.show_models(picker, window, cx);
            });
        });
        cx.run_until_parked();
        let first = cx.debug_bounds("model-option-0").unwrap();
        cx.simulate_click(first.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let footer = cx.debug_bounds("picker-permissions").unwrap();
        cx.simulate_click(footer.center(), gpui::Modifiers::default());
        let option = cx.debug_bounds("permission-full").unwrap();
        cx.simulate_click(option.center(), gpui::Modifiers::default());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(cx.debug_bounds("chat-draft-heading").is_some());
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).composer.read(cx).text(), "Draft prompt");
            let thread = view.read(cx).thread.clone();
            thread.update(cx, |thread, cx| {
                assert_eq!(thread.status, ThreadStatus::Dormant);
                assert!(thread.state.session_id.is_none());
                assert!(thread.failure.is_none());
                assert!(thread.transcript.entries.is_empty());
                assert_eq!(thread.state.model, Some((model.provider, model.id)));
                assert_eq!(thread.state.access, Some(Access::Full));
                thread.set_thinking(micro_types::ThinkingLevel::High, cx);
                assert_eq!(
                    thread.state.thinking,
                    Some(micro_types::ThinkingLevel::High)
                );
                thread
                    .transcript
                    .apply(micro_types::AgentEvent::MessageStart {
                        message: micro_types::Message::user("Start the conversation"),
                    });
                cx.emit(ThreadEvent::Updated);
            });
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("chat-draft-heading").is_none());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn model_footer_permissions_preserves_picker_across_selection_and_escape() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let (view, cx) = app.add_window_view(|window, cx| {
            let mut state = crate::store::ThreadState::new("Permissions", None);
            state.access = Some(Access::AskForApproval);
            let thread = cx.new(|_| Thread::new(directory.path().to_owned(), state));
            ThreadView::new(thread, window, cx)
        });
        let picker = cx.update(|window, cx| {
            let picker = cx.new(|cx| ModelPicker::for_test(window, cx));
            view.update(cx, |view, cx| {
                window.focus(&picker.focus_handle(cx), cx);
                view.menu = Some(Menu::Models(picker.clone()));
                cx.notify();
            });
            picker
        });
        cx.run_until_parked();
        let footer = cx.debug_bounds("picker-permissions").unwrap();
        cx.simulate_click(footer.center(), gpui::Modifiers::default());
        let option = cx.debug_bounds("permission-read-only").unwrap();
        cx.simulate_click(option.center(), gpui::Modifiers::default());
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert_eq!(view.thread.read(cx).state.access, Some(Access::ReadOnly));
            assert!(matches!(&view.menu, Some(Menu::Models(open)) if *open == picker));
            assert!(!view.picker_permissions_open);
            assert!(view.picker_permissions_trigger.is_focused(window));
        });
        cx.simulate_keystrokes("enter");
        assert!(cx.debug_bounds("composer-permissions").is_some());
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(matches!(&view.menu, Some(Menu::Models(open)) if *open == picker));
            assert!(!view.picker_permissions_open);
            assert!(view.picker_permissions_trigger.is_focused(window));
        });
        cx.simulate_keystrokes("up left enter");
        assert_eq!(
            view.read_with(cx, |view, cx| view.thread.read(cx).state.access),
            Some(Access::AskForApproval)
        );
        assert!(cx.debug_bounds("model-menu").is_some());
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |view, _| view.menu.is_none()));
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn user_images_open_gallery_and_keyboard_returns_focus() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            crate::engine::init(micro_session::SessionStore::in_memory(), cx);
            crate::bind_keys(cx);
        });
        let png = crate::transcript::decode_image("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO7+2gAAAABJRU5ErkJggg==", "image/png").unwrap();
        let dialog = app.clone();
        let (view, cx) = app.add_window_view(|window, cx| {
            let state = crate::store::ThreadState::new("Images", None);
            let thread = cx.new(|_| {
                let mut thread = Thread::new(directory.path().to_owned(), state);
                thread.transcript.entries.push(Entry::User {
                    timestamp: 0,
                    text: "Pictures".into(),
                    files: Vec::new(),
                    images: vec![png.clone(); 5],
                });
                thread.transcript.entries.push(Entry::User {
                    timestamp: 1,
                    text: String::new(),
                    files: Vec::new(),
                    images: vec![png.clone()],
                });
                thread
            });
            let view = ThreadView::new(thread, window, cx);
            window.focus(&view.composer.focus_handle(cx), cx);
            view
        });
        cx.run_until_parked();
        let preview = cx.debug_bounds("user-image-preview-0").unwrap();
        let single = cx.debug_bounds("user-image-preview-1").unwrap();
        for bounds in [preview, single] {
            assert!(bounds.size.width <= px(240.) && bounds.size.height <= px(144.));
        }
        assert!(cx.debug_bounds("user-image-0-4").is_none());
        for selector in [
            "user-image-0-0",
            "user-image-0-1",
            "user-image-0-2",
            "user-image-0-3",
        ] {
            let tile = cx.debug_bounds(selector).unwrap();
            assert!(tile.size.width > px(0.) && tile.size.height > px(0.));
            assert!(tile.right() <= preview.right() && tile.bottom() <= preview.bottom());
        }
        let more = cx.debug_bounds("user-image-0-3").unwrap();
        cx.simulate_mouse_down(more.center(), MouseButton::Left, gpui::Modifiers::default());
        let preview_focus = cx.update(|window, cx| window.focused(cx).unwrap());
        cx.simulate_mouse_up(more.center(), MouseButton::Left, gpui::Modifiers::default());
        assert!(cx.debug_bounds("image-gallery").is_some());
        let selected = |cx: &gpui::VisualTestContext| {
            view.read_with(cx, |view, _| view.image_gallery.as_ref().unwrap().index)
        };
        assert_eq!(selected(cx), 3);
        cx.simulate_keystrokes("right");
        assert_eq!(selected(cx), 4);
        cx.simulate_keystrokes("right");
        assert_eq!(selected(cx), 0);
        let expanded = cx
            .debug_bounds("expanded-image")
            .expect("current image is in the gallery")
            .center();
        cx.simulate_mouse_move(expanded, None, gpui::Modifiers::default());
        cx.simulate_mouse_down(expanded, MouseButton::Right, gpui::Modifiers::default());
        cx.simulate_mouse_up(expanded, MouseButton::Right, gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(
            view.read_with(cx, |view, _| view
                .image_gallery
                .as_ref()
                .is_some_and(|gallery| gallery.actions_at.is_some())),
            "media menu should be requested at {expanded:?}"
        );
        let save = cx
            .debug_bounds("gallery-save")
            .expect("right-click on the image opens the media menu")
            .center();
        cx.simulate_click(save, gpui::Modifiers::default());
        assert!(dialog.did_prompt_for_new_path());
        let saved = directory.path().join("exported.png");
        dialog.simulate_new_path_selection(|_| Some(saved.clone()));
        cx.run_until_parked();
        assert_eq!(std::fs::read(saved).unwrap(), png.bytes);
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            let view = view.read(cx);
            assert!(view.image_gallery.is_none());
            assert!(preview_focus.is_focused(window));
        });
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        assert_eq!(selected(cx), 3);
        cx.simulate_keystrokes("escape");
        cx.simulate_resize(gpui::size(px(240.), px(720.)));
        cx.update(|_, cx| {
            view.update(cx, |view, cx| {
                view.set_chat_lane(ChatLane::for_width(px(240.)), false, cx);
            });
        });
        cx.run_until_parked();
        let narrow = cx.debug_bounds("user-image-preview-1").unwrap();
        assert!(narrow.size.width > px(0.) && narrow.size.width < single.size.width);
    }

    #[test]
    fn visibility_filters_tools_without_changing_entries() {
        let mut done = tool("done");
        let mut failed = tool("failed");
        if let Entry::Tool(call) = &mut done {
            call.status = ToolStatus::Done;
        }
        if let Entry::Tool(call) = &mut failed {
            call.status = ToolStatus::Failed;
        }
        let entries = vec![done, failed];
        assert_eq!(
            visible_rows(&entries, ToolCallVisibility::ShowAll, false),
            vec![Row::Tools(0..2)]
        );
        assert_eq!(
            visible_rows(&entries, ToolCallVisibility::HideSuccessful, false),
            vec![Row::Tools(1..2)]
        );
        assert!(visible_rows(&entries, ToolCallVisibility::HideAll, false).is_empty());
        assert!(visible_rows(&entries, ToolCallVisibility::Zen, false).is_empty());
        assert_eq!(entries.len(), 2);
    }

    #[test]
    fn zen_keeps_only_final_assistant_text_and_notices() {
        let answer = |text: &str| Entry::Assistant {
            blocks: vec![Block::Text(text.into())],
            streaming: Default::default(),
        };
        let entries = vec![
            answer("working"),
            tool("call"),
            answer("done"),
            Entry::Notice {
                text: "error".into(),
                kind: NoticeKind::Error,
            },
        ];
        assert_eq!(
            visible_rows(&entries, ToolCallVisibility::Zen, false),
            vec![Row::AnswerText(2), Row::Entry(3)]
        );
    }

    fn tool(id: &str) -> Entry {
        Entry::Tool(ToolCall {
            id: id.into(),
            name: "read".into(),
            arguments: json!({}),
            output: String::new(),
            status: ToolStatus::Done,
            nested: Vec::new(),
            child: None,
        })
    }

    #[test]
    fn consecutive_tool_calls_share_a_row() {
        let entries = vec![
            Entry::User {
                timestamp: 0,
                text: "hi".into(),
                files: Vec::new(),
                images: Vec::new(),
            },
            tool("a"),
            tool("b"),
            Entry::Worked { seconds: 3 },
            tool("c"),
        ];
        assert_eq!(
            rows(&entries),
            vec![
                Row::Entry(0),
                Row::Tools(1..3),
                Row::Entry(3),
                Row::Tools(4..5)
            ]
        );
    }

    #[test]
    fn a_silent_reply_between_calls_keeps_them_together() {
        let silent = Entry::Assistant {
            blocks: Vec::new(),
            streaming: std::collections::BTreeMap::new(),
        };
        let entries = vec![tool("a"), silent.clone(), tool("b"), silent];
        assert_eq!(rows(&entries), vec![Row::Tools(0..3)]);
    }

    #[test]
    fn completed_turn_folds_work_before_its_answer_and_preserves_notices() {
        let entries = vec![
            tool("first"),
            Entry::Notice {
                text: "Stopped.".into(),
                kind: NoticeKind::Info,
            },
            tool("second"),
            Entry::Assistant {
                blocks: vec![Block::Text("Done".into())],
                streaming: Default::default(),
            },
            Entry::Worked { seconds: 3 },
        ];
        let header = Row::Work {
            index: 3,
            seconds: Some(3),
        };
        let collapsed = timeline_rows(&entries, &HashSet::new(), false, false);
        assert_eq!(
            collapsed,
            vec![
                Row::Tools(0..1),
                Row::Entry(1),
                header.clone(),
                Row::Entry(3)
            ]
        );
        let expanded = timeline_rows(&entries, &HashSet::from([3]), false, false);
        assert_eq!(
            expanded,
            vec![
                Row::Tools(0..1),
                Row::Entry(1),
                header,
                Row::Tools(2..3),
                Row::Entry(3)
            ]
        );
    }

    #[test]
    fn history_without_durations_folds_completed_work_and_keeps_live_work_visible() {
        let user = Entry::User {
            timestamp: 0,
            text: "go".into(),
            files: Vec::new(),
            images: vec![],
        };
        let answer = Entry::Assistant {
            blocks: vec![Block::Text("Done".into())],
            streaming: Default::default(),
        };
        let entries = vec![
            user.clone(),
            tool("a"),
            answer.clone(),
            user,
            tool("b"),
            answer,
        ];
        let header = |index| Row::Work {
            index,
            seconds: None,
        };
        let rows = timeline_rows(&entries, &HashSet::new(), false, true);
        assert_eq!(
            rows,
            vec![
                Row::Entry(0),
                header(2),
                Row::Entry(2),
                Row::Entry(3),
                Row::Working,
                Row::Tools(4..5),
                Row::Entry(5)
            ]
        );
        let rows = timeline_rows(&entries, &HashSet::new(), false, false);
        assert_eq!(
            rows,
            vec![
                Row::Entry(0),
                header(2),
                Row::Entry(2),
                Row::Entry(3),
                header(5),
                Row::Entry(5)
            ]
        );
    }

    #[test]
    fn folds_reasoning_within_the_final_message_with_or_without_a_recorded_duration() {
        let reply = Entry::Assistant {
            blocks: vec![Block::Thinking("Check".into()), Block::Text("Done".into())],
            streaming: Default::default(),
        };
        for seconds in [None, Some(4)] {
            let mut entries = vec![reply.clone()];
            entries.extend(seconds.map(|seconds| Entry::Worked { seconds }));
            let header = Row::Work { index: 0, seconds };
            assert_eq!(
                timeline_rows(&entries, &HashSet::new(), false, false),
                vec![header.clone(), Row::AnswerText(0)]
            );
            assert_eq!(
                timeline_rows(&entries, &HashSet::from([0]), false, false),
                vec![header, Row::Entry(0)]
            );
        }
    }

    #[test]
    fn a_plain_reply_has_no_empty_work_disclosure() {
        let entries = vec![
            Entry::Assistant {
                blocks: vec![Block::Text("Done.".into())],
                streaming: Default::default(),
            },
            Entry::Worked { seconds: 1 },
        ];
        assert_eq!(
            timeline_rows(&entries, &HashSet::new(), false, false),
            vec![Row::Entry(0)]
        );
    }

    #[test]
    fn stopped_work_stays_itemized_until_the_next_turn_and_can_then_be_disclosed() {
        let prompt = Entry::User {
            timestamp: 0,
            text: "Check".into(),
            images: Vec::new(),
            files: Vec::new(),
        };
        let mut entries = vec![
            prompt.clone(),
            tool("a"),
            Entry::Interrupted { seconds: Some(5) },
        ];
        assert_eq!(
            timeline_rows(&entries, &HashSet::new(), false, false),
            vec![Row::Entry(0), Row::Tools(1..2), Row::Entry(2)]
        );
        entries.push(prompt);
        let stopped = Row::Stopped {
            index: 2,
            seconds: Some(5),
        };
        assert_eq!(
            timeline_rows(&entries, &HashSet::new(), false, false),
            vec![Row::Entry(0), stopped.clone(), Row::Entry(3)]
        );
        assert_eq!(
            timeline_rows(&entries, &HashSet::from([2]), false, false),
            vec![Row::Entry(0), stopped, Row::Tools(1..2), Row::Entry(3)]
        );
        assert_eq!(work_duration(185), "3m 5s");
        assert_eq!(work_duration(3720), "1h 2m 0s");
    }

    #[test]
    fn edits_show_what_they_replaced() {
        let Entry::Tool(mut call) = tool("e") else {
            unreachable!();
        };
        call.name = "edit".into();
        call.arguments = json!({ "path": "a", "old_string": "x\ny", "new_string": "z" });
        assert_eq!(
            tool_details::edit_lines(&call),
            vec![
                tool_details::EditLine::Removed("x".into()),
                tool_details::EditLine::Removed("y".into()),
                tool_details::EditLine::Added("z".into())
            ]
        );
    }

    #[test]
    fn model_names_drop_the_vendor_prefix() {
        assert_eq!(short_model_name("Z.ai: GLM 5.3"), "GLM 5.3");
        assert_eq!(short_model_name("Claude Opus"), "Claude Opus");
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(format_duration(42), "42s");
        assert_eq!(format_duration(185), "3m 05s");
        assert_eq!(format_duration(3720), "1h 02m");
    }
}
