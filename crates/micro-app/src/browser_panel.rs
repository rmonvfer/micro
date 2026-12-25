use crate::components::TruncateText;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    canvas, div, prelude::*, px, AnyElement, App, ClickEvent, ClipboardItem, Context, Entity,
    EventEmitter, FocusHandle, Focusable, Render, SharedString, Subscription, Task, Window,
};
use serde::Deserialize;
use url::Url;

use crate::{
    components::{button, icon, icon_button, spinner, toolbar_button, tooltip},
    settings::{BrowserProfile, BrowserSearchEngine, BrowserViewport, ColorScheme, SettingsStore},
    text_input::{TextInput, TextInputEvent},
    theme::{self, ActiveThemeExt, Theme},
};

mod agent;
pub(crate) use agent::BrowserExecution;
mod floating;
mod native;
mod recording;
use native::NativeBrowser;

enum CaptureDestination {
    Save,
    Recording(u64),
    Draft(String),
}

enum BrowserUpdate {
    Navigation {
        url: Option<String>,
        title: Option<String>,
        loading: bool,
        back: bool,
        forward: bool,
        error: Option<String>,
    },
    Selection(Result<Option<String>, String>),
    Capture(Result<Vec<u8>, String>),
    DraftCapture {
        text: String,
        result: Result<Vec<u8>, String>,
    },
    RecordingFrame {
        id: u64,
        result: Result<Vec<u8>, String>,
    },
}

#[derive(Deserialize)]
struct PickedElement {
    selector: String,
    text: String,
    html: String,
    width: u32,
    height: u32,
}

pub(super) enum BrowserEvent {
    Changed,
    BringBack,
    AddToChat {
        text: String,
        screenshot: Option<Vec<u8>>,
    },
}

pub(super) struct BrowserPanel {
    address: Entity<TextInput>,
    location: Option<Url>,
    title: Option<String>,
    root: PathBuf,
    viewport_default: BrowserViewport,
    profile_default: BrowserProfile,
    zoom_default: u16,
    appearance_default: ColorScheme,
    native: Option<Rc<NativeBrowser>>,
    events: async_channel::Sender<BrowserUpdate>,
    visible: bool,
    editing: bool,
    loading: bool,
    back: bool,
    forward: bool,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    picked: Option<PickedElement>,
    picking: bool,
    _input: Subscription,
    _updates: Task<()>,
    title_poll: Option<Task<()>>,
    floating: Option<floating::FloatingWindow>,
    recording: Option<recording::Recording>,
    next_recording: u64,
}

