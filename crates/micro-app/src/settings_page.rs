//! The settings page: harness's own settings, micro's agent settings, and
//! provider sign-ins, grouped into sections picked from a left column.
//! Every change applies immediately and is saved to its file.

mod about;
mod agent_terminal;
mod appearance;
mod archive;
mod automations_section;
mod browser;
mod controls;
mod device_sources;
mod devices;
mod integrations;
mod keybindings;
mod labs;
mod layout;
pub(super) mod maintenance;
mod model_control;
pub(crate) mod navigation;
mod oauth_flow;
mod preferences;
mod projects;
mod providers;
mod thread_defaults;
mod usage_page;
mod widgets;
use crate::components::UI_LABEL_LINE_HEIGHT;
use automations_section::AutomationForm;
use widgets::*;

use controls::SegmentedControl;
use keybindings::SHORTCUT_GROUPS;
use layout::{card, group_caption, SettingsGroup, SettingsRow, SettingsSection};
use model_control::{ModelTarget, SettingsModelControl};
use navigation::{search_settings, SearchResult, Section, SettingsSidebarNav, SECTION_GROUPS};

use std::{
    cell::Cell,
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui::{
    anchored, deferred, div, point, prelude::*, px, relative, rems, Anchor, AnchoredPositionMode,
    AnyElement, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    MouseButton, PathPromptOptions, Pixels, Rems, ScrollHandle, SharedString, Size, Stateful,
    Subscription, Task, Window,
};
use micro_auth::{AuthMethod, CredentialSource, ProviderStatus};
use micro_config::{CacheWarming, ProjectTrust};

use crate::{
    automations::{self, Automation, Automations, Day, Schedule, TimeOfDay, HOURS_RANGE},
    components::{
        button, icon, icon_button, input_frame as field_frame, menu_surface, outline_button,
        spinner, tooltip, Button, ContextMenu, IconButton, KeyBinding, ListHeader, ListItem,
        ListItemSpacing, MenuEntry, MenuItem, Switch,
    },
    composer::{Composer, ComposerEvent},
    engine::{self, ModelChoice},
    git,
    micro_settings::{self, MicroChange, MicroSettings},
    process_info::shorten_home,
    settings::{
        ChatWidth, NewThreadMode, ProjectOrder, SendShortcut, Settings, SettingsStore, UiDensity,
        DEFAULT_WORKTREE_PREFIX, FONT_SIZE_RANGE, LINE_HEIGHT_RANGE, TERMINAL_PADDING_RANGE,
        UI_FONT_SIZE_RANGE,
    },
    store::{self, now_ms},
    text_input::{TextInput, TextInputEvent},
    theme::{
        self,
        sizes::{RADIUS_LG, RADIUS_MD, RADIUS_SM},
        ActiveTheme, ActiveThemeExt, Appearance, ButtonSize, DynamicSpacing, IconSize, LabelSize,
        Theme, ThemeRegistry, ThemeSource,
    },
    usage::{self, Totals, UsageReport},
};

gpui::actions!(settings_page, [DismissSettings]);

const MODIFIER: &str = if cfg!(target_os = "macos") {
    "⌘"
} else {
    "Ctrl"
};
const NAV_WIDTH: Rems = rems(16.5);
const COMPACT_NAV_WIDTH: Rems = rems(3.5);
const COMPACT_NAV_BREAKPOINT: Pixels = px(768.);

const CONTENT_MAX_WIDTH: f32 = 896.;
const TEXT_FIELD_WIDTH: Rems = rems(13.75);
const DROPDOWN_WIDTH: Rems = rems(15.);
const DROPDOWN_MENU_MAX_HEIGHT: Rems = rems(20.);
/// Theme cards shown before "Show more"; Ghostty alone ships hundreds.
const THEME_PAGE_SIZE: usize = 24;
/// How often the provider list re-reads credentials while it is shown, so
/// a sign-in finished in the terminal appears on its own.
const PROVIDER_POLL_INTERVAL: Duration = Duration::from_secs(2);
const BUDGET_RANGE: (f32, f32) = (0., 500.);
const USAGE_CHART_HEIGHT: f32 = 146.;
const USAGE_TOKENS_COLUMN_WIDTH: Rems = rems(4.5);
const USAGE_COST_COLUMN_WIDTH: Rems = rems(4.5);
const TIME_FIELD_WIDTH: Rems = rems(4.5);
const PROMPT_FIELD_MIN_HEIGHT: Rems = rems(4.5);

/// What the page asks of the workspace around it.
pub enum SettingsPageEvent {
    OpenProjects,
    OpenArchive,
    ResumeSession(crate::session_picker::SavedSession),
    OpenChanges,
    /// Start a run of this automation now.
    RunAutomation(Automation),
}

/// Which themes the picker lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppearanceFilter {
    All,
    Dark,
    Light,
}

impl AppearanceFilter {
    fn matches(self, theme: &Theme) -> bool {
        match self {
            AppearanceFilter::All => true,
            AppearanceFilter::Dark => theme.appearance == Appearance::Dark,
            AppearanceFilter::Light => theme.appearance == Appearance::Light,
        }
    }
}

/// Data read off the UI thread.
enum Load<T> {
    Loading,
    Ready(T),
    Failed(String),
}

/// One choice in a dropdown menu.
struct DropdownItem {
    label: SharedString,
    /// Caption shown above this item when it differs from the previous one.
    group: Option<SharedString>,
    selected: bool,
}

struct SettingsDropdown {
    menu: Entity<ContextMenu>,
    trigger_focus: FocusHandle,
}

type Change<T> = Rc<dyn Fn(T, &mut SettingsPage, &mut Context<SettingsPage>)>;

