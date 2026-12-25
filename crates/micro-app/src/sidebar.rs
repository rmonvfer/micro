//! The sidebar: the user's arrangement of threads and groups, search, drag
//! and drop, and the workspace's context menus.

mod chrome;
mod menus;
mod project_identities;
mod rows;
pub(crate) use project_identities::ProjectIdentities;

use chrome::{SidebarChromeFooter, SidebarChromeHeader};
use std::{
    collections::{BTreeSet, HashMap},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui::{
    deferred, div, point, prelude::*, px, AnyElement, ClickEvent, Context, DragMoveEvent,
    FocusHandle, Focusable, Global, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    SharedString, Window,
};

use unicode_segmentation::UnicodeSegmentation as _;

use crate::{
    components::{
        icon, icon_button, menu_caption, menu_choice, menu_separator, menu_surface, spinner,
        tooltip, DragPreview,
    },
    git,
    settings::{ProjectOrder, SettingsStore},
    store::{now_ms, project_name},
    tabs::{Entry, GroupId, Row, TabColor, TabDestination, TabIcon, TabId, TabLayout},
    theme::{self, Theme},
    thread::{Thread, ThreadStatus, TurnOutcome},
    transcript::Entry as TranscriptEntry,
    workspace::{
        is_present, place_name, AddProject, MenuKind, OpenEarlierSession, Target, Workspace,
    },
};

/// Indentation of threads inside a group.
const GROUP_INDENT: gpui::Rems = gpui::rems(0.75);
/// How many recent projects the new thread menu offers.
const MENU_PROJECTS: usize = 8;
const FOLDER_PREVIEW: usize = 6;
const ROW_GUTTER: theme::DynamicSpacing = theme::DynamicSpacing::Base06;

pub(crate) fn navigation_selection(theme: &Theme) -> Hsla {
    theme
        .panel_background
        .blend(theme.text_accent.opacity(0.14))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThreadRow {
    Default,
    Folder,
    Slim,
    Search,
}

pub(crate) struct SidebarNavigation {
    handles: HashMap<TabId, FocusHandle>,
    rows: Vec<(TabId, usize)>,
    project_scope: FocusHandle,
    new_thread: FocusHandle,
    command_palette: FocusHandle,
    menu: FocusHandle,
}

impl SidebarNavigation {
    pub(crate) fn new(cx: &gpui::App) -> Self {
        Self {
            handles: HashMap::new(),
            rows: Vec::new(),
            project_scope: cx.focus_handle(),
            new_thread: cx.focus_handle(),
            command_palette: cx.focus_handle(),
            menu: cx.focus_handle(),
        }
    }

    pub(crate) fn menu_contains_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.menu.contains_focused(window, cx)
    }
}

#[derive(Default)]
struct SidebarRows {
    elements: Vec<AnyElement>,
    threads: Vec<(TabId, usize)>,
}

impl SidebarRows {
    fn push_thread(&mut self, id: TabId, element: AnyElement) {
        self.threads.push((id, self.elements.len()));
        self.elements.push(element);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ThreadActivity {
    Waiting,
    Failed,
    Running,
    Unread,
    Complete,
}

impl ThreadActivity {
    fn for_thread(thread: &Thread, unread: bool) -> Option<Self> {
        if thread.needs_answer() {
            Some(Self::Waiting)
        } else if thread.failure.is_some()
            || matches!(thread.status, ThreadStatus::Failed(_))
            || thread.turn_outcome == TurnOutcome::Failed
        {
            Some(Self::Failed)
        } else if thread.is_running() {
            Some(Self::Running)
        } else if unread {
            Some(Self::Unread)
        } else if thread.turn_outcome == TurnOutcome::Complete
            && thread
                .transcript
                .entries
                .iter()
                .rev()
                .find(|entry| {
                    matches!(
                        entry,
                        TranscriptEntry::User { .. } | TranscriptEntry::Assistant { .. }
                    )
                })
                .is_some_and(|entry| matches!(entry, TranscriptEntry::Assistant { .. }))
        {
            Some(Self::Complete)
        } else {
            None
        }
    }

    fn stays_visible(self) -> bool {
        self != Self::Complete
    }

    fn appearance(self, theme: &Theme) -> (&'static str, &'static str, Hsla) {
        match self {
            Self::Waiting => ("circle-alert", "Input needed", theme.warning()),
            Self::Failed => ("circle-x", "Failed", theme.error()),
            Self::Running => ("loader-circle", "Running", theme.text_accent),
            Self::Unread => ("circle", "Unread", theme.text_accent),
            Self::Complete => ("circle-check", "Completed", theme.text_muted),
        }
    }
}

#[derive(Default)]
struct SidebarBranches {
    entries: HashMap<PathBuf, (Instant, Option<String>)>,
    pending: bool,
}

impl Global for SidebarBranches {}

impl SidebarBranches {
    fn refresh(paths: BTreeSet<PathBuf>, cx: &mut Context<Workspace>) {
        const REFRESH_INTERVAL: Duration = Duration::from_secs(5);

        let now = Instant::now();
        let cache = cx.default_global::<Self>();
        if cache.pending {
            return;
        }
        let pending: Vec<_> = paths
            .into_iter()
            .filter(|path| {
                cache.entries.get(path).is_none_or(|(checked_at, _)| {
                    now.duration_since(*checked_at) >= REFRESH_INTERVAL
                })
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        cache.pending = true;
        cx.spawn(async move |_, cx| {
            let branches = cx
                .background_executor()
                .spawn(async move {
                    pending
                        .into_iter()
                        .map(|path| {
                            let branch = git::current_branch(&path);
                            (path, branch)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            cx.update(|cx| {
                let cache = cx.default_global::<Self>();
                cache.pending = false;
                let now = Instant::now();
                let mut changed = false;
                for (path, branch) in branches {
                    let entry = cache.entries.entry(path).or_insert((now, None));
                    changed |= entry.1 != branch;
                    *entry = (now, branch);
                }
                if changed {
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }

    fn branch(thread: &Thread, cx: &gpui::App) -> Option<String> {
        if thread.state.chat {
            return None;
        }
        cx.try_global::<Self>()?
            .entries
            .get(&thread.cwd())?
            .1
            .clone()
    }
}

#[derive(Default)]
struct ProjectTree {
    pinned: Vec<Row>,
    loose: Vec<Row>,
    folders: Vec<(PathBuf, Vec<Row>)>,
    settled: Vec<TabId>,
}

/// Keep named groups together. Groups spanning multiple projects belong at the top level.
fn project_tree(
    layout: &TabLayout,
    projects: &HashMap<TabId, Option<PathBuf>>,
    scope: &[PathBuf],
    project_order: &[PathBuf],
    pinned_projects: &BTreeSet<PathBuf>,
    group_by_project: bool,
) -> ProjectTree {
    let mut tree = ProjectTree::default();
    let mut folders: HashMap<PathBuf, Vec<Row>> = HashMap::new();
    let in_scope = |project: Option<&PathBuf>| {
        scope.is_empty() || project.is_some_and(|path| scope.contains(path))
    };
    for path in scope.iter().chain(pinned_projects) {
        if group_by_project && in_scope(Some(path)) {
            folders.entry(path.clone()).or_default();
        }
    }
    for entry in layout.entries() {
        let group = match *entry {
            Entry::Tab(_) => None,
            Entry::Group(id) => layout.group(id),
        };
        let ids = match entry {
            Entry::Tab(id) => std::slice::from_ref(id),
            Entry::Group(_) => group.map(|group| group.tabs()).unwrap_or_default(),
        };
        let mut children = Vec::new();
        for &id in ids {
            let Some(project) = projects.get(&id).cloned() else {
                continue;
            };
            if !in_scope(project.as_ref()) {
                continue;
            }
            if layout.style(id).settled {
                tree.settled.push(id);
            } else {
                children.push((id, project));
            }
        }
        let Some((first, project)) = children.first() else {
            continue;
        };
        let same_project = children.iter().all(|(_, path)| path == project);
        let pinned = match group {
            Some(group) => group.tabs().iter().all(|id| layout.style(*id).pinned),
            None => layout.style(*first).pinned,
        };
        let rows = match project {
            _ if pinned => &mut tree.pinned,
            Some(project) if group_by_project && same_project => {
                folders.entry(project.clone()).or_default()
            }
            _ => &mut tree.loose,
        };
        if let Some(group) = group {
            rows.push(Row::Group(group.id));
        }
        rows.extend(children.into_iter().map(|(id, _)| Row::Tab {
            id,
            group: group.map(|group| group.id),
        }));
    }
    tree.folders = folders.into_iter().collect();
    tree.folders.sort_by(|(a, _), (b, _)| {
        let rank = |path| {
            (
                !pinned_projects.contains(path),
                project_order
                    .iter()
                    .position(|item| item == path)
                    .unwrap_or(usize::MAX),
            )
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    tree
}

struct FolderPreview {
    rows: Vec<Row>,
    hidden: Vec<TabId>,
    can_show_less: bool,
}

struct FolderHeader<'a> {
    path: &'a Path,
    collapsed: bool,
    hidden: usize,
    activities: &'a [ThreadActivity],
    follows_row: bool,
}

fn folder_preview(
    rows: &[Row],
    collapsed: bool,
    show_all: bool,
    active: Option<TabId>,
    attention: &BTreeSet<TabId>,
) -> FolderPreview {
    let limit = if collapsed { 0 } else { FOLDER_PREVIEW };
    let mut seen = 0;
    let mut hidden = Vec::new();
    let mut can_show_less = false;
    let mut visible = Vec::new();
    for &row in rows {
        match row {
            Row::Group(_) if !collapsed => visible.push(row),
            Row::Group(_) => {}
            Row::Tab { id, group } => {
                let overflow =
                    seen >= limit && Some(id) != active && (collapsed || !attention.contains(&id));
                seen += 1;
                if overflow && (collapsed || !show_all) {
                    hidden.push(id);
                } else {
                    can_show_less |= overflow;
                    if let Some(group) = group
                        && !visible.contains(&Row::Group(group))
                    {
                        visible.push(Row::Group(group));
                    }
                    visible.push(row);
                }
            }
        }
    }
    FolderPreview {
        rows: visible,
        hidden,
        can_show_less,
    }
}

/// Payload while a thread row is being dragged.
#[derive(Clone)]
pub(crate) struct DraggedThread {
    pub(crate) id: TabId,
    label: SharedString,
}

/// Payload while a group header is being dragged.
#[derive(Clone)]
struct DraggedGroup {
    id: GroupId,
    label: SharedString,
}

/// What is being dragged over a sidebar row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowDrag {
    Thread(TabId),
    Group(GroupId),
}

/// The sidebar row a drag is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropTarget {
    Thread(TabId),
    Group(GroupId),
}

/// Where on a row a drag would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DropZone {
    Before,
    After,
    /// Into the group, or into one group with the thread.
    Combine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SidebarDrop {
    target: DropTarget,
    zone: DropZone,
}

fn accent_color(color: Option<TabColor>, theme: &Theme) -> Option<Hsla> {
    color.map(|color| theme::to_hsla(theme.terminal.ansi[color.ansi_index()]))
}

fn project_initials(name: &str) -> String {
    let mut words = name.unicode_words();
    let Some(word) = words.next() else {
        return "PR".into();
    };
    let mut glyphs = word.graphemes(true);
    let first = glyphs.next().unwrap_or("P");
    if first.starts_with(|ch| matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}')) {
        return first.to_string();
    }
    let second = glyphs
        .clone()
        .find(|glyph| glyph.starts_with(char::is_numeric))
        .or_else(|| {
            words
                .next_back()
                .and_then(|last| last.graphemes(true).next())
        })
        .or_else(|| glyphs.next_back())
        .unwrap_or(first);
    [first, second]
        .into_iter()
        .map(|glyph| {
            let upper = glyph.to_uppercase();
            upper.graphemes(true).next().unwrap_or(glyph).to_string()
        })
        .collect()
}

pub(crate) fn project_monogram(name: &str, theme: &Theme) -> gpui::Div {
    // Each project keeps the same hue in both appearances.
    let colors = [
        (0x4b5563, 0x9ca3af),
        (0xdc2626, 0xf87171),
        (0xea580c, 0xfb923c),
        (0xd97706, 0xfbbf24),
        (0xca8a04, 0xfacc15),
        (0x65a30d, 0xa3e635),
        (0x16a34a, 0x4ade80),
        (0x059669, 0x34d399),
        (0x0d9488, 0x2dd4bf),
        (0x0891b2, 0x22d3ee),
        (0x0284c7, 0x38bdf8),
        (0x2563eb, 0x60a5fa),
        (0x4f46e5, 0x818cf8),
        (0x7c3aed, 0xa78bfa),
        (0x9333ea, 0xc084fc),
        (0xc026d3, 0xe879f9),
        (0xdb2777, 0xf472b6),
        (0xe11d48, 0xfb7185),
    ];
    let index = name
        .trim()
        .to_lowercase()
        .chars()
        .fold(0, |index, ch| (index * 31 + ch as usize) % colors.len());
    let (light, dark) = colors[index];
    let color: Hsla = gpui::rgb(match theme.appearance {
        theme::Appearance::Light => light,
        theme::Appearance::Dark => dark,
    })
    .into();
    div()
        .flex()
        .flex_none()
        .size(px(16.))
        .items_center()
        .justify_center()
        .rounded(theme::sizes::RADIUS_SM)
        .bg(color.opacity(0.14))
        .text_color(color)
        .font_family(theme::FONT_FAMILY)
        .font_weight(gpui::FontWeight::BOLD)
        .text_size(crate::theme::LabelSize::XSmall.rems())
        .child(project_initials(name))
}

impl Workspace {
    pub(crate) fn sidebar_thread_focus(&self, id: TabId) -> Option<&FocusHandle> {
        self.sidebar_navigation.handles.get(&id)
    }

    fn sidebar_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let navigation = &self.sidebar_navigation;
        let row = navigation
            .rows
            .iter()
            .position(|(id, _)| navigation.handles[id].is_focused(window));
        if key == "f10"
            && event.keystroke.modifiers.shift
            && !event.is_held
            && let Some(index) = row
        {
            let (id, child_index) = navigation.rows[index];
            if let Some(bounds) = self.sidebar_scroll.bounds_for_item(child_index) {
                let focus = navigation.handles[&id].clone();
                self.open_context_menu_from(
                    MenuKind::Thread(id),
                    point(bounds.left() + px(12.), bounds.bottom()),
                    focus,
                    cx,
                );
                window.focus(&self.sidebar_navigation.menu, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if event.keystroke.modifiers.modified() {
            return;
        }
        let from_filter = self.thread_search.focus_handle(cx).is_focused(window);
        if row.is_some() && key == "escape" && !event.is_held {
            window.focus(&self.thread_search.focus_handle(cx), cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let Some(last) = navigation.rows.len().checked_sub(1) else {
            return;
        };
        let next = match (key, row, from_filter) {
            ("down", None, true) => 0,
            ("up", None, true) => last,
            ("down", Some(index), _) => (index + 1).min(last),
            ("up", Some(index), _) => index.saturating_sub(1),
            ("home", Some(_), _) => 0,
            ("end", Some(_), _) => last,
            _ => return,
        };
        let (id, child_index) = navigation.rows[next];
        self.sidebar_scroll.scroll_to_item(child_index);
        window.focus(&navigation.handles[&id], cx);
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Rows currently shown, after applying the search query.
    pub(crate) fn visible_rows(&self, cx: &gpui::App) -> Vec<Row> {
        let query = self.thread_search.read(cx).text().to_string();
        let mut rows = filter_rows(&self.layout, &query, |id| {
            self.threads
                .get(&id)
                .map(|thread| {
                    let state = thread.read(cx);
                    let branch = state
                        .state
                        .worktree
                        .as_ref()
                        .map(|worktree| worktree.branch.as_str());
                    let folder = (!state.state.chat)
                        .then(|| project_name(&self.project_folder(&state.project)));
                    [
                        Some(self.thread_title(thread, cx).as_str()),
                        Some(place_name(state).as_str()),
                        folder.as_deref(),
                        branch,
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ")
                })
                .unwrap_or_default()
        });
        if !self.sidebar_project_scope.is_empty() {
            let in_scope = |id: &TabId| {
                self.threads.get(id).is_some_and(|thread| {
                    let thread = thread.read(cx);
                    if thread.state.chat {
                        return false;
                    }
                    let project = self.project_folder(&thread.project);
                    self.sidebar_project_scope
                        .iter()
                        .any(|scope| self.project_folder(scope) == project)
                })
            };
            rows.retain(|row| match row {
                Row::Tab { id, .. } => in_scope(id),
                Row::Group(id) => self
                    .layout
                    .group(*id)
                    .is_some_and(|group| group.tabs().iter().any(in_scope)),
            });
        }
        let searching = !query.trim().is_empty();
        rows.retain(|row| match row {
            Row::Tab { id, .. } => self.show_in_sidebar(*id, cx),
            Row::Group(id) => {
                !searching
                    && self.layout.group(*id).is_some_and(|group| {
                        group.tabs().iter().any(|id| self.show_in_sidebar(*id, cx))
                    })
            }
        });
        rows
    }

    pub(crate) fn render_sidebar(
        &mut self,
        width: Pixels,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.resolve_sidebar_folders();
        // A drag that ended elsewhere leaves no marker behind.
        if !cx.has_active_drag() {
            self.sidebar_drop = None;
        }
        let searching = !self.thread_search.read(cx).text().trim().is_empty();
        let selected = self.sidebar_selection(cx);
        let tracks_branches = SettingsStore::get(cx).sidebar_multiline_folder_rows;
        if tracks_branches {
            let paths = self
                .threads
                .values()
                .map(|thread| thread.read(cx))
                .filter(|thread| !thread.state.chat)
                .map(Thread::cwd)
                .collect();
            SidebarBranches::refresh(paths, cx);
        }
        self.sidebar_navigation
            .handles
            .retain(|id, _| self.threads.contains_key(id));
        for id in self.threads.keys().copied() {
            self.sidebar_navigation
                .handles
                .entry(id)
                .or_insert_with(|| cx.focus_handle());
        }
        let mut rows = SidebarRows::default();
        let mut settled = Vec::new();
        if searching {
            for row in self.visible_rows(cx) {
                if let Row::Tab { id, .. } = row {
                    rows.push_thread(
                        id,
                        self.render_thread_row(id, None, ThreadRow::Search, selected, theme, cx),
                    );
                }
            }
        } else {
            let projects: HashMap<_, _> = self
                .threads
                .iter()
                .filter(|(id, _)| self.show_in_sidebar(**id, cx))
                .map(|(id, thread)| {
                    let thread = thread.read(cx);
                    let folder = (!thread.state.chat).then(|| self.project_folder(&thread.project));
                    (*id, folder)
                })
                .collect();
            let mut project_order = self.folder_list(&self.recent_projects);
            if SettingsStore::get(cx).project_order == ProjectOrder::Alphabetical {
                project_order.sort_by_cached_key(|path| project_name(path).to_lowercase());
            }
            let tree = project_tree(
                &self.layout,
                &projects,
                &self.sidebar_project_scope,
                &project_order,
                &self.pinned_projects,
                SettingsStore::get(cx).sidebar_project_folders,
            );
            if !tree.pinned.is_empty() {
                rows.elements.push(
                    div()
                        .id("sidebar-pinned-heading")
                        .debug_selector(|| "sidebar-pinned-heading".into())
                        .role(gpui::Role::Heading)
                        .flex()
                        .items_center()
                        .gap(theme.spacing(crate::theme::DynamicSpacing::Base06))
                        .px(theme.spacing(crate::theme::DynamicSpacing::Base12))
                        .py(theme.spacing(crate::theme::DynamicSpacing::Base06))
                        .text_size(crate::theme::LabelSize::Small.rems())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(icon(
                            "pin",
                            theme::IconSize::XSmall.rems(),
                            theme.text_muted,
                        ))
                        .child("Pinned")
                        .into_any_element(),
                );
                self.append_tree_rows(
                    tree.pinned,
                    ThreadRow::Default,
                    selected,
                    &mut rows,
                    theme,
                    cx,
                );
            }
            self.append_tree_rows(
                tree.loose,
                ThreadRow::Default,
                selected,
                &mut rows,
                theme,
                cx,
            );
            let mut activities = HashMap::<_, Vec<ThreadActivity>>::new();
            let mut attention = BTreeSet::new();
            for (id, project) in &projects {
                let thread = &self.threads[id];
                let Some(activity) = ThreadActivity::for_thread(
                    thread.read(cx),
                    self.unread.contains(&thread.entity_id()),
                ) else {
                    continue;
                };
                if activity.stays_visible() {
                    attention.insert(*id);
                }
                if let Some(project) = project {
                    activities.entry(project).or_default().push(activity);
                }
            }
            for (project, children) in tree.folders {
                let collapsed = self.collapsed_projects.contains(&project);
                let preview = folder_preview(
                    &children,
                    collapsed,
                    self.show_all_projects.contains(&project),
                    selected,
                    &attention,
                );
                rows.elements.push(
                    self.render_folder_header(
                        FolderHeader {
                            path: &project,
                            collapsed,
                            hidden: preview.hidden.len(),
                            activities: activities
                                .get(&project)
                                .map(Vec::as_slice)
                                .unwrap_or_default(),
                            follows_row: !rows.elements.is_empty(),
                        },
                        theme,
                        cx,
                    ),
                );
                self.append_tree_rows(
                    preview.rows,
                    ThreadRow::Folder,
                    selected,
                    &mut rows,
                    theme,
                    cx,
                );
                if !collapsed && (!preview.hidden.is_empty() || preview.can_show_less) {
                    rows.elements.push(self.render_folder_reveal(
                        &project,
                        preview.hidden.len(),
                        theme,
                        cx,
                    ));
                }
            }
            settled = tree.settled;
        }
        let hover = theme.control_hover();
        let active = theme.control_active();
        let control_fill = theme.control_fill();
        let control_border = theme.control_border();
        let accent = theme.text_accent;
        let scoped = !self.sidebar_project_scope.is_empty();
        let empty = rows.elements.is_empty() && settled.is_empty();
        if !searching && self.settled_expanded {
            // The drop target and settled header precede the settled rows in the scroll view.
            let first = rows.elements.len() + 2;
            rows.threads.extend(
                settled
                    .iter()
                    .enumerate()
                    .map(|(index, id)| (*id, first + index)),
            );
        }
        self.sidebar_navigation.rows = rows.threads;
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .w(width)
            .h_full()
            .bg(theme.panel_background)
            .on_key_down(cx.listener(Self::sidebar_key_down))
            .child(
                SidebarChromeHeader {
                    width,
                    workspace: self,
                    searching,
                }
                .render(theme, window, cx),
            )
            .when(empty, |sidebar| {
                let no_projects = self.recent_projects.is_empty()
                    && self
                        .threads
                        .values()
                        .all(|thread| thread.read(cx).state.chat);
                let label = if searching {
                    "No threads found".to_string()
                } else if self.sidebar_project_scope.len() == 1 {
                    format!(
                        "No threads in {} yet",
                        project_name(&self.sidebar_project_scope[0])
                    )
                } else if scoped {
                    "No threads in these projects yet".to_string()
                } else if no_projects {
                    "No projects yet".to_string()
                } else {
                    "No threads yet".to_string()
                };
                sidebar.child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_col()
                        .items_center()
                        .gap(theme.spacing(crate::theme::DynamicSpacing::Base08))
                        .px(theme.spacing(crate::theme::DynamicSpacing::Base08))
                        .py(theme.spacing(crate::theme::DynamicSpacing::Base24))
                        .text_center()
                        .text_size(theme::LabelSize::Small.rems())
                        .text_color(theme.text_muted)
                        .child(label)
                        .when(!searching && (no_projects || scoped), |empty| {
                            empty.child(
                                div()
                                    .id("sidebar-empty-action")
                                    .flex()
                                    .items_center()
                                    .gap(theme.spacing(crate::theme::DynamicSpacing::Base06))
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(control_border)
                                    .bg(control_fill)
                                    .rounded(theme::sizes::RADIUS_MD)
                                    .px(theme.spacing(crate::theme::DynamicSpacing::Base08))
                                    .py(theme.spacing(crate::theme::DynamicSpacing::Base04))
                                    .text_size(crate::theme::LabelSize::Small.rems())
                                    .text_color(theme.text)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .hover(move |style| style.bg(hover))
                                    .active(move |style| style.bg(active))
                                    .when(!scoped, |action| {
                                        action.child(icon(
                                            "plus",
                                            crate::theme::IconSize::XSmall.rems(),
                                            theme.text_muted,
                                        ))
                                    })
                                    .child(if scoped {
                                        "Show all projects"
                                    } else {
                                        "Add project"
                                    })
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            if scoped {
                                                this.sidebar_project_scope.clear();
                                                this.state_changed(cx);
                                            } else {
                                                this.add_project(&AddProject, window, cx);
                                            }
                                        },
                                    )),
                            )
                        }),
                )
            })
            .child(
                div()
                    .id("sidebar-threads")
                    .debug_selector(|| "sidebar-threads".into())
                    .on_scroll(cx.listener(Workspace::swipe_history))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.sidebar_scroll)
                    .pt(theme.spacing(ROW_GUTTER))
                    .children(rows.elements)
                    // The space below the last row: dropping here moves to the end.
                    .child(
                        div()
                            .id("sidebar-threads-end")
                            .flex_1()
                            .min_h(theme.spacing(ROW_GUTTER))
                            .mx(theme.spacing(ROW_GUTTER))
                            .border_t_2()
                            .border_color(gpui::transparent_black())
                            .drag_over::<DraggedThread>(move |style, _, _, _| {
                                style.border_color(accent)
                            })
                            .drag_over::<DraggedGroup>(move |style, _, _, _| {
                                style.border_color(accent)
                            })
                            .on_drop(cx.listener(|this, dragged: &DraggedThread, _, cx| {
                                this.layout
                                    .update_style(dragged.id, |style| style.settled = false);
                                this.layout.move_tab(dragged.id, TabDestination::End);
                                this.state_changed(cx);
                            }))
                            .on_drop(cx.listener(|this, dragged: &DraggedGroup, _, cx| {
                                this.layout.move_group(dragged.id, None);
                                this.state_changed(cx);
                            })),
                    )
                    .when(!searching, |list| {
                        list.child(self.render_settled_header(settled.len(), theme, cx))
                            .when(self.settled_expanded, |list| {
                                list.children(settled.into_iter().map(|id| {
                                    self.render_thread_row(
                                        id,
                                        None,
                                        ThreadRow::Slim,
                                        selected,
                                        theme,
                                        cx,
                                    )
                                }))
                            })
                    }),
            )
            .child(
                SidebarChromeFooter {
                    width,
                    palette_focus: self.sidebar_navigation.command_palette.clone(),
                    settings_open: self.settings_open(),
                }
                .render(theme, window, cx),
            )
    }

    /// The marker to draw on `target`, while a drag is over it.
    fn drop_zone(&self, target: DropTarget, cx: &gpui::App) -> Option<DropZone> {
        self.sidebar_drop
            .filter(|drop| drop.target == target && cx.has_active_drag())
            .map(|drop| drop.zone)
    }

    fn track_drop<T: 'static>(
        &mut self,
        target: DropTarget,
        drag: RowDrag,
        event: &DragMoveEvent<T>,
        cx: &mut Context<Self>,
    ) {
        let bounds = event.bounds;
        let position = event.event.position;
        let next = if bounds.contains(&position) {
            let fraction = (position.y - bounds.top()) / bounds.size.height;
            self.drop_zone_for(target, drag, fraction)
                .map(|zone| SidebarDrop { target, zone })
        } else if self.sidebar_drop.is_some_and(|drop| drop.target == target) {
            None
        } else {
            return;
        };
        if next != self.sidebar_drop {
            self.sidebar_drop = next;
            cx.notify();
        }
    }

    /// Where a drag at `fraction` of a row's height would land, if anywhere.
    fn drop_zone_for(&self, target: DropTarget, drag: RowDrag, fraction: f32) -> Option<DropZone> {
        match (target, drag) {
            (DropTarget::Thread(target), RowDrag::Thread(dragged)) => {
                (target != dragged).then(|| row_zone(fraction))
            }
            // Groups only live at the top level.
            (DropTarget::Thread(target), RowDrag::Group(_)) => self
                .layout
                .group_of(target)
                .is_none()
                .then_some(if fraction < 0.5 {
                    DropZone::Before
                } else {
                    DropZone::After
                }),
            (DropTarget::Group(_), RowDrag::Thread(_)) => Some(DropZone::Combine),
            (DropTarget::Group(target), RowDrag::Group(dragged)) => {
                (target != dragged).then_some(DropZone::Before)
            }
        }
    }

    fn drop_on(
        &mut self,
        target: DropTarget,
        drag: RowDrag,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let Some(zone) = self
            .sidebar_drop
            .take()
            .filter(|drop| drop.target == target)
            .map(|drop| drop.zone)
        else {
            cx.notify();
            return;
        };
        if let RowDrag::Thread(dragged) = drag {
            let settled =
                matches!(target, DropTarget::Thread(target) if self.layout.style(target).settled);
            self.layout.update_style(dragged, |style| {
                style.settled = settled;
                if settled {
                    style.pinned = false;
                }
            });
        }
        match (target, drag, zone) {
            (DropTarget::Thread(target), RowDrag::Thread(dragged), DropZone::Before) => self
                .layout
                .move_tab(dragged, TabDestination::Before(target)),
            (DropTarget::Thread(target), RowDrag::Thread(dragged), DropZone::After) => {
                self.layout.move_tab(dragged, TabDestination::After(target))
            }
            (DropTarget::Thread(target), RowDrag::Thread(dragged), DropZone::Combine) => {
                let was_grouped = self.layout.group_of(target).is_some();
                let name = self.next_group_name();
                if let Some(group) = self.layout.group_together(target, dragged, name)
                    && !was_grouped
                {
                    self.state_changed(cx);
                    self.start_rename(Target::Group(group), window, cx);
                    return;
                }
            }
            (DropTarget::Thread(target), RowDrag::Group(dragged), DropZone::Before) => {
                self.layout.move_group(dragged, Some(Entry::Tab(target)))
            }
            (DropTarget::Thread(target), RowDrag::Group(dragged), _) => {
                let entries = self.layout.entries();
                let next = entries
                    .iter()
                    .position(|entry| *entry == Entry::Tab(target))
                    .and_then(|index| entries.get(index + 1))
                    .copied();
                self.layout.move_group(dragged, next);
            }
            (DropTarget::Group(group), RowDrag::Thread(dragged), _) => self
                .layout
                .move_tab(dragged, TabDestination::IntoGroup(group)),
            (DropTarget::Group(group), RowDrag::Group(dragged), _) => {
                self.layout.move_group(dragged, Some(Entry::Group(group)))
            }
        }
        self.state_changed(cx);
    }
}

/// The top and bottom thirds of a row reorder; the middle groups.
fn row_zone(fraction: f32) -> DropZone {
    if fraction < 0.3 {
        DropZone::Before
    } else if fraction > 0.7 {
        DropZone::After
    } else {
        DropZone::Combine
    }
}

fn drop_indicator(zone: DropZone, accent: Hsla) -> impl IntoElement {
    let marker = div().absolute();
    match zone {
        DropZone::Before => marker.top(px(-1.)).left_0().right_0().h(px(2.)).bg(accent),
        DropZone::After => marker
            .bottom(px(-1.))
            .left_0()
            .right_0()
            .h(px(2.))
            .bg(accent),
        DropZone::Combine => marker
            .inset_0()
            .rounded(theme::sizes::RADIUS_MD)
            .bg(accent.opacity(0.12))
            .border_1()
            .border_color(accent.opacity(0.6)),
    }
}

/// The sidebar rows matching `query`. With no query this is the normal
/// layout; otherwise groups open up to show their matching threads, and a
/// group whose name matches shows all of its threads.
fn filter_rows(layout: &TabLayout, query: &str, text_of: impl Fn(TabId) -> String) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return layout.rows();
    }
    let matches = |id: TabId| text_of(id).to_lowercase().contains(&query);
    let mut rows = Vec::new();
    for entry in layout.entries() {
        match *entry {
            Entry::Tab(id) => {
                if matches(id) {
                    rows.push(Row::Tab { id, group: None });
                }
            }
            Entry::Group(group_id) => {
                let Some(group) = layout.group(group_id) else {
                    continue;
                };
                let name_matches = group.name.to_lowercase().contains(&query);
                let tabs: Vec<TabId> = group
                    .tabs()
                    .iter()
                    .copied()
                    .filter(|id| name_matches || matches(*id))
                    .collect();
                if !tabs.is_empty() {
                    rows.push(Row::Group(group_id));
                    rows.extend(tabs.into_iter().map(|id| Row::Tab {
                        id,
                        group: Some(group_id),
                    }));
                }
            }
        }
    }
    rows
}

/// How long ago a millisecond timestamp was, in the fewest characters.
pub(crate) fn relative_age(timestamp: u64) -> String {
    let seconds = now_ms().saturating_sub(timestamp) / 1000;
    match seconds {
        0..60 => "now".to_string(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86_400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::TabStyle;

    fn named_layout(names: &[&str]) -> (TabLayout, Vec<TabId>) {
        let mut layout = TabLayout::default();
        let ids: Vec<TabId> = (0..names.len() as u64).map(TabId::new).collect();
        for (id, name) in ids.iter().zip(names) {
            let style = TabStyle {
                name: Some(name.to_string()),
                ..Default::default()
            };
            layout.add_tab(*id, style, None);
        }
        (layout, ids)
    }

    fn text_of(layout: &TabLayout) -> impl Fn(TabId) -> String + '_ {
        |id| layout.style(id).name.unwrap_or_default()
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn sidebar_keyboard_follows_visible_thread_order_and_restores_menu_focus() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let mut pinned = crate::store::ThreadState::new("Pinned thread", None);
        let mut unread = crate::store::ThreadState::new("Unread thread", None);
        let mut running = crate::store::ThreadState::new("Running thread", None);
        pinned.chat = true;
        unread.chat = true;
        running.chat = true;
        unread.unread = true;
        let saved = crate::store::AppState {
            active_thread: Some(pinned.key.clone()),
            sidebar_open: true,
            entries: [(running, false), (unread, false), (pinned, true)]
                .into_iter()
                .map(|(state, pinned)| {
                    crate::store::EntryState::Thread(crate::store::SavedThread {
                        project: directory.path().into(),
                        state,
                        style: TabStyle {
                            pinned,
                            ..Default::default()
                        },
                    })
                })
                .collect(),
            ..Default::default()
        };
        crate::store::save(&store, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(store, cx);
            crate::bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let (owner, cx) = app.add_window_view(Workspace::new);
        owner.update_in(cx, |workspace, _, cx| {
            workspace.sidebar_width = px(360.);
            workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.title == "Running thread")
                .unwrap()
                .update(cx, |thread, _| thread.status = ThreadStatus::Running);
            cx.notify();
        });
        for width in [1100., 810.] {
            cx.simulate_resize(gpui::size(px(width), px(650.)));
            cx.run_until_parked();
            let footer = cx.debug_bounds("sidebar-footer").unwrap();
            let commands = cx.debug_bounds("sidebar-command-palette").unwrap();
            assert!(commands.left() >= footer.left() && commands.right() <= footer.right());
            assert!(cx.debug_bounds("sidebar-pinned-heading").is_some());
            assert!(cx.debug_bounds("sidebar-unread-dot").is_some());
            assert!(cx.debug_bounds("sidebar-running-thread").is_some());
        }
        let title_with_focus = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let workspace = owner.read(cx);
                workspace
                    .sidebar_navigation
                    .rows
                    .iter()
                    .find(|(id, _)| workspace.sidebar_navigation.handles[id].is_focused(window))
                    .map(|(id, _)| workspace.threads[id].read(cx).state.title.clone())
            })
        };
        cx.simulate_keystrokes("cmd-shift-f down");
        assert_eq!(title_with_focus(cx).as_deref(), Some("Pinned thread"));
        cx.simulate_keystrokes("end");
        assert_eq!(title_with_focus(cx).as_deref(), Some("Unread thread"));
        cx.simulate_keystrokes("shift-f10");
        assert!(cx.update(|window, cx| owner.read(cx).sidebar_navigation.menu.is_focused(window)));
        cx.simulate_keystrokes("down");
        assert!(cx.update(|window, cx| {
            let focus = &owner.read(cx).sidebar_navigation.menu;
            !focus.is_focused(window) && focus.contains_focused(window, cx)
        }));
        cx.simulate_keystrokes("escape");
        assert_eq!(title_with_focus(cx).as_deref(), Some("Unread thread"));
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("sidebar-unread-dot").is_none());
        assert_eq!(
            owner.read_with(cx, |workspace, cx| {
                workspace
                    .active
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .state
                    .title
                    .clone()
            }),
            "Unread thread"
        );

        let commands = cx.debug_bounds("sidebar-command-palette").unwrap();
        cx.simulate_click(commands.center(), gpui::Modifiers::default());
        assert!(!cx.update(|window, cx| owner
            .read(cx)
            .sidebar_navigation
            .command_palette
            .is_focused(window)));
        cx.simulate_keystrokes("escape");
        assert!(cx.update(|window, cx| owner
            .read(cx)
            .sidebar_navigation
            .command_palette
            .is_focused(window)));
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn mark_unread_in_thread_menu_survives_reload_until_opened() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let first = crate::store::ThreadState::new("First", None);
        let second = crate::store::ThreadState::new("Second", None);
        let mut saved = crate::store::AppState {
            active_thread: Some(first.key.clone()),
            ..Default::default()
        };
        for state in [&first, &second] {
            saved.entries.push(crate::store::EntryState::Thread(
                crate::store::SavedThread {
                    project: directory.path().into(),
                    state: state.clone(),
                    style: TabStyle::default(),
                },
            ));
        }
        crate::store::save(&store, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(store, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        workspace.update_in(cx, |workspace, _, cx| {
            let thread = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == second.key)
                .unwrap()
                .clone();
            workspace.open_context_menu(
                MenuKind::Thread(crate::workspace::tab_id(&thread)),
                point(px(200.), px(100.)),
                cx,
            );
        });
        cx.run_until_parked();
        let item = cx.debug_bounds("menu-mark-unread").unwrap();
        cx.simulate_click(item.center(), gpui::Modifiers::default());
        workspace.update_in(cx, |workspace, _, cx| workspace.save_state(cx));
        let (reopened, cx) = app.add_window_view(Workspace::new);
        reopened.update_in(cx, |workspace, window, cx| {
            let thread = workspace
                .threads
                .values()
                .find(|thread| thread.read(cx).state.key == second.key)
                .unwrap()
                .clone();
            assert!(thread.read(cx).state.unread);
            assert!(workspace.unread.contains(&thread.entity_id()));
            workspace.activate(thread.clone(), window, cx);
            assert!(!thread.read(cx).state.unread);
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn project_threads_restore_under_one_folder_and_collapse_together() {
        let directory = tempfile::tempdir().unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut saved = crate::store::AppState {
            sidebar_open: true,
            ..Default::default()
        };
        for title in ["First chat", "Second chat"] {
            let state = crate::store::ThreadState::new(title, None);
            saved.active_thread = Some(state.key.clone());
            saved.entries.push(crate::store::EntryState::Thread(
                crate::store::SavedThread {
                    project: project.clone(),
                    state,
                    style: TabStyle::default(),
                },
            ));
        }
        crate::store::save(&store, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(store, cx);
            crate::bind_keys(cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.run_until_parked();
        let header = cx.debug_bounds("sidebar-project-folder").unwrap();
        let child = cx.debug_bounds("sidebar-folder-row").unwrap();
        assert!(cx.debug_bounds("sidebar-filter-shortcut").is_some());
        assert_eq!(child.left(), header.left());
        assert_eq!(child.right(), header.right());
        assert!(child.top() >= header.bottom());
        workspace.read_with(cx, |workspace, _| {
            assert_eq!(workspace.recent_projects, std::slice::from_ref(&project));
            assert_eq!(workspace.threads.len(), 2);
        });
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, _| {
            assert!(workspace.collapsed_projects.contains(&project))
        });
        assert!(
            cx.debug_bounds("sidebar-folder-row").is_some(),
            "The active thread stays visible in a collapsed folder"
        );
        cx.simulate_click(header.center(), gpui::Modifiers::default());
        workspace.read_with(cx, |workspace, _| {
            assert!(!workspace.collapsed_projects.contains(&project))
        });

        let options = cx.debug_bounds("sidebar-project-options").unwrap();
        cx.simulate_click(options.center(), gpui::Modifiers::default());
        workspace.read_with(cx, |workspace, _| {
            assert!(matches!(
                workspace.context_menu.as_ref().map(|menu| &menu.kind),
                Some(MenuKind::ProjectFolder(open)) if open == &project
            ));
        });

        cx.simulate_keystrokes("cmd-shift-f");
        assert!(workspace.read_with(cx, |workspace, _| workspace.context_menu.is_none()));
        assert!(cx.debug_bounds("sidebar-filter-shortcut").is_none());
        cx.simulate_keystrokes("f i r s t");
        assert!(workspace.read_with(cx, |workspace, cx| {
            workspace.thread_search.read(cx).text() == "first"
                && workspace.visible_rows(cx).len() == 1
        }));
        let clear = cx.debug_bounds("clear-sidebar-search").unwrap();
        cx.simulate_click(clear.center(), gpui::Modifiers::default());
        assert!(workspace.read_with(cx, |workspace, cx| workspace
            .thread_search
            .read(cx)
            .text()
            .is_empty()));
        let row = cx.debug_bounds("sidebar-folder-row").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
        cx.update(|window, app| window.simulate_next_frame(app));
        let rename = cx.debug_bounds("sidebar-thread-rename").unwrap();
        cx.simulate_click(rename.center(), gpui::Modifiers::default());
        assert!(workspace.read_with(cx, |workspace, _| {
            matches!(
                workspace.renaming.as_ref().map(|edit| edit.target),
                Some(Target::Thread(_))
            )
        }));

        cx.simulate_keystrokes("escape cmd-b cmd-shift-f");
        assert!(workspace.read_with(cx, |workspace, _| workspace.sidebar_open));

        cx.simulate_mouse_move(header.center(), None, gpui::Modifiers::default());
        cx.update(|window, app| window.simulate_next_frame(app));
        let add = cx.debug_bounds("sidebar-project-new-thread").unwrap();
        cx.simulate_click(add.center(), gpui::Modifiers::default());
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.threads.len(), 3);
            assert_eq!(workspace.active.as_ref().unwrap().read(cx).project, project);
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn sidebar_keeps_compact_rows_and_can_show_two_lines_in_folders() {
        let directory = tempfile::tempdir().unwrap();
        let repository = git2::Repository::init(directory.path()).unwrap();
        let tree_id = repository.index().unwrap().write_tree().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let author = git2::Signature::now("Micro", "micro@example.com").unwrap();
        repository.set_head("refs/heads/feature/sidebar").unwrap();
        repository
            .commit(Some("HEAD"), &author, &author, "Initial", &tree, &[])
            .unwrap();
        let store = micro_session::SessionStore::new(directory.path().join("sessions"));
        let thread = crate::store::ThreadState::new("Review the checkout behavior and the placement of the thread actions when the title is long", None);
        let saved = crate::store::AppState {
            sidebar_open: true,
            active_thread: Some(thread.key.clone()),
            entries: vec![crate::store::EntryState::Thread(
                crate::store::SavedThread {
                    project: directory.path().into(),
                    state: thread,
                    style: TabStyle::default(),
                },
            )],
            ..Default::default()
        };
        crate::store::save(&store, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            SettingsStore::update(cx, |settings| settings.sidebar_project_folders = false);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(store, cx);
        });
        let (_, cx) = app.add_window_view(Workspace::new);
        cx.run_until_parked();
        let list = cx.debug_bounds("sidebar-threads").unwrap();
        let row = cx.debug_bounds("sidebar-thread-row").unwrap();
        let top = row.top() - list.top();
        assert!(top > px(0.));
        assert!((top - (row.left() - list.left())).abs() <= px(1.));
        assert!((top - (list.right() - row.right())).abs() <= px(1.));
        let rem = cx.update(|window, _| window.rem_size());
        assert_eq!(
            cx.debug_bounds("sidebar-thread-row").unwrap().size.height,
            rem * 2.
        );
        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| settings.sidebar_project_folders = true)
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("sidebar-folder-row").unwrap().size.height,
            rem * 2.
        );
        assert!(cx.debug_bounds("sidebar-thread-row").is_none());
        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| settings.sidebar_multiline_folder_rows = true)
        });
        cx.run_until_parked();
        assert_eq!(
            cx.debug_bounds("sidebar-folder-row").unwrap().size.height,
            rem * 3.
        );
        assert!(cx.debug_bounds("sidebar-thread-metadata").is_some());
        assert!(cx.debug_bounds("sidebar-thread-branch").is_some());
        let idle_title = cx.debug_bounds("sidebar-thread-title").unwrap();
        assert!(cx.debug_bounds("sidebar-thread-actions").is_none());

        let row = cx.debug_bounds("sidebar-folder-row").unwrap();
        cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
        cx.update(|window, app| window.simulate_next_frame(app));
        let hovered_title = cx.debug_bounds("sidebar-thread-title").unwrap();
        let actions = cx.debug_bounds("sidebar-thread-actions").unwrap();
        assert!(hovered_title.right() <= actions.left());
        assert!(hovered_title.size.width < idle_title.size.width);

        let outside = cx.debug_bounds("chat-header").unwrap().center();
        cx.simulate_mouse_move(outside, None, gpui::Modifiers::default());
        cx.update(|window, app| window.simulate_next_frame(app));
        assert!(cx.debug_bounds("sidebar-thread-actions").is_none());
        assert_eq!(cx.debug_bounds("sidebar-thread-title").unwrap(), idle_title);

        cx.update(|_, cx| {
            SettingsStore::update(cx, |settings| settings.sidebar_project_folders = false)
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("sidebar-folder-row").is_none());
        assert_eq!(
            cx.debug_bounds("sidebar-thread-row").unwrap().size.height,
            rem * 2.
        );
    }

    #[test]
    fn pinning_group_members_preserves_order_and_unsettles_them() {
        let (mut layout, ids) = named_layout(&["a", "b", "c"]);
        let project = PathBuf::from("/work/repo");
        let projects = ids.iter().map(|id| (*id, Some(project.clone()))).collect();
        let group = layout.group_tab(ids[0], "Group".into());
        layout.move_tab(ids[1], TabDestination::IntoGroup(group));
        layout.move_tab(ids[2], TabDestination::IntoGroup(group));
        layout.update_style(ids[1], |style| style.settled = true);

        layout.update_style(ids[0], |style| style.pinned = true);
        let partial = project_tree(&layout, &projects, &[], &[], &BTreeSet::new(), true);
        assert!(partial.pinned.is_empty());
        assert_eq!(
            partial.folders[0]
                .1
                .iter()
                .filter(|row| **row == Row::Group(group))
                .count(),
            1
        );

        layout.set_group_pinned(group, true);
        assert_eq!(layout.group(group).unwrap().tabs(), ids.as_slice());
        assert!(ids
            .iter()
            .all(|id| layout.style(*id).pinned && !layout.style(*id).settled));
        let pinned = project_tree(&layout, &projects, &[], &[], &BTreeSet::new(), true);
        assert_eq!(pinned.pinned[0], Row::Group(group));
        assert_eq!(pinned.pinned.len(), 4);
        assert!(pinned.loose.is_empty());
        assert!(pinned.folders.iter().all(|(_, rows)| rows.is_empty()));

        layout.set_group_pinned(group, false);
        assert_eq!(layout.group(group).unwrap().tabs(), ids.as_slice());
        assert!(ids.iter().all(|id| !layout.style(*id).pinned));
        let unpinned = project_tree(&layout, &projects, &[], &[], &BTreeSet::new(), true);
        assert!(unpinned.pinned.is_empty());
        assert_eq!(unpinned.folders[0].1[0], Row::Group(group));
    }

    #[test]
    fn folders_keep_named_groups_and_partition_pins_chats_and_settled_threads() {
        let (mut layout, ids) = named_layout(&["a", "b", "c", "d", "e", "f"]);
        let repo = PathBuf::from("/work/repo");
        let other = PathBuf::from("/work/other");
        let empty = PathBuf::from("/work/empty");
        let projects = HashMap::from([
            (ids[0], Some(repo.clone())),
            (ids[1], Some(repo.clone())),
            (ids[2], Some(other.clone())),
            (ids[3], Some(repo.clone())),
            (ids[4], None),
            (ids[5], Some(repo.clone())),
        ]);
        let group = layout.group_tab(ids[0], "Attempts".into());
        layout.move_tab(ids[1], TabDestination::IntoGroup(group));
        layout.update_style(ids[3], |style| style.pinned = true);
        layout.update_style(ids[5], |style| style.settled = true);
        let pins = BTreeSet::from([empty.clone()]);
        let order = [other.clone(), repo.clone()];
        let flat = project_tree(&layout, &projects, &[], &order, &pins, false);
        assert!(flat.folders.is_empty());
        assert_eq!(
            flat.pinned[0],
            Row::Tab {
                id: ids[3],
                group: None
            }
        );
        assert!(flat.loose.contains(&Row::Group(group)));
        assert_eq!(
            flat.loose
                .iter()
                .filter(|row| matches!(row, Row::Tab { .. }))
                .count(),
            4
        );
        assert_eq!(flat.settled, [ids[5]]);
        let tree = project_tree(&layout, &projects, &[], &order, &pins, true);
        assert_eq!(
            tree.loose,
            vec![Row::Tab {
                id: ids[4],
                group: None
            },]
        );
        assert_eq!(
            tree.pinned,
            vec![Row::Tab {
                id: ids[3],
                group: None
            }]
        );
        assert_eq!(tree.settled, [ids[5]]);
        assert_eq!(tree.folders[0], (empty, vec![]));
        assert_eq!(tree.folders[1].0, other);
        assert_eq!(
            tree.folders[2].1,
            vec![
                Row::Group(group),
                Row::Tab {
                    id: ids[0],
                    group: Some(group)
                },
                Row::Tab {
                    id: ids[1],
                    group: Some(group)
                },
            ]
        );
        let selected = project_tree(
            &layout,
            &projects,
            std::slice::from_ref(&repo),
            &order,
            &pins,
            true,
        );
        assert_eq!(selected.folders.len(), 1);
        assert_eq!(selected.folders[0].0, repo);
        assert_eq!(
            selected.pinned,
            vec![Row::Tab {
                id: ids[3],
                group: None
            }]
        );
        assert_eq!(selected.settled, [ids[5]]);
    }

    #[test]
    fn preview_keeps_the_open_thread_beyond_the_limit_and_while_collapsed() {
        let rows: Vec<_> = (0..9)
            .map(|id| Row::Tab {
                id: TabId::new(id),
                group: None,
            })
            .collect();
        let active = Some(TabId::new(8));
        let partial = folder_preview(&rows, false, false, active, &BTreeSet::new());
        assert_eq!(partial.rows, [&rows[..6], &rows[8..]].concat());
        assert_eq!(partial.hidden, [TabId::new(6), TabId::new(7)]);
        let closed = folder_preview(&rows, true, true, active, &BTreeSet::new());
        assert_eq!(closed.rows, rows[8..]);
        assert_eq!(closed.hidden.len(), 8);
        assert!(!closed.can_show_less);
        let expanded = folder_preview(&rows, false, true, active, &BTreeSet::new());
        assert!(expanded.hidden.is_empty());
        assert!(expanded.can_show_less);
        assert_eq!(expanded.rows, rows);
    }

    #[test]
    fn folder_preview_keeps_attention_visible_without_reordering_threads() {
        let tabs: Vec<_> = (0..10).map(TabId::new).collect();
        let rows: Vec<_> = tabs
            .iter()
            .map(|&id| Row::Tab { id, group: None })
            .collect();
        let attention = BTreeSet::from([tabs[7], tabs[8]]);
        let preview = folder_preview(&rows, false, false, None, &attention);
        assert_eq!(preview.rows, [&rows[..6], &rows[7..9]].concat());
        assert_eq!(preview.hidden, [tabs[6], tabs[9]]);
        let hidden = folder_preview(&rows, true, false, None, &attention);
        assert!(hidden.rows.is_empty());
    }

    #[test]
    fn thread_activity_distinguishes_running_failed_and_completed_threads() {
        let mut thread = Thread::new(
            PathBuf::from("/project"),
            crate::store::ThreadState::new("Thread", None),
        );
        assert_eq!(ThreadActivity::for_thread(&thread, false), None);
        thread.status = ThreadStatus::Running;
        assert!(ThreadActivity::for_thread(&thread, false) == Some(ThreadActivity::Running));
        thread.status = ThreadStatus::Failed("error".into());
        assert!(ThreadActivity::for_thread(&thread, true) == Some(ThreadActivity::Failed));
        thread.status = ThreadStatus::Idle;
        thread.transcript.entries.push(TranscriptEntry::Assistant {
            blocks: vec![crate::transcript::Block::Text("Project checked".into())],
            streaming: Default::default(),
        });
        assert!(ThreadActivity::for_thread(&thread, true) == Some(ThreadActivity::Unread));
        assert!(ThreadActivity::for_thread(&thread, false) == Some(ThreadActivity::Complete));
    }

    #[test]
    fn project_initials_follow_the_name_across_word_boundaries() {
        assert_eq!(project_initials("Micro"), "MO");
        assert_eq!(project_initials("T3 Code"), "T3");
        assert_eq!(project_initials("core-data-tools"), "CT");
        assert_eq!(project_initials("日本"), "日");
        assert_eq!(project_initials("  "), "PR");
    }

    #[test]
    fn ages_are_short() {
        let now = now_ms();
        assert_eq!(relative_age(now), "now");
        assert_eq!(relative_age(now - 5 * 60_000), "5m");
        assert_eq!(relative_age(now - 3 * 3_600_000), "3h");
        assert_eq!(relative_age(now - 2 * 86_400_000), "2d");
        assert_eq!(relative_age(now - 10 * 86_400_000), "10d");
    }

    #[test]
    fn row_zones_reorder_at_edges_and_group_in_the_middle() {
        assert_eq!(row_zone(0.1), DropZone::Before);
        assert_eq!(row_zone(0.9), DropZone::After);
        assert_eq!(row_zone(0.5), DropZone::Combine);
    }

    #[test]
    fn empty_query_returns_normal_rows() {
        let (layout, _) = named_layout(&["api", "web"]);
        assert_eq!(filter_rows(&layout, "  ", text_of(&layout)), layout.rows());
    }

    #[test]
    fn query_filters_case_insensitively() {
        let (layout, ids) = named_layout(&["API server", "web"]);
        assert_eq!(
            filter_rows(&layout, "api", text_of(&layout)),
            vec![Row::Tab {
                id: ids[0],
                group: None
            }]
        );
    }

    #[test]
    fn matches_inside_collapsed_groups_are_shown() {
        let (mut layout, ids) = named_layout(&["db", "logs"]);
        let group = layout.group_tab(ids[0], "Infra".into());
        layout.group_mut(group).unwrap().collapsed = true;
        assert_eq!(
            filter_rows(&layout, "db", text_of(&layout)),
            vec![
                Row::Group(group),
                Row::Tab {
                    id: ids[0],
                    group: Some(group)
                }
            ]
        );
    }

    #[test]
    fn matching_group_name_shows_all_its_threads() {
        let (mut layout, ids) = named_layout(&["one", "two", "three"]);
        let group = layout.group_tab(ids[0], "Infra".into());
        layout.move_tab(ids[1], TabDestination::IntoGroup(group));
        assert_eq!(
            filter_rows(&layout, "infra", text_of(&layout)),
            vec![
                Row::Group(group),
                Row::Tab {
                    id: ids[0],
                    group: Some(group)
                },
                Row::Tab {
                    id: ids[1],
                    group: Some(group)
                },
            ]
        );
    }
}