impl BrowserPanel {
    pub(super) fn new(location: Option<String>, root: PathBuf, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| TextInput::new("Enter a URL or search", cx));
        let (search, viewport_default, profile_default, zoom_default, appearance_default) = {
            let settings = SettingsStore::get(cx);
            (
                settings.browser_search_engine,
                settings.browser_default_viewport,
                settings.browser_default_profile,
                settings.browser_default_zoom,
                settings.browser_default_appearance,
            )
        };
        let location = location
            .as_deref()
            .and_then(|location| address_url(location, search).ok());
        if let Some(location) = &location {
            address.update(cx, |input, cx| input.set_text(location.as_str(), cx));
        }
        let input = cx.subscribe(&address, |this, input, event, cx| match event {
            TextInputEvent::Changed => this.editing = true,
            TextInputEvent::Confirmed => {
                let text = input.read(cx).text().to_owned();
                this.navigate(&text, cx);
            }
            TextInputEvent::Cancelled => {
                this.editing = false;
                this.sync_address(cx);
            }
        });
        let (events, updates) = async_channel::unbounded();
        let task = cx.spawn(async move |panel, cx| {
            while let Ok(update) = updates.recv().await {
                if panel
                    .update(cx, |panel, cx| panel.update(update, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            address,
            location,
            title: None,
            root,
            viewport_default,
            profile_default,
            zoom_default,
            appearance_default,
            native: None,
            events,
            visible: false,
            editing: false,
            loading: false,
            back: false,
            forward: false,
            error: None,
            notice: None,
            picked: None,
            picking: false,
            _input: input,
            _updates: task,
            title_poll: None,
            floating: None,
            recording: None,
            next_recording: 0,
        }
    }

    pub(super) fn url(&self) -> Option<String> {
        self.location.as_ref().map(ToString::to_string)
    }

    pub(super) fn label(&self) -> String {
        self.title
            .as_deref()
            .filter(|title| !title.is_empty())
            .or_else(|| self.location.as_ref().and_then(Url::host_str))
            .unwrap_or("Browser")
            .to_owned()
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.refresh_title_poll(cx);
        if !self.is_displayed() {
            self.pause_recording(cx);
            if let Some(view) = &self.native {
                view.hide();
                if self.picking {
                    view.cancel_pick();
                }
            }
        }
        cx.notify();
    }

    fn is_displayed(&self) -> bool {
        self.visible || self.floating.is_some()
    }

    fn refresh_title_poll(&mut self, cx: &mut Context<Self>) {
        if !self.is_displayed() {
            self.title_poll = None;
            return;
        }
        if self.title_poll.is_some() {
            return;
        }
        self.title_poll = Some(cx.spawn(async move |panel, cx| {
            let mut delay = Duration::from_millis(250);
            loop {
                cx.background_executor().timer(delay).await;
                let Ok(active) = panel.update(cx, |panel, cx| {
                    if let Some(title) = panel.native.as_ref().and_then(|native| native.title())
                        && panel.title.as_ref() != Some(&title)
                    {
                        panel.title = Some(title);
                        cx.emit(BrowserEvent::Changed);
                        cx.notify();
                        return true;
                    }
                    panel.loading
                }) else {
                    return;
                };
                // WebKit sends navigation changes directly. Poll only for changes
                // made by scripts after loading, backing off on quiet pages.
                delay = if active {
                    Duration::from_millis(250)
                } else {
                    (delay * 2).min(Duration::from_secs(2))
                };
            }
        }));
    }

    fn sync_address(&mut self, cx: &mut Context<Self>) {
        let location = self.url().unwrap_or_default();
        self.address
            .update(cx, |input, cx| input.set_text(location, cx));
        self.editing = false;
    }

    fn navigate(&mut self, text: &str, cx: &mut Context<Self>) {
        match address_url(text, SettingsStore::get(cx).browser_search_engine) {
            Ok(location) => {
                let started = self
                    .native
                    .as_ref()
                    .is_some_and(|view| view.navigate(&location));
                self.location = Some(location);
                self.title = None;
                self.loading = started;
                self.picked = None;
                self.notice = None;
                self.error = (!started).then(|| "This page could not be opened".into());
                self.sync_address(cx);
                cx.emit(BrowserEvent::Changed);
            }
            Err(error) => self.error = Some(error.into()),
        }
        cx.notify();
    }

    fn update(&mut self, update: BrowserUpdate, cx: &mut Context<Self>) {
        match update {
            BrowserUpdate::Navigation {
                url,
                title,
                loading,
                back,
                forward,
                error,
            } => {
                if let Some(url) = url.and_then(|url| Url::parse(&url).ok())
                    && matches!(url.scheme(), "http" | "https" | "file")
                    && url.username().is_empty()
                    && url.password().is_none()
                {
                    if self.location.as_ref() != Some(&url) {
                        self.picked = None;
                    }
                    self.location = Some(url);
                    if !self.editing {
                        self.sync_address(cx);
                    }
                }
                self.title = title;
                self.loading = loading;
                self.back = back;
                self.forward = forward;
                self.error = error.map(Into::into);
                cx.emit(BrowserEvent::Changed);
            }
            BrowserUpdate::Selection(result) => {
                self.picking = false;
                match result {
                    Ok(Some(value)) => {
                        self.picked = serde_json::from_str(&value).ok();
                        self.notice = None;
                    }
                    Ok(None) => self.notice = None,
                    Err(error) => {
                        self.notice = Some(format!("Could not pick an element. {error}").into())
                    }
                }
            }
            BrowserUpdate::Capture(result) => match result {
                Ok(png) => self.save_capture(png, "browser-capture.png", cx),
                Err(error) => self.notice = Some(format!("Could not capture page. {error}").into()),
            },
            BrowserUpdate::DraftCapture { text, result } => match result {
                Ok(screenshot) => {
                    self.notice = None;
                    cx.emit(BrowserEvent::AddToChat {
                        text,
                        screenshot: Some(screenshot),
                    });
                }
                Err(error) => self.notice = Some(format!("Could not capture page. {error}").into()),
            },
            BrowserUpdate::RecordingFrame { id, result } => self.recording_frame(id, result, cx),
        }
        cx.notify();
    }

    #[cfg(feature = "dev-control")]
    pub(super) fn debug_navigation(
        &mut self,
        command: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        if let Some(address) = command.strip_prefix("navigate ") {
            self.navigate(address, cx);
        } else if command != "status" {
            let native = self
                .native
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("WebKit view is unavailable"))?;
            match command {
                command if command.starts_with("click ") => {
                    let mut coordinates = command["click ".len()..].split_whitespace();
                    let x = coordinates
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("Missing x coordinate"))?
                        .parse()?;
                    let y = coordinates
                        .next()
                        .ok_or_else(|| anyhow::anyhow!("Missing y coordinate"))?
                        .parse()?;
                    native.dispatch_test_click(x, y)?;
                }
                command if command.starts_with("type ") => {
                    native.dispatch_test_text(&command["type ".len()..])?
                }
                "back" => native.back(),
                "forward" => native.forward(),
                "reload" => native.reload(),
                _ => anyhow::bail!("Unknown browser command"),
            }
        }
        Ok(serde_json::json!({
            "url": self.url(),
            "title": self.title,
            "mounted": self.native.as_ref().is_some_and(|native| native.mounted()),
            "viewport": self.native.as_ref().and_then(|native| native.viewport()),
            "picked": self.picked.as_ref().map(|picked| &picked.selector),
            "floating": self.floating.is_some(),
            "native_id": self.native.as_ref().map(|native| native.debug_identity()),
            "window_level": self.native.as_ref().and_then(|native| native.debug_window_level()),
            "loading": self.loading,
            "back": self.back,
            "forward": self.forward,
            "error": self.error.as_deref(),
        })
        .to_string())
    }

    fn save_capture(&self, bytes: Vec<u8>, name: &str, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_new_path(&self.root, Some(name));
        cx.spawn(async move |view, cx| {
            let capture = match choice.await {
                Ok(Ok(Some(path))) => {
                    let result = cx
                        .background_executor()
                        .spawn(async move { std::fs::write(&path, bytes).map(|()| path) })
                        .await;
                    match result {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(error) => format!("Could not save capture. {error}"),
                    }
                }
                Ok(Err(error)) => format!("Could not save capture. {error}"),
                _ => return,
            };
            let _ = view.update(cx, |view, cx| {
                view.notice = Some(capture.into());
                cx.notify();
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn control(
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        enabled: bool,
        pressed: Option<bool>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        toolbar_button(
            id,
            glyph,
            ButtonSize::Default.rems(),
            IconSize::Small.px(theme),
            pressed,
            theme,
        )
        .tooltip(tooltip(label))
        .when(!enabled, |control| control.opacity(0.35))
        .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
            if enabled {
                run(view, cx);
            }
        }))
        .into_any_element()
    }

    fn toolbar(
        &self,
        address_focused: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let has_page = self.location.is_some() && self.native.is_some();
        let loading = self.loading;
        let picking = self.picking;
        let address_hover = theme.control_hover();
        let address_active = theme.control_active();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base04))
            .px(theme.spacing(DynamicSpacing::Base06))
            .h(theme.panel_toolbar_height())
            .border_b_1()
            .border_color(theme.hairline())
            .child(Self::control(
                "browser-back",
                "arrow-left",
                "Back",
                self.back,
                None,
                |view, _| {
                    if let Some(native) = &view.native {
                        native.back();
                    }
                },
                theme,
                cx,
            ))
            .child(Self::control(
                "browser-forward",
                "arrow-right",
                "Forward",
                self.forward,
                None,
                |view, _| {
                    if let Some(native) = &view.native {
                        native.forward();
                    }
                },
                theme,
                cx,
            ))
            .child(Self::control(
                "browser-reload",
                if loading { "circle-stop" } else { "refresh-cw" },
                if loading { "Stop loading" } else { "Reload" },
                has_page,
                None,
                move |view, _| {
                    if let Some(native) = &view.native {
                        if loading {
                            native.stop();
                        } else {
                            native.reload();
                        }
                    }
                },
                theme,
                cx,
            ))
            .child(
                crate::components::input_frame(address_focused, theme)
                    .id("browser-address-bar")
                    .flex_1()
                    .min_w_0()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .px(theme.spacing(DynamicSpacing::Base06))
                    .when(!address_focused, |bar| {
                        bar.hover(move |s| s.bg(address_hover))
                            .active(move |s| s.bg(address_active))
                    })
                    .cursor_text()
                    .on_click(cx.listener(|panel, _, window, cx| {
                        window.focus(&panel.address.focus_handle(cx), cx);
                    }))
                    .child(icon("globe", IconSize::Small.rems(), theme.controls.ink))
                    .child(div().min_w_0().flex_1().child(self.address.clone())),
            )
            .child(Self::control(
                "browser-pick",
                "scan-search",
                if picking {
                    "Cancel element selection"
                } else {
                    "Pick an element"
                },
                has_page && !loading,
                Some(picking),
                |view, cx| {
                    if let Some(native) = &view.native {
                        if view.picking {
                            native.cancel_pick();
                        } else {
                            view.picking = true;
                            view.picked = None;
                            view.notice = Some(
                                "Select an element on the page. Press Escape to cancel.".into(),
                            );
                            native.pick();
                        }
                        cx.notify();
                    }
                },
                theme,
                cx,
            ))
            .child(Self::control(
                "browser-capture",
                "download",
                "Save screenshot",
                has_page && !loading,
                None,
                |view, _| {
                    if let Some(native) = &view.native {
                        native.capture();
                    }
                },
                theme,
                cx,
            ))
            .child(Self::control(
                "browser-record",
                if self.recording.is_some() {
                    "circle-stop"
                } else {
                    "circle-dot"
                },
                if self.recording.is_some() {
                    "Stop recording"
                } else {
                    "Record as GIF"
                },
                self.recording.is_some() || (has_page && !loading),
                Some(self.recording.is_some()),
                |view, cx| view.toggle_recording(cx),
                theme,
                cx,
            ))
            .child(Self::control(
                "browser-external",
                "globe",
                "Open in default browser",
                self.location.is_some(),
                None,
                |view, cx| {
                    if let Some(location) = &view.location {
                        cx.open_url(location.as_str());
                    }
                },
                theme,
                cx,
            ))
            .child(
                toolbar_button(
                    "browser-floating",
                    if self.floating.is_some() {
                        "panel-right"
                    } else {
                        "corner-up-right"
                    },
                    ButtonSize::Default.rems(),
                    IconSize::Small.px(theme),
                    Some(self.floating.is_some()),
                    theme,
                )
                .tooltip(tooltip(if self.floating.is_some() {
                    "Bring back to panel"
                } else {
                    "Float browser"
                }))
                .on_click(cx.listener(|panel, _: &ClickEvent, window, cx| {
                    panel.toggle_detached(window, cx);
                })),
            )
    }

    fn selection(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let element = self.picked.as_ref()?;
        let location = self.url().unwrap_or_default();
        let context = format!(
            "Selected element on {location}\nSelector: {}\nSize: {} × {}\nText: {}\nHTML:\n{}",
            element.selector, element.width, element.height, element.text, element.html
        );
        let copy = context.clone();
        let capture_context = context.clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap(theme.spacing(DynamicSpacing::Base06))
                .py(theme.spacing(DynamicSpacing::Base06))
                .px(theme.spacing(DynamicSpacing::Base06) * 2.)
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex_1()
                        .truncate_text()
                        .child(element.selector.clone()),
                )
                .child(
                    button("browser-copy-selection", None, "Copy", theme).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        },
                    ),
                )
                .child(
                    button("browser-add-selection", None, "Add to chat", theme).on_click(
                        cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(BrowserEvent::AddToChat {
                                text: context.clone(),
                                screenshot: None,
                            })
                        }),
                    ),
                )
                .child(
                    icon_button("browser-add-selection-image", "file-input", theme)
                        .tooltip(tooltip("Add to chat with a screenshot"))
                        .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                            if let Some(native) = &view.native {
                                view.notice = Some("Capturing this page…".into());
                                native.capture_for_draft(capture_context.clone());
                                cx.notify();
                            }
                        })),
                )
                .child(
                    icon_button("browser-dismiss-selection", "x", theme)
                        .tooltip(tooltip("Dismiss selection"))
                        .on_click(cx.listener(|view, _: &ClickEvent, _, cx| {
                            view.picked = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

impl EventEmitter<BrowserEvent> for BrowserPanel {}

impl Focusable for BrowserPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.address.focus_handle(cx)
    }
}

impl Render for BrowserPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let floating_here = self.floating_in(window);
        if self.floating.is_some() && !floating_here {
            return self.detached_placeholder(&theme, cx);
        }
        if floating_here {
            window.set_window_title(&format!("Browser · {}", self.label()));
        }
        let visible = self.visible || floating_here;
        if visible && self.native.is_none() && crate::native_view::host_view(window).is_some() {
            self.native =
                NativeBrowser::new(self.events.clone(), self.profile_default).map(Rc::new);
            if let Some(native) = &self.native {
                native.set_page_preferences(self.zoom_default, self.appearance_default);
                if let Some(location) = &self.location {
                    self.loading = native.navigate(location);
                }
            }
        }
        let viewport = self.viewport_default;
        let body = if let Some(view) = self.native.clone()
            && visible
            && self.location.is_some()
            && self.error.is_none()
        {
            canvas(
                move |mut bounds, window, _| {
                    if let Some((width, height)) = viewport.size() {
                        let width = bounds.size.width.min(px(width));
                        let height = bounds.size.height.min(px(height));
                        bounds.origin.x += (bounds.size.width - width) / 2.;
                        bounds.origin.y += (bounds.size.height - height) / 2.;
                        bounds.size = gpui::size(width, height);
                    }
                    view.mount(window, bounds);
                },
                |_, _, _, _| {},
            )
            .size_full()
            .into_any_element()
        } else {
            if let Some(view) = &self.native {
                view.hide();
            }
            let message = self.error.clone().unwrap_or_else(|| {
                if self.location.is_some() && visible {
                    "Native browsing is unavailable in this window.".into()
                } else {
                    "Enter a URL or search to open a page.".into()
                }
            });
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(theme.spacing(DynamicSpacing::Base08))
                .text_color(theme.text_muted)
                .child(message)
                .into_any_element()
        };
        let address_focused = self.address.focus_handle(cx).is_focused(window);
        let selection = self.selection(&theme, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.tab_active_background)
            .font_family(theme::UI_FONT_FAMILY)
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text)
            .child(self.toolbar(address_focused, &theme, cx))
            .when(self.loading, |panel| {
                panel.child(
                    div()
                        .px(theme.spacing(DynamicSpacing::Base06))
                        .child(spinner(
                            "browser-loading",
                            IconSize::Small.px(&theme),
                            theme.text_muted,
                        )),
                )
            })
            .when_some(self.notice.clone(), |panel, notice| {
                panel.child(
                    div()
                        .px(theme.spacing(DynamicSpacing::Base06) * 2.)
                        .py(theme.spacing(DynamicSpacing::Base06))
                        .border_b_1()
                        .border_color(theme.hairline())
                        .text_color(theme.text_muted)
                        .child(notice),
                )
            })
            .children(selection)
            .child(
                div()
                    .id("browser-viewport")
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(body),
            )
            .into_any_element()
    }
}