pub struct SettingsPage {
    focus_handle: FocusHandle,
    section: Section,
    scroll: ScrollHandle,
    section_search: Entity<TextInput>,
    keybinding_search: Entity<TextInput>,
    keybinding_editor: Option<keybindings::ShortcutEditor>,
    keybinding_error: Option<String>,
    device_host_draft: Option<device_sources::DeviceHostDraft>,
    device_host_error: Option<String>,
    device_host_check: Option<device_sources::HostCheck>,
    device_host_check_task: Option<Task<()>>,
    device_host_menu: Option<String>,
    device_local_support: Option<micro_device::device::setup::LocalSupport>,
    device_local_probe: Option<Task<()>>,
    pub(super) workspace_project: Option<PathBuf>,
    integrations: Load<integrations::IntegrationSettings>,
    compact_search_open: bool,
    search_index: usize,
    search_scroll: ScrollHandle,
    nav_focus: Vec<(Section, FocusHandle, gpui::ScrollAnchor)>,
    nav_scroll: ScrollHandle,
    search_target: Option<(&'static str, gpui::ScrollAnchor, Cell<bool>)>,
    theme_picker_open: bool,
    appearance_advanced: bool,
    animation_preview_open: bool,
    animation_preview: Cell<crate::panel_motion::PanelMotion>,
    theme_editor: Option<appearance::ThemeEditor>,
    theme_error: Option<String>,
    theme_filter: AppearanceFilter,
    theme_search: Entity<TextInput>,
    theme_limit: usize,
    code_font: Entity<TextInput>,
    worktree_prefix: Entity<TextInput>,
    /// The dropdown whose menu is open.
    open_dropdown: Option<&'static str>,
    choice_menu: Option<SettingsDropdown>,
    model_control: SettingsModelControl,
    /// The switch flipped last, which animates its knob.
    toggled: Option<SharedString>,
    diagnostics: maintenance::Diagnostics,
    micro: Load<MicroSettings>,
    micro_write: Option<Task<()>>,
    models: Load<engine::AvailableModels>,
    models_task: Option<Task<()>>,
    providers: Load<Vec<ProviderStatus>>,
    show_all_providers: bool,
    selected_provider: Option<String>,
    provider_name_input: Entity<TextInput>,
    provider_model_filter: Entity<TextInput>,
    provider_favorites: Vec<crate::model_picker::FavoriteModel>,
    provider_checked_at: Option<std::time::Instant>,
    provider_refreshing: bool,
    pub(crate) provider_add_only: bool,
    provider_to_add: Option<String>,
    provider_step: providers::AddStep,
    provider_label: Entity<TextInput>,
    archive: Load<Vec<micro_session::SessionMeta>>,
    archive_limit: usize,
    signing_out: HashSet<String>,
    provider_errors: providers::ProviderErrors,
    provider_store_path: Result<PathBuf, String>,
    provider_login: Option<(Entity<providers::ProviderSignIn>, Subscription)>,
    provider_status_revision: u64,
    license_search: Entity<TextInput>,
    license_expanded: Option<usize>,
    /// Spend across sessions, read the first time the Usage section opens.
    usage: Option<Load<usage::UsageHistory>>,
    pub(crate) usage_only: bool,
    usage_provider: Option<String>,
    usage_breakdown: usage_page::Breakdown,
    usage_refreshing: bool,
    /// The chart bar under the pointer, by index into the report's days.
    usage_hovered_day: Option<usize>,
    reset_armed: bool,
    automation_form: Option<AutomationForm>,
    /// The automation whose delete button asks for a second click.
    automation_delete_armed: Option<String>,
    /// The window's size at the last render, which the dropdown backdrop covers.
    viewport: Size<Pixels>,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsPage {
    pub(crate) fn navigation_width(&self, viewport_width: Pixels, rem_size: Pixels) -> Pixels {
        if self.compact_navigation(viewport_width) {
            COMPACT_NAV_WIDTH.to_pixels(rem_size)
        } else {
            NAV_WIDTH
                .to_pixels(rem_size)
                .min((viewport_width - px(48.)).max(px(0.)) * 0.48)
        }
    }

    fn compact_navigation(&self, viewport_width: Pixels) -> bool {
        viewport_width < COMPACT_NAV_BREAKPOINT && !self.compact_search_open
    }

    fn content_width(&self, theme: &Theme) -> Pixels {
        let viewport = self.viewport.width;
        let insets = if viewport >= px(1024.) {
            px(80.)
        } else {
            px(48.)
        };
        let dialog = (viewport - insets).min(px(1280.));
        let navigation_width = self.navigation_width(viewport, theme.ui_rem_size);
        let padding = theme
            .spacing(DynamicSpacing::Base24)
            .to_pixels(theme.ui_rem_size);
        ((dialog - px(2.) - navigation_width).min(px(CONTENT_MAX_WIDTH)) - padding * 2.).max(px(0.))
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = SettingsStore::get(cx).clone();
        let section_search = cx.new(|cx| TextInput::new("Search", cx));
        let keybinding_search = cx.new(|cx| TextInput::new("Search keybindings…", cx));
        let license_search = cx.new(|cx| TextInput::new("Search licenses", cx));
        let theme_search = cx.new(|cx| TextInput::new("Search themes…", cx));
        let code_font = cx.new(|cx| {
            let mut input = TextInput::new(theme::FONT_FAMILY, cx);
            input.set_text(settings.code_font_family.clone(), cx);
            input
        });
        let worktree_prefix = cx.new(|cx| {
            let mut input = TextInput::new(DEFAULT_WORKTREE_PREFIX, cx);
            input.set_text(settings.worktree_prefix.clone(), cx);
            input
        });

        let provider_name_input = cx.new(|cx| TextInput::new("Instance label", cx));
        let provider_model_filter = cx.new(|cx| TextInput::new("Filter models", cx));
        let mut subscriptions = vec![
            cx.subscribe(
                &provider_name_input,
                |page: &mut Self, input, event: &TextInputEvent, cx| {
                    if matches!(event, TextInputEvent::Changed)
                        && let Some(provider) = &page.selected_provider
                    {
                        let name = input.read(cx).text().trim().to_owned();
                        SettingsStore::update(cx, |settings| {
                            if name.is_empty() || name == provider_name(provider) {
                                settings.provider_names.remove(provider);
                            } else {
                                settings.provider_names.insert(provider.clone(), name);
                            }
                        });
                    }
                },
            ),
            cx.subscribe(&provider_model_filter, |_, _, _, cx| cx.notify()),
            cx.observe_global_in::<SettingsStore>(window, |page, window, cx| {
                page.sync_device_settings(cx);
                page.sync_inputs(window, cx);
                cx.notify();
            }),
            cx.observe_global::<ActiveTheme>(|_, cx| cx.notify()),
            cx.observe_global::<ThemeRegistry>(|_, cx| cx.notify()),
            cx.observe_global::<Automations>(|_, cx| cx.notify()),
            cx.subscribe_in(
                &section_search,
                window,
                |page, input, event: &TextInputEvent, window, cx| {
                    match event {
                        TextInputEvent::Confirmed => {
                            if let Some(result) = search_settings(input.read(cx).text())
                                .get(page.search_index)
                                .copied()
                            {
                                page.open_search_result(result, window, cx);
                            }
                        }
                        TextInputEvent::Cancelled => {
                            page.clear_search(window, cx);
                        }
                        TextInputEvent::Changed => {
                            page.search_index = 0;
                            page.search_scroll.set_offset(point(px(0.), px(0.)));
                        }
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(&license_search, |_, _, _, cx| cx.notify()),
            cx.subscribe(&keybinding_search, |_, _, _, cx| cx.notify()),
            cx.subscribe(&theme_search, |page, _, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    page.theme_limit = THEME_PAGE_SIZE;
                    cx.notify();
                }
            }),
            cx.subscribe(&code_font, |_, input, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    let family = input.read(cx).text().trim().to_string();
                    SettingsStore::update(cx, |settings| {
                        settings.code_font_family = if family.is_empty() {
                            theme::FONT_FAMILY.to_string()
                        } else {
                            family
                        };
                    });
                }
            }),
            cx.subscribe(&worktree_prefix, |_, input, event: &TextInputEvent, cx| {
                if let TextInputEvent::Changed = event {
                    let prefix = input.read(cx).text().trim().to_string();
                    SettingsStore::update(cx, |settings| settings.worktree_prefix = prefix);
                }
            }),
        ];
        if let Some(cache) = crate::thread_details::quota::cache(cx) {
            subscriptions.push(cx.observe(&cache, |_, _, cx| cx.notify()));
        }

        let settings_window = window.window_handle();
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(PROVIDER_POLL_INTERVAL).await;
            let profile = this.update(cx, |page, cx| {
                if page.section == Section::Automations {
                    cx.notify();
                }
                if page.section == Section::Diagnostics && page.diagnostics.due() {
                    page.refresh_diagnostics(cx);
                }
                if page.section != Section::Providers || page.provider_refreshing {
                    return None;
                }
                page.background_probe_due(cx.active_window() == Some(settings_window), cx)
            });
            let Ok(profile) = profile else { break };
            let Some(profile) = profile else { continue };
            if profile == crate::settings::BackgroundActivity::BatterySaver
                && !cx
                    .background_executor()
                    .spawn(async { maintenance::on_external_power() })
                    .await
            {
                continue;
            }
            let _ = this.update(cx, |page, cx| {
                if page.section == Section::Providers
                    && page.background_probe_due(cx.active_window() == Some(settings_window), cx)
                        == Some(profile)
                {
                    page.refresh_providers(cx);
                    page.load_models(cx);
                }
            });
        });