fn address_url(text: &str, engine: BrowserSearchEngine) -> Result<Url, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Err("Enter a URL or search");
    }
    let authority = text.split(['/', '?', '#']).next().unwrap_or_default();
    let local_host = authority == "localhost" || authority.starts_with("localhost:");
    let hostname = !text.contains(char::is_whitespace)
        && (local_host || authority.starts_with('[') || authority.contains('.'));
    let url = if text.contains("://") {
        Url::parse(text).map_err(|_| "Enter a valid address")?
    } else if text.starts_with('/') {
        Url::from_file_path(text).map_err(|_| "Enter a valid local file path")?
    } else if hostname {
        let address =
            Url::parse(&format!("https://{text}")).map_err(|_| "Enter a valid address")?;
        let local = match address.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
            Some(url::Host::Ipv6(ip)) => {
                ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
            }
            Some(url::Host::Domain(host)) => host == "localhost" || host.ends_with(".local"),
            None => false,
        };
        if local {
            Url::parse(&format!("http://{text}")).map_err(|_| "Enter a valid address")?
        } else {
            address
        }
    } else if text.split_once(':').is_some_and(|(scheme, _)| {
        !scheme.is_empty() && scheme.bytes().all(|byte| byte.is_ascii_alphabetic())
    }) {
        return Err("Only HTTP, HTTPS, and local files are supported");
    } else {
        let mut query = Url::parse(engine.endpoint()).expect("search provider URL");
        query.query_pairs_mut().append_pair("q", text);
        query
    };
    if !matches!(url.scheme(), "http" | "https" | "file") {
        return Err("Only HTTP, HTTPS, and local files are supported");
    }
    if url.scheme() == "file" && url.to_file_path().is_err() {
        return Err("File URLs must point to a local path");
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URLs with embedded usernames or passwords are unsupported");
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_field_supports_local_previews_urls_and_searches() {
        assert_eq!(
            address_url("localhost:3000/path", BrowserSearchEngine::default())
                .unwrap()
                .as_str(),
            "http://localhost:3000/path"
        );
        assert_eq!(
            address_url("example.test", BrowserSearchEngine::default())
                .unwrap()
                .as_str(),
            "https://example.test/"
        );
        assert_eq!(
            address_url("/tmp/browser test.html", BrowserSearchEngine::default())
                .unwrap()
                .as_str(),
            "file:///tmp/browser%20test.html"
        );
        assert_eq!(
            address_url("a & b", BrowserSearchEngine::default())
                .unwrap()
                .query(),
            Some("q=a+%26+b")
        );
        let bing = address_url("a & b", BrowserSearchEngine::Bing).unwrap();
        assert_eq!(bing.host_str(), Some("www.bing.com"));
        assert_eq!(bing.query(), Some("q=a+%26+b"));
        assert_eq!(
            address_url("192.168.10.2:5173/dev", BrowserSearchEngine::default())
                .unwrap()
                .as_str(),
            "http://192.168.10.2:5173/dev"
        );
        assert_eq!(
            address_url("example.test:9443/dev", BrowserSearchEngine::default())
                .unwrap()
                .as_str(),
            "https://example.test:9443/dev"
        );
        assert!(address_url(
            "file://remote-host/example.html",
            BrowserSearchEngine::default()
        )
        .is_err());
        assert!(address_url("javascript:alert(1)", BrowserSearchEngine::default()).is_err());
        assert!(address_url(
            "https://user:pass@example.test",
            BrowserSearchEngine::default()
        )
        .is_err());
    }
}