        let nav_scroll = ScrollHandle::new();
        let nav_focus = SECTION_GROUPS
            .iter()
            .flat_map(|(_, sections)| sections.iter().copied())
            .map(|section| {
                (
                    section,
                    cx.focus_handle().tab_stop(true),
                    gpui::ScrollAnchor::for_handle(nav_scroll.clone()),
                )
            })
            .collect();
        let mut page = Self {
            focus_handle: cx.focus_handle(),
            section: Section::General,
            scroll: ScrollHandle::new(),
            section_search,
            keybinding_search,
            keybinding_editor: None,
            keybinding_error: None,
            device_host_draft: None,
            device_host_error: None,
            device_host_check: None,
            device_host_check_task: None,
            device_host_menu: None,
            device_local_support: None,
            device_local_probe: None,
            workspace_project: None,
            integrations: Load::Loading,
            compact_search_open: false,
            search_index: 0,
            search_scroll: ScrollHandle::new(),
            nav_focus,
            nav_scroll,
            search_target: None,
            theme_picker_open: false,
            appearance_advanced: false,
            animation_preview_open: true,
            animation_preview: Cell::default(),
            theme_editor: None,
            theme_error: None,
            theme_filter: AppearanceFilter::All,
            theme_search,
            theme_limit: THEME_PAGE_SIZE,
            code_font,
            worktree_prefix,
            open_dropdown: None,
            choice_menu: None,
            model_control: SettingsModelControl::new(cx),
            toggled: None,
            diagnostics: maintenance::Diagnostics::default(),
            micro: Load::Loading,
            micro_write: None,
            models: Load::Loading,
            models_task: None,
            providers: Load::Loading,
            show_all_providers: false,
            selected_provider: None,
            provider_name_input,
            provider_model_filter,
            provider_favorites: Vec::new(),
            provider_checked_at: None,
            provider_refreshing: false,
            provider_add_only: false,
            provider_to_add: None,
            provider_step: providers::AddStep::Provider,
            provider_label: cx.new(|cx| TextInput::new("Display name", cx)),
            archive: Load::Loading,
            archive_limit: archive::PAGE_SIZE,
            signing_out: HashSet::new(),
            provider_errors: providers::ProviderErrors::default(),
            provider_store_path: micro_auth::default_path().map_err(|error| error.to_string()),
            provider_login: None,
            provider_status_revision: 0,
            license_search,
            license_expanded: None,
            usage: None,
            usage_only: false,
            usage_provider: None,
            usage_breakdown: usage_page::Breakdown::Model,
            usage_refreshing: false,
            usage_hovered_day: None,
            reset_armed: false,
            automation_form: None,
            automation_delete_armed: None,
            viewport: window.viewport_size(),
            _poll: poll,
            _subscriptions: subscriptions,
        };
        page.load_micro(cx);
        page.load_models(cx);
        page.refresh_providers(cx);
        page
    }

    /// Show values changed elsewhere (such as by editing the settings file)
    /// in text fields that are not being typed in.
    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = SettingsStore::get(cx).clone();
        for (input, value) in [
            (&self.code_font, settings.code_font_family),
            (&self.worktree_prefix, settings.worktree_prefix),
        ] {
            let editing = input.focus_handle(cx).is_focused(window);
            if !editing && input.read(cx).text().trim() != value {
                input.update(cx, |input, cx| input.set_text(value, cx));
            }
        }
    }

    pub(crate) fn open_providers(&mut self, cx: &mut Context<Self>) {
        self.usage_only = false;
        self.select_section(Section::Providers, cx);
        self.provider_add_only = true;
        self.open_add_provider(cx);
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_control.picker.is_some() {
            self.close_settings_model_picker(window, cx);
            return;
        }
        if self.open_dropdown.is_some() {
            self.close_dropdown(window, cx);
            return;
        }
        if self.keybinding_editor.take().is_some() {
            if self.section == Section::Keyboard {
                window.focus(&self.keybinding_search.focus_handle(cx), cx);
            }
            cx.notify();
            return;
        }
        if self.section == Section::Keyboard
            && self.keybinding_search.focus_handle(cx).is_focused(window)
            && !self.keybinding_search.read(cx).text().is_empty()
        {
            self.keybinding_search
                .update(cx, |input, cx| input.set_text("", cx));
            cx.notify();
            return;
        }
        if !self.section_search.read(cx).text().is_empty() || self.compact_search_open {
            self.clear_search(window, cx);
            return;
        }
        if self.section == Section::Providers && self.show_all_providers && !self.provider_add_only
        {
            self.cancel_provider_login(cx);
            self.show_all_providers = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        if self.section == Section::Appearance
            && (self.theme_editor.is_some() || self.theme_picker_open)
        {
            self.theme_editor = None;
            self.theme_picker_open = false;
            self.theme_error = None;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            return;
        }
        if self.section == Section::Diagnostics {
            self.select_section(Section::Maintenance, cx);
            return;
        }
        window.dispatch_action(Box::new(crate::workspace::OpenSettings), cx);
    }

    pub(crate) fn open_usage(&mut self, cx: &mut Context<Self>) {
        self.usage_only = true;
        self.select_section(Section::Usage, cx);
    }

    fn select_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if self.section == section {
            return;
        }
        self.section = section;
        self.cancel_provider_login(cx);
        self.show_all_providers = false;
        self.keybinding_search
            .update(cx, |input, cx| input.set_text("", cx));
        self.keybinding_editor = None;
        self.keybinding_error = None;
        self.device_host_draft = None;
        self.device_host_error = None;
        self.device_host_check = None;
        self.device_host_check_task = None;
        self.device_host_menu = None;
        self.device_local_support = None;
        self.device_local_probe = None;
        self.sync_device_settings(cx);
        self.search_target = None;
        self.open_dropdown = None;
        self.choice_menu = None;
        self.model_control.picker = None;
        self.reset_armed = false;
        self.automation_delete_armed = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        if matches!(section, Section::Threads | Section::Automations) {
            self.refresh_model_default(cx);
        }
        if section == Section::Providers {
            self.provider_favorites = crate::model_picker::load_favorites();
            self.refresh_providers(cx);
        }
        if section == Section::Tools {
            self.load_integrations(cx);
        }
        if section == Section::Diagnostics {
            self.refresh_diagnostics(cx);
        }
        if section == Section::Archive {
            self.archive_limit = archive::PAGE_SIZE;
            self.load_archive(cx);
        }
        if section == Section::Usage {
            crate::thread_details::quota::refresh(false, cx);
            if self.usage.is_none() {
                self.load_usage(cx);
            }
        }
        cx.notify();
    }

    fn load_micro(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { micro_settings::load() })
                .await;
            this.update(cx, |page, cx| {
                page.micro = match loaded {
                    Ok(settings) => Load::Ready(settings),
                    Err(error) => Load::Failed(error),
                };
                page.refresh_model_default(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Write one change to micro's config file. Writes run one after
    /// another, in the order they were made.
    fn change_micro(&mut self, change: MicroChange, cx: &mut Context<Self>) {
        let Load::Ready(config) = &self.micro else {
            return;
        };
        let path = config.path.clone();
        let error_title = match &change {
            MicroChange::Model(_) | MicroChange::Thinking(_) => "Default model not saved",
            _ => "Setting not saved",
        };
        let previous = self.micro_write.take();
        self.micro_write = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let written = cx
                .background_executor()
                .spawn(async move { micro_settings::apply_at(&path, change) })
                .await;
            this.update(cx, |page, cx| {
                match written {
                    Ok(settings) => {
                        page.micro = Load::Ready(settings);
                        page.refresh_model_default(cx);
                    }
                    Err(error) => crate::toast::error(error_title, error, cx),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        self.models_task = Some(cx.spawn(async move |this, cx| {
            let models =
                crate::tokio_bridge::Tokio::spawn_result(cx, engine::model_choices()).await;
            let _ = this.update(cx, |page, cx| {
                page.models = match models {
                    Ok(models) => Load::Ready(models),
                    Err(error) => Load::Failed(error.to_string()),
                };
                page.model_control.invalidate();
                page.refresh_model_default(cx);
                cx.notify();
            });
        }));
    }

    /// Re-read every provider's sign-in, and the model list when the set of
    /// signed-in providers changed.
    fn refresh_providers(&mut self, cx: &mut Context<Self>) {
        if self.provider_refreshing {
            return;
        }
        self.provider_refreshing = true;
        cx.notify();
        let path = self.provider_store_path.clone();
        let revision = self.provider_status_revision;
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async move {
                    micro_auth::AuthStore::open_at(path?)
                        .map(|store| store.status())
                        .map_err(|error| error.to_string())
                })
                .await;
            this.update(cx, |page, cx| {
                page.provider_checked_at = Some(std::time::Instant::now());
                page.provider_refreshing = false;
                if page.provider_status_revision != revision {
                    cx.notify();
                    return;
                }
                let before = signed_in(&page.providers);
                let recovering = page.provider_status_error().is_some();
                match status {
                    Ok(statuses) => {
                        page.providers = Load::Ready(statuses);
                        page.provider_errors.refresh = None;
                        page.provider_errors.expanded = false;
                    }
                    Err(error) => {
                        if page.provider_status_error() != Some(&error) {
                            page.provider_errors.expanded = false;
                        }
                        if matches!(page.providers, Load::Ready(_)) {
                            page.provider_errors.refresh = Some(error);
                        } else {
                            page.providers = Load::Failed(error);
                        }
                        cx.notify();
                        return;
                    }
                }
                let after = signed_in(&page.providers);
                if let Some(ids) = &after
                    && !page
                        .selected_provider
                        .as_ref()
                        .is_some_and(|selected| ids.contains(selected))
                {
                    if let Some(id) = ids.first() {
                        page.select_provider(id.clone(), cx);
                    } else {
                        page.selected_provider = None;
                    }
                }
                if recovering || (before.is_some() && before != after) {
                    page.load_models(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn sign_out(&mut self, provider: String, cx: &mut Context<Self>) {
        if !self.signing_out.insert(provider.clone()) {
            return;
        }
        self.provider_errors.account.remove(&provider);
        let path = self.provider_store_path.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = provider.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    micro_auth::AuthStore::open_at(path?)
                        .and_then(|store| store.logout(&target))
                        .map_err(|error| error.to_string())
                })
                .await;
            this.update(cx, |page, cx| {
                page.signing_out.remove(&provider);
                if let Err(error) = result {
                    page.provider_errors.account.insert(provider, error);
                    cx.notify();
                } else {
                    page.refresh_providers(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Read and price every session active in the usage window, keeping the
    /// previous report on screen until the new one is ready.
    fn load_usage(&mut self, cx: &mut Context<Self>) {
        if self.usage_refreshing {
            return;
        }
        self.usage_refreshing = true;
        if self.usage.is_none() {
            self.usage = Some(Load::Loading);
        }
        cx.notify();
        let store = crate::engine::session_store(cx).clone();
        cx.spawn(async move |this, cx| {
            let loaded = match crate::tokio_bridge::Tokio::spawn(cx, usage::load(store)).await {
                Ok(report) => report,
                Err(error) => Err(error.to_string()),
            };
            this.update(cx, |page, cx| {
                page.usage_refreshing = false;
                page.usage_hovered_day = None;
                page.usage = Some(match loaded {
                    Ok(report) => Load::Ready(report),
                    Err(error) => Load::Failed(error),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn choose_worktree_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |_, cx| {
                SettingsStore::update(cx, |settings| {
                    settings.worktree_location = Some(path.display().to_string());
                });
            })
            .ok();
        })
        .detach();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.section_search
            .update(cx, |input, cx| input.set_text("", cx));
        self.compact_search_open = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn open_search_result(
        &mut self,
        result: SearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_section(result.section, cx);
        if result.label == "Panel animations" {
            self.appearance_advanced = true;
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        let target =
            if result.label == labs::MULTILINE && !SettingsStore::get(cx).sidebar_project_folders {
                labs::FOLDERS
            } else if result.section == Section::Threads && result.label == "Default model" {
                "Model"
            } else if result.section == Section::Threads && result.label == "New threads" {
                "Workspace"
            } else {
                result.label
            };
        self.search_target = Some((
            target,
            gpui::ScrollAnchor::for_handle(self.scroll.clone()),
            Cell::new(false),
        ));
        self.clear_search(window, cx);
    }

    fn search_anchor_for(&self, label: &'static str) -> Option<gpui::ScrollAnchor> {
        self.search_target
            .as_ref()
            .and_then(|(target, anchor, visible)| {
                (*target == label).then(|| {
                    visible.set(true);
                    anchor.clone()
                })
            })
    }

    fn setting_row(
        &self,
        label: &'static str,
        description: impl Into<SharedString>,
        theme: &Theme,
    ) -> Stateful<Div> {
        self.layout_setting_row(label, SettingsRow::render(label, description, theme), theme)
    }

    fn layout_setting_row(&self, label: &'static str, row: Div, theme: &Theme) -> Stateful<Div> {
        row.when(self.content_width(theme) - px(32.) < px(512.), |row| {
            row.flex_col()
                .items_start()
                .gap(theme.spacing(DynamicSpacing::Base12))
        })
        .id(label)
        .anchor_scroll(self.search_anchor_for(label))
    }

    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.compact_search_open = self.viewport.width < COMPACT_NAV_BREAKPOINT;
        window.focus(&self.section_search.focus_handle(cx), cx);
        cx.notify();
    }

    fn workspace_action_row(
        &self,
        label: &'static str,
        detail: &'static str,
        action: &'static str,
        event: impl Fn() -> SettingsPageEvent + 'static,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.setting_row(label, detail, theme)
            .child(
                button(label, None, action, theme)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(event()))),
            )
            .into_any_element()
    }

    fn detail_page_row(
        &self,
        section: Section,
        description: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = section.label();
        self.setting_row(label, description, theme)
            .child(
                button(label, Some("chevron-right"), "Open", theme).on_click(
                    cx.listener(move |page, _: &ClickEvent, _, cx| {
                        page.select_section(section, cx)
                    }),
                ),
            )
            .into_any_element()
    }

    fn local_settings(
        &self,
        section: Section,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let rows = match section {
            Section::Voice => {
                let row = self.setting_row(
                    "Dictation",
                    "The composer accepts text from your system’s dictation service.",
                    theme,
                );
                #[cfg(target_os = "macos")]
                let row = row.child(
                    button("open-dictation-settings", None, "Keyboard settings…", theme).on_click(
                        |_, _, cx| {
                            cx.open_url(
                                "x-apple.systempreferences:com.apple.Keyboard-Settings.extension",
                            )
                        },
                    ),
                );
                vec![row.into_any_element()]
            }
            Section::SnapShots => {
                vec![
                    #[cfg(target_os = "macos")]
                    self.setting_row(
                        "Capture a screenshot",
                        "Copy a selection to the clipboard using macOS.",
                        theme,
                    )
                    .child(
                        div()
                            .flex()
                            .gap(theme.spacing(DynamicSpacing::Base04))
                            .children(["⌃", "⇧", "⌘", "4"].iter().map(|key| keycap(*key, theme))),
                    )
                    .into_any_element(),
                    self.setting_row(
                        "Paste an image",
                        "Paste an image from the clipboard into the composer, or drag an image file into the prompt.",
                        theme,
                    )
                    .into_any_element(),
                ]
            }
            Section::Devices => return devices::render(self, theme, cx),
            Section::Environments => {
                let path = engine::session_store(cx).root().to_path_buf();
                vec![
                    self.setting_row(
                        "Local environment",
                        "Agent commands run in the current thread’s project or worktree.",
                        theme,
                    )
                    .child(version_label("Local", theme))
                    .into_any_element(),
                    self.setting_row("Session directory", shorten_home(&path), theme)
                        .child(
                            button("reveal-session-directory", Some("folder"), "Reveal", theme)
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        )
                        .into_any_element(),
                ]
            }
            _ => return Vec::new(),
        };
        let heading = match section {
            Section::Voice => "Dictation",
            _ => section.label(),
        };
        vec![SettingsSection::render(heading, rows, theme).into_any_element()]
    }

    fn select_preference<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        choices: &'static [(T, &'static str)],
        value: T,
        theme: &Theme,
        cx: &mut Context<Self>,
        apply: impl Fn(T, &mut Settings) + 'static,
    ) -> impl IntoElement {
        let items = choices
            .iter()
            .map(|(choice, label)| DropdownItem {
                label: (*label).into(),
                group: None,
                selected: *choice == value,
            })
            .collect();
        let current = choices
            .iter()
            .find(|(choice, _)| *choice == value)
            .map(|(_, label)| *label)
            .unwrap_or_default();
        self.preference_dropdown(id, current.into(), items, theme, cx, move |index, _, cx| {
            if let Some((choice, _)) = choices.get(index) {
                SettingsStore::update(cx, |settings| apply(*choice, settings));
            }
        })
    }

    fn word_wrap_row(
        &self,
        settings: &Settings,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.setting_row(
            "Word wrap",
            "Wrap long lines in code blocks, diffs, and file previews by default.",
            theme,
        )
        .child(self.toggle(
            "diff-word-wrap-setting",
            settings.diff_word_wrap,
            true,
            theme,
            cx,
            |on, _, cx| SettingsStore::update(cx, |settings| settings.diff_word_wrap = on),
        ))
        .into_any_element()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.viewport = window.viewport_size();
        let theme = cx.theme().clone();
        if self.provider_add_only {
            return providers::AddProviderDialog::render(self, &theme, cx)
                .track_focus(&self.focus_handle)
                .key_context("SettingsPage")
                .on_action(
                    cx.listener(|page, _: &DismissSettings, window, cx| page.dismiss(window, cx)),
                )
                .capture_action(
                    cx.listener(|page, _: &crate::text_input::Cancel, window, cx| {
                        page.dismiss(window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element();
        }
        if self.usage_only {
            return self.render_usage_dialog(&theme, cx).into_any_element();
        }
        let settings = SettingsStore::get(cx).clone();
        let section = self.section;
        let body = match section {
            Section::General => {
                let mut cards =
                    preferences::GeneralSettingsPanel::render(self, &settings, &theme, cx);
                cards.push(
                    SettingsSection::render(
                        "Workspace",
                        vec![self.detail_page_row(
                            Section::Terminal,
                            "Text, spacing, and shell integration for the integrated terminal.",
                            &theme,
                            cx,
                        )],
                        &theme,
                    )
                    .into_any_element(),
                );
                cards.push(self.configuration_controls(&theme, cx));
                cards
            }
            Section::Voice | Section::SnapShots | Section::Devices | Section::Environments => {
                self.local_settings(section, &theme, cx)
            }
            Section::Labs => labs::LabsSettingsPanel::render(self, &settings, &theme, cx),
            Section::Appearance => self.render_appearance(&settings, &theme, window, cx),
            Section::Chat => preferences::ChatSettingsPanel::render(self, &settings, &theme, cx),
            Section::Browser => browser::render(self, &settings, &theme, cx),
            Section::Keyboard => keybindings::KeybindingsSettings::render(self, &theme, window, cx),
            Section::Providers => {
                providers::ProviderSettingsPanel::render(self, &theme, window, cx)
            }
            Section::Threads => {
                preferences::ThreadsSettingsPanel::render(self, &settings, &theme, cx)
            }
            Section::Automations => self.render_automations(&theme, window, cx),
            Section::Tools => {
                let mut cards = self.render_agent(section, &theme, cx);
                match &self.integrations {
                    Load::Ready(integrations) => cards.extend(integrations.render(&theme)),
                    Load::Failed(error) => cards.push(
                        div()
                            .px(theme.spacing(DynamicSpacing::Base16))
                            .text_color(theme.error_foreground())
                            .child(error.clone())
                            .into_any_element(),
                    ),
                    Load::Loading => cards.push(loading_card("Loading integrations…", &theme)),
                }
                cards
            }
            Section::Projects => {
                let mut cards = projects::ProjectsSettings::render(self, &theme, window, cx);
                cards.extend(self.render_agent(section, &theme, cx));
                cards
            }
            Section::Worktrees => {
                preferences::WorktreesSettings::render(self, &settings, &theme, window, cx)
            }
            Section::Diffs => preferences::DiffsSettingsPanel::render(self, &settings, &theme, cx),
            Section::SourceControl => vec![SettingsSection::render(
                "Version Control",
                vec![self.workspace_action_row(
                    "Working tree changes",
                    "View staged and unstaged changes for the active thread.",
                    "Show diff",
                    || SettingsPageEvent::OpenChanges,
                    &theme,
                    cx,
                )],
                &theme,
            )
            .into_any_element()],
            Section::Maintenance => {
                maintenance::MaintenanceSettingsPanel::render(self, &settings, &theme, cx)
            }
            Section::Diagnostics => maintenance::DiagnosticsSettingsPanel::render(self, &theme, cx),
            Section::Archive => archive::ArchivedThreadsPanel::render(self, &theme, window, cx),
            Section::Usage => self.render_usage(&theme, cx),
            Section::Terminal => self.render_terminal(&settings, &theme, cx),
            Section::About => about::AboutSettingsPanel::render(self, &theme, cx),
            Section::Licenses => about::OpenSourceLicenses::render(self, &theme, window, cx),
        };

        if self
            .search_target
            .as_ref()
            .is_some_and(|(_, _, shown)| shown.get())
            && let Some((_, anchor, _)) = self.search_target.take()
        {
            anchor.scroll_to(window, cx);
        }

        div()
            .relative()
            .key_context("SettingsPage")
            .on_key_down(cx.listener(|page, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if key == "f"
                    && (modifiers.platform || modifiers.control)
                    && !modifiers.alt
                    && !modifiers.shift
                {
                    page.focus_search(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if modifiers != gpui::Modifiers::default() {
                    return;
                }
                if key == "/"
                    && (page.focus_handle.is_focused(window)
                        || page
                            .nav_focus
                            .iter()
                            .any(|(_, focus, _)| focus.is_focused(window)))
                {
                    page.focus_search(window, cx);
                } else if page.section_search.focus_handle(cx).is_focused(window)
                    && matches!(key, "up" | "down")
                {
                    let count = search_settings(page.section_search.read(cx).text()).len();
                    if count == 0 {
                        return;
                    }
                    page.search_index = if key == "up" {
                        page.search_index.saturating_sub(1)
                    } else {
                        (page.search_index + 1).min(count - 1)
                    };
                    page.search_scroll.scroll_to_item(page.search_index);
                    cx.notify();
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .on_action(
                cx.listener(|page, _: &DismissSettings, window, cx| page.dismiss(window, cx)),
            )
            .capture_action(
                cx.listener(|page, _: &crate::text_input::Cancel, window, cx| {
                    page.dismiss(window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|page, _: &crate::composer::Cancel, window, cx| {
                    page.dismiss(window, cx);
                    cx.stop_propagation();
                }),
            )
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .font_family(theme::UI_FONT_FAMILY)
            .text_color(theme.text)
            .child(
                SettingsSidebarNav {
                    page: self,
                    theme: &theme,
                }
                .render(window, cx),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .debug_selector(|| "settings-content-header".into())
                            .h(theme.panel_toolbar_height())
                            .pl(theme.spacing(DynamicSpacing::Base06) * 2.)
                            .pr(theme.spacing(DynamicSpacing::Base06))
                            .border_b_1()
                            .border_color(theme.border_variant)
                            .bg(theme.panel_background)
                            .text_size(LabelSize::Default.rems())
                            .line_height(UI_LABEL_LINE_HEIGHT)
                            .child(div().text_color(theme.text_muted).child("Settings"))
                            .child(
                                div()
                                    .px(theme.spacing(DynamicSpacing::Base04))
                                    .text_color(theme.text_muted)
                                    .child("/"),
                            )
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(section.label()),
                            )
                            .child(div().flex_1())
                            .child(
                                IconButton::new("close-settings", "x")
                                    .render(&theme)
                                    .tooltip(tooltip("Close settings"))
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(crate::workspace::OpenSettings),
                                            cx,
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-content")
                            .debug_selector(|| "settings-content".into())
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(
                                div()
                                    .mx_auto()
                                    .w_full()
                                    .max_w(px(CONTENT_MAX_WIDTH))
                                    .p(theme.spacing(DynamicSpacing::Base24))
                                    .flex()
                                    .flex_col()
                                    .gap(theme.spacing(DynamicSpacing::Base24))
                                    .children(body),
                            ),
                    ),
            )
            .when(self.show_all_providers, |page| {
                page.child(providers::AddProviderDialog::overlay(self, &theme, cx))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_settings_finds_controls_shortcuts_and_nested_pages() {
        let result = |section, label| SearchResult { section, label };
        assert_eq!(
            search_settings("budget"),
            vec![result(Section::Threads, "Session budget")]
        );
        assert_eq!(
            search_settings("toggle sidebar"),
            vec![result(Section::Keyboard, "Toggle sidebar")]
        );
        assert_eq!(
            search_settings("Terminal")[0],
            result(Section::Terminal, "Terminal")
        );
        assert_eq!(search_settings("  ").len(), 0);
        let all: Vec<_> = Section::all().collect();
        for section in &all {
            assert_eq!(all.iter().filter(|other| other == &section).count(), 1);
            assert!(search_settings(section.label())
                .iter()
                .any(|entry| entry.section == *section));
        }
    }

    #[test]
    fn settings_section_search_uses_short_labels_and_returns_each_section_once() {
        for (query, section, label) in [
            ("scheduled tasks", Section::Automations, "Automations"),
            ("source control", Section::SourceControl, "Git"),
            ("pull requests", Section::Diffs, "Diffs"),
            ("snapshots", Section::SnapShots, "Screenshots"),
            ("diffs", Section::Diffs, "Diffs"),
        ] {
            let results = search_settings(query);
            let section_results: Vec<_> = results
                .into_iter()
                .filter(|result| result.section == section)
                .collect();
            assert_eq!(
                section_results,
                vec![SearchResult { section, label }],
                "{query}"
            );
        }
    }

    #[test]
    fn steps_snap_to_the_grid_and_stay_in_range() {
        assert_eq!(step_value(13.5, 0.5, FONT_SIZE_RANGE, 1.), 14.);
        assert_eq!(step_value(13.3, 0.5, FONT_SIZE_RANGE, -1.), 13.);
        assert_eq!(step_value(18., 1., UI_FONT_SIZE_RANGE, 1.), 18.);
        assert_eq!(step_value(12., 1., UI_FONT_SIZE_RANGE, -1.), 12.);
        assert_eq!(step_value(0., 5., BUDGET_RANGE, -1.), 0.);
        let mut height = 1.;
        for _ in 0..7 {
            height = step_value(height, 0.05, LINE_HEIGHT_RANGE, 1.);
        }
        assert!((height - 1.35).abs() < 1e-5);
    }

    #[test]
    fn expiry_uses_the_largest_whole_unit() {
        let now = 1_000_000_000;
        assert_eq!(expiry_label(now - 1, now), "expired");
        assert_eq!(expiry_label(now + 5 * 60_000, now), "expires in 5m");
        assert_eq!(expiry_label(now + 3 * 3_600_000, now), "expires in 3h");
        assert_eq!(expiry_label(now + 50 * 3_600_000, now), "expires in 2d");
    }

    #[test]
    fn provider_detail_names_the_source() {
        let status = |source, expires, needs_refresh| ProviderStatus {
            provider: "anthropic".into(),
            method: AuthMethod::OAuth,
            source,
            expires,
            needs_refresh,
        };
        let now = 0;
        assert_eq!(
            provider_detail(
                &status(CredentialSource::Stored, Some(7_200_000), false),
                now
            ),
            "Account · expires in 2h"
        );
        assert_eq!(
            provider_detail(&status(CredentialSource::Stored, Some(10), true), now),
            "Account · refreshes on next use"
        );
        assert_eq!(
            provider_detail(
                &status(
                    CredentialSource::Environment {
                        variable: "ANTHROPIC_API_KEY".into()
                    },
                    None,
                    false
                ),
                now
            ),
            "API key from $ANTHROPIC_API_KEY"
        );
        assert!(
            provider_detail(&status(CredentialSource::Missing, None, false), now)
                .starts_with("Not signed in")
        );
    }

    #[test]
    fn budget_zero_means_no_limit() {
        assert_eq!(budget_label(0.), "No limit");
        assert_eq!(budget_label(25.), "$25");
    }
}

#[cfg(all(test, feature = "dev-control"))]
mod layout_tests {
    use super::*;
    use crate::thread_details::{customized_items, DETAIL_ITEMS};
    use gpui::TestAppContext;

    #[test]
    fn devices_settings_show_sources_and_versions_without_the_setup_wizard() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(path.clone(), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        page.update_in(cx, |page, _, cx| page.select_section(Section::Devices, cx));
        cx.run_until_parked();

        assert!(cx.debug_bounds("device-setup-dialog").is_none());
        assert!(cx.debug_bounds("device-source-local").is_some());
        assert!(cx.debug_bounds("agent-device-version").is_some());
        let version = cx.debug_bounds("device-hub-version").unwrap();
        cx.simulate_click(version.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-version-details").is_some());
        page.update_in(cx, |page, window, cx| page.dismiss(window, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-version-details").is_none());

        let master = cx.debug_bounds("device-support").unwrap();
        cx.simulate_click(master.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-setup-dialog").is_none());
        assert!(cx.debug_bounds("device-source-local").is_some());
        assert!(cx.debug_bounds("device-hub-version").is_some());
        let version = cx.debug_bounds("agent-device-version").unwrap();
        cx.simulate_click(version.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-version-details").is_some());
        page.update_in(cx, |page, window, cx| page.dismiss(window, cx));
        cx.run_until_parked();

        let switch = cx.debug_bounds("device-agent-access").unwrap();
        cx.simulate_click(switch.center(), gpui::Modifiers::default());
        cx.update(|_, cx| assert!(SettingsStore::get(cx).device_agent_access));
        cx.update(|_, cx| {
            assert!(SettingsStore::device_access(cx).load(std::sync::atomic::Ordering::SeqCst))
        });
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["device_agent_access"], true);
        cx.run_until_parked();
        let master = cx.debug_bounds("device-support").unwrap();
        cx.simulate_click(master.center(), gpui::Modifiers::default());
        cx.update(|_, cx| {
            let settings = SettingsStore::get(cx);
            assert!(!settings.device_support);
            assert!(!settings.device_agent_access);
            assert!(settings.device_onboarding_completed);
        });
        cx.update(|_, cx| {
            assert!(!SettingsStore::device_access(cx).load(std::sync::atomic::Ordering::SeqCst))
        });
    }

    #[test]
    fn preference_dropdown_accepts_keyboard_selection() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.simulate_resize(gpui::size(px(1320.), px(840.)));
        cx.run_until_parked();

        let notifications = cx.debug_bounds("notifications").unwrap();
        cx.simulate_click(notifications.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        cx.update(|_, cx| assert!(page.read(cx).choice_menu.is_some()));

        cx.simulate_keystrokes("home enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(!SettingsStore::get(cx).notifications);
            assert!(page.read(cx).choice_menu.is_none());
        });
    }

    #[test]
    fn default_dropdown_restores_trigger_focus_after_selection() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.simulate_resize(gpui::size(px(1320.), px(840.)));
        page.update_in(cx, |page, _, cx| page.select_section(Section::Threads, cx));
        cx.run_until_parked();

        let bounds = cx.debug_bounds("default-thread-workspace").unwrap();
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let trigger = cx.update(|window, cx| {
            let dropdown = page.read(cx).choice_menu.as_ref().unwrap();
            assert!(dropdown.menu.focus_handle(cx).is_focused(window));
            dropdown.trigger_focus.clone()
        });

        cx.simulate_keystrokes("end enter");
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert_eq!(
                SettingsStore::get(cx).new_thread_mode,
                NewThreadMode::Worktree
            );
            assert!(page.read(cx).choice_menu.is_none());
            assert!(trigger.is_focused(window));
        });

        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        cx.update(|_, cx| assert!(page.read(cx).choice_menu.is_some()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|window, cx| {
            assert!(page.read(cx).choice_menu.is_none());
            assert!(trigger.is_focused(window));
        });
    }

    #[test]
    fn checklist_keeps_focus_while_toggling_and_closes_on_reset() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.simulate_resize(gpui::size(px(1320.), px(2800.)));
        page.update_in(cx, |page, _, cx| {
            page.select_section(Section::Appearance, cx)
        });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("thread-details-items").unwrap();
        cx.simulate_click(bounds.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let menu = cx.update(|_, cx| page.read(cx).choice_menu.as_ref().unwrap().menu.clone());
        cx.simulate_keystrokes("home space down enter");
        cx.run_until_parked();
        cx.update(|window, cx| {
            let settings = SettingsStore::get(cx);
            assert_eq!(
                DETAIL_ITEMS[0].enabled(settings),
                !DETAIL_ITEMS[0].default_visible
            );
            assert_eq!(
                DETAIL_ITEMS[1].enabled(settings),
                !DETAIL_ITEMS[1].default_visible
            );
            let dropdown = page.read(cx).choice_menu.as_ref().unwrap();
            assert_eq!(dropdown.menu, menu);
            assert!(menu.focus_handle(cx).is_focused(window));
        });

        cx.simulate_keystrokes("end enter");
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(!customized_items(SettingsStore::get(cx)));
            assert!(page.read(cx).choice_menu.is_none());
        });
    }

    #[test]
    fn interface_scale_updates_every_open_window() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        for _ in 0..2 {
            let (_, cx) = app.add_window_view(|window, cx| {
                SettingsStore::apply_ui_rem_size(window, cx);
                SettingsPage::new(window, cx)
            });
            cx.update(|window, _| assert_eq!(window.rem_size(), px(16.)));
        }
        app.update(|cx| {
            SettingsStore::update(cx, |settings| {
                settings.ui_font_size = 18.;
                settings.density = UiDensity::Comfortable;
            });
        });
        app.update(|cx| {
            let windows = cx.windows();
            assert_eq!(windows.len(), 2);
            for handle in windows {
                handle
                    .update(cx, |_, window, cx| {
                        assert_eq!(
                            LabelSize::Default.rems().to_pixels(window.rem_size()),
                            px(18.)
                        );
                        assert_eq!(DynamicSpacing::Base32.px(cx), window.rem_size() * 2.25);
                    })
                    .unwrap();
            }
        });
    }

    #[test]
    fn settings_routes_keep_the_scroll_area_inside_the_window_at_both_widths() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        for (width, height, ui_font_size, density) in [
            (640., 420., 12., UiDensity::Compact),
            (1320., 840., 18., UiDensity::Comfortable),
        ] {
            cx.update(|_, cx| {
                SettingsStore::update(cx, |settings| {
                    settings.ui_font_size = ui_font_size;
                    settings.density = density;
                });
            });
            cx.simulate_resize(gpui::size(px(width), px(height)));
            for section in Section::all() {
                page.update_in(cx, |page, _, cx| page.select_section(section, cx));
                cx.run_until_parked();
                let content = cx
                    .debug_bounds("settings-content")
                    .unwrap_or_else(|| panic!("{}", section.label()));
                let nav_header = cx.debug_bounds("settings-nav-header").unwrap();
                let content_header = cx.debug_bounds("settings-content-header").unwrap();
                let search = cx.debug_bounds("settings-search-area").unwrap();
                assert_eq!(nav_header.top(), content_header.top());
                assert_eq!(nav_header.bottom(), content_header.bottom());
                assert!(search.top() > nav_header.top());
                assert!(search.bottom() < nav_header.bottom());
                assert!(
                    content.top() >= content_header.bottom(),
                    "{section:?} covers the header"
                );
                cx.update(|window, cx| {
                    let nav_width = page.read(cx).navigation_width(px(width), window.rem_size());
                    assert!(content.left() >= nav_width, "{section:?} covers navigation");
                });
                assert!(
                    content.right() <= px(width) && content.size.width > px(0.),
                    "{section:?} width {content:?}"
                );
                assert!(
                    content.bottom() <= px(height) && content.size.height > px(0.),
                    "{section:?} height {content:?}"
                );
            }
        }
    }
}
