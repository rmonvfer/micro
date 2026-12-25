mod controls;
mod floating;
mod selector;
mod settings;
#[cfg(feature = "dev-control")]
mod sources;

use crate::theme::{DynamicSpacing, LabelSize};
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    div, img, prelude::*, px, App, Bounds, Context, Entity, FocusHandle, Focusable, Image,
    ImageFormat, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, Point, Render, Subscription, Task, Window,
};

use super::theme::ActiveThemeExt;
use crate::components::button;
use crate::settings::SettingsStore;
use crate::store::{SavedDevice, SavedDevicePlatform, SavedDeviceTarget};
use micro_device::{
    device::{self as device_backend, Device, Platform},
    device_hosts::SshDeviceHost,
};

pub(super) struct DevicePanel {
    devices: Vec<Device>,
    source: Option<SshDeviceHost>,
    missing_source: Option<String>,
    sources: Vec<SshDeviceHost>,
    stopping: std::collections::HashSet<String>,
    stop_error: Option<String>,
    discovery_warnings: Vec<selector::DiscoveryWarning>,
    dismissed_discovery: Vec<selector::DiscoveryWarning>,
    discovery_details: Option<String>,
    _sources: Subscription,
    errors: Vec<String>,
    selected: Option<String>,
    selected_name: Option<String>,
    selected_platform: Option<SavedDevicePlatform>,
    custom_title: Option<String>,
    image: Option<Arc<Image>>,
    dimensions: Option<(u32, u32)>,
    input_dimensions: Option<(u32, u32)>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pressed: Option<(u32, u32)>,
    pointer: Option<device_backend::DevicePointer>,
    pointer_errors: Option<Task<()>>,
    loading: bool,
    task: Option<Task<()>>,
    stream: Option<Task<()>>,
    #[cfg(feature = "dev-control")]
    stream_frame: Option<(u64, u64, &'static str)>,
    boot_poll: Option<Task<()>>,
    focus: FocusHandle,
    floating: Option<floating::FloatingWindow>,
    viewport: Entity<super::device_bezel::DeviceViewport>,
    show_3d: bool,
    mode_explicit: bool,
    keyboard: bool,
    rotation_available: bool,
    hinge: Option<device_backend::HingeState>,
    hinge_task: Option<Task<()>>,
    tools: Option<Entity<super::device_tools::DeviceTools>>,
    tools_visible: bool,
    rail_menu: Option<(controls::RailMenu, Point<Pixels>)>,
    overlay: Option<Entity<super::device_overlay::DeviceOverlay>>,
    show_overlay: bool,
    device_settings: Option<device_backend::tools::Details>,
    settings_task: Option<Task<()>>,
    workspace_wide: bool,
    capture_pending: bool,
    event_log: Entity<super::device_tools::DeviceEventLog>,
    visible: bool,
    enabled: bool,
}

pub(super) struct DeviceStateChanged;
impl gpui::EventEmitter<DeviceStateChanged> for DevicePanel {}

impl DevicePanel {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            devices: Vec::new(),
            source: None,
            missing_source: None,
            sources: SettingsStore::get(cx).ssh_device_hosts.clone(),
            stopping: Default::default(),
            stop_error: None,
            discovery_warnings: Vec::new(),
            dismissed_discovery: Vec::new(),
            discovery_details: None,
            _sources: cx.observe_global::<SettingsStore>(|panel, cx| {
                panel.sync_support(cx);
                let hosts = SettingsStore::get(cx).ssh_device_hosts.clone();
                let sources_changed = panel.sources != hosts;
                panel.sources = hosts;
                if let Some(source) = panel.source.clone() {
                    let updated = SettingsStore::get(cx)
                        .ssh_device_hosts
                        .iter()
                        .find(|host| host.id == source.id)
                        .cloned();
                    if updated.as_ref() != Some(&source) {
                        panel.source = updated;
                        panel.missing_source = panel.source.is_none().then_some(source.id);
                        panel.task = None;
                        panel.stop_pointer(cx);
                        panel.stream = None;
                        panel.boot_poll = None;
                        panel.hinge_task = None;
                        panel.hinge = None;
                        panel.tools = None;
                        panel.tools_visible = false;
                        panel.overlay = None;
                        panel.show_overlay = false;
                        panel.devices.clear();
                        panel.image = None;
                        panel.dimensions = None;
                        panel.input_dimensions = None;
                        panel.discard_mini_player(cx);
                        panel.viewport.update(cx, |viewport, _| viewport.hide());
                        panel.refresh(cx);
                    }
                } else if let Some(id) = &panel.missing_source
                    && let Some(host) = SettingsStore::get(cx)
                        .ssh_device_hosts
                        .iter()
                        .find(|host| &host.id == id)
                        .cloned()
                {
                    panel.source = Some(host);
                    panel.missing_source = None;
                    if panel.visible {
                        panel.refresh(cx);
                    }
                }
                if sources_changed && panel.visible && panel.enabled {
                    panel.refresh(cx);
                }
                cx.notify();
            }),
            errors: Vec::new(),
            selected: None,
            selected_name: None,
            selected_platform: None,
            custom_title: None,
            image: None,
            dimensions: None,
            input_dimensions: None,
            bounds: Rc::new(Cell::new(None)),
            pressed: None,
            pointer: None,
            pointer_errors: None,
            loading: false,
            task: None,
            stream: None,
            #[cfg(feature = "dev-control")]
            stream_frame: None,
            boot_poll: None,
            focus: cx.focus_handle(),
            floating: None,
            viewport: cx.new(super::device_bezel::DeviceViewport::new),
            show_3d: false,
            mode_explicit: false,
            keyboard: false,
            rotation_available: false,
            hinge: None,
            hinge_task: None,
            tools: None,
            tools_visible: false,
            rail_menu: None,
            overlay: None,
            show_overlay: false,
            device_settings: None,
            settings_task: None,
            workspace_wide: false,
            capture_pending: false,
            event_log: cx.new(|_| super::device_tools::DeviceEventLog::default()),
            visible: true,
            enabled: SettingsStore::get(cx).device_support,
        };
        cx.subscribe(
            &panel.viewport,
            |panel, _, event: &super::device_bezel::DeviceInputEvent, cx| {
                panel
                    .event_log
                    .update(cx, |events, cx| events.record(&event.0, cx));
            },
        )
        .detach();
        panel.refresh(cx);
        panel
    }

    #[cfg(feature = "dev-control")]
    pub(crate) fn debug_command(
        &mut self,
        command: &str,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<String> {
        if let Some(args) = command.strip_prefix("scene-pointer ") {
            let mut values = args.split_whitespace();
            let phase = match values.next() {
                Some("down") => 0,
                Some("move") => 1,
                Some("up") => 2,
                _ => anyhow::bail!("Expected down, move or up"),
            };
            let x: f64 = values
                .next()
                .ok_or_else(|| anyhow::anyhow!("Expected x"))?
                .parse()?;
            let y: f64 = values
                .next()
                .ok_or_else(|| anyhow::anyhow!("Expected y"))?
                .parse()?;
            if !(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y) || values.next().is_some() {
                anyhow::bail!("Expected normalized coordinates");
            }
            if !self.viewport.read(cx).debug_pointer(phase, (x, y)) {
                anyhow::bail!("Pointer does not hit the visible device screen");
            }
            return Ok(String::new());
        }
        if let Some(args) = command.strip_prefix("gesture ") {
            let values = args
                .split_whitespace()
                .map(str::parse::<f64>)
                .collect::<Result<Vec<_>, _>>()?;
            if values.len() != 4 || values.iter().any(|value| !(0.0..=1.0).contains(value)) {
                anyhow::bail!("Expected four normalized coordinates");
            }
            if !self
                .viewport
                .read(cx)
                .debug_gesture((values[0], values[1]), (values[2], values[3]))
            {
                anyhow::bail!("Gesture does not hit the visible device screen");
            }
            return Ok(String::new());
        }
        if let Some(id) = command.strip_prefix("source ") {
            let source = if id == "local" {
                None
            } else {
                Some(
                    SettingsStore::get(cx)
                        .ssh_device_hosts
                        .iter()
                        .find(|host| host.id == id)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("SSH device source is not configured"))?,
                )
            };
            self.switch_source(source, cx);
            return Ok(String::new());
        }
        if let Some(id) = command.strip_prefix("select ") {
            let device = self
                .devices
                .iter()
                .find(|device| {
                    device.booted
                        && (device.routing_key() == id
                            || (device.id == id && device.host == self.source))
                })
                .cloned()
                .ok_or_else(|| {
                    anyhow::anyhow!("Device is not running or discovery is incomplete")
                })?;
            self.select(device, cx);
            return Ok(String::new());
        }
        if command == "3d" {
            let device = self
                .devices
                .iter()
                .find(|device| Some(device.routing_key().as_str()) == self.selected.as_deref())
                .ok_or_else(|| anyhow::anyhow!("No device selected"))?;
            if !supports_3d(device, self.hinge) {
                anyhow::bail!("3D is unavailable");
            }
            self.show_3d = true;
            self.mode_explicit = true;
            cx.emit(DeviceStateChanged);
            self.tools_visible = false;
            if let (Some(image), Some(size)) = (&self.image, self.dimensions) {
                self.viewport.update(cx, |viewport, cx| {
                    viewport.set_frame(image, size, self.input_dimensions, cx)
                });
            }
            cx.notify();
            return Ok(String::new());
        }
        if command == "workspace" {
            return Ok(serde_json::json!({"wide":self.workspace_wide,"tools":self.tools_visible,"settings_pending":self.settings_task.is_some(),"appearance":self.device_settings.as_ref().and_then(|settings| settings.appearance.as_ref()),"text_size":self.device_settings.as_ref().and_then(|settings| settings.text_size.as_ref()),"input_available":self.input_dimensions.is_some(),"video_available":self.image.is_some(),"menu":self.rail_menu.map(|(menu, _)| match menu { controls::RailMenu::More => "more", controls::RailMenu::TextSize => "text-size", controls::RailMenu::Rotation => "rotation" })}).to_string());
        }
        if command == "status" {
            let bounds = self.bounds.get().map(|bounds| serde_json::json!({"x":f32::from(bounds.left()), "y":f32::from(bounds.top()), "width":f32::from(bounds.size.width), "height":f32::from(bounds.size.height)}));
            let switch = self.tools.as_ref().and_then(|tools| tools.read(cx).debug_overlay_bounds()).map(|bounds| serde_json::json!({"x":f32::from(bounds.left()),"y":f32::from(bounds.top()),"width":f32::from(bounds.size.width),"height":f32::from(bounds.size.height)}));
            return Ok(serde_json::json!({"overlay":self.show_overlay,"overlay_entity":self.overlay.is_some(),"overlay_switch":switch,"visible":self.visible,"source":self.source.as_ref().map(|host| &host.id),"loading":self.loading,"devices":self.devices.iter().map(|d| serde_json::json!({"id":d.id,"name":d.name,"booted":d.booted})).collect::<Vec<_>>(),"selected":self.selected,"streaming":self.stream.is_some(),"stream_frame":self.stream_frame,"has_frame":self.image.is_some(),"dimensions":self.dimensions,"input_dimensions":self.input_dimensions,"bounds":bounds,"3d":self.show_3d,"floating":self.floating.is_some(),"viewport":self.viewport.read(cx).debug_status(),"tools":self.tools_visible,"errors":self.errors}).to_string());
        }
        anyhow::bail!("Unknown device command")
    }

    fn sync_support(&mut self, cx: &mut Context<Self>) {
        let enabled = SettingsStore::get(cx).device_support;
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            if self.visible {
                self.refresh(cx);
            }
            return;
        }
        self.reset_source_state(false, cx);
    }

    /// Stop active pointer/stream/mini-player state and clear transient device session data.
    pub(super) fn reset_source_state(&mut self, clear_selection: bool, cx: &mut Context<Self>) {
        self.stop_pointer(cx);
        self.task = None;
        self.stream = None;
        self.boot_poll = None;
        self.hinge_task = None;
        self.hinge = None;
        self.tools = None;
        self.tools_visible = false;
        self.overlay = None;
        self.show_overlay = false;
        self.image = None;
        self.dimensions = None;
        self.input_dimensions = None;
        self.bounds.set(None);
        self.pressed = None;
        self.loading = false;
        self.devices.clear();
        self.errors.clear();
        self.discovery_warnings.clear();
        self.dismissed_discovery.clear();
        self.discovery_details = None;
        self.stop_error = None;
        self.rail_menu = None;
        #[cfg(feature = "dev-control")]
        {
            self.stream_frame = None;
        }
        if clear_selection {
            self.selected = None;
            self.selected_name = None;
            self.selected_platform = None;
            self.show_3d = false;
            self.mode_explicit = false;
            self.keyboard = false;
        }
        self.discard_mini_player(cx);
        self.viewport.update(cx, |viewport, cx| {
            viewport.hide();
            if clear_selection {
                viewport.set_device(None, cx);
            }
        });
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
        if !visible {
            self.rail_menu = None;
            self.settings_task = None;
            self.stop_pointer(cx);
            self.discard_mini_player(cx);
            self.overlay = None;
            self.stream = None;
            self.hinge_task = None;
            self.viewport.update(cx, |viewport, _| viewport.hide());
        } else if self.enabled && self.devices.is_empty() && self.task.is_none() {
            self.refresh(cx);
        } else if let Some(device) = self
            .devices
            .iter()
            .find(|device| {
                Some(device.routing_key().as_str()) == self.selected.as_deref() && device.booted
            })
            .cloned()
        {
            self.select(device, cx);
        }
    }

    pub(super) fn selected_device(&self) -> Option<&Device> {
        let key = self.selected.as_deref()?;
        self.devices
            .iter()
            .find(|device| device.routing_key() == key)
    }

    pub(super) fn tab_icon(&self) -> &'static str {
        match self.selected_device().map(|device| &device.platform) {
            Some(Platform::Ios) => "apple",
            Some(Platform::Android) => "android",
            None => "smartphone",
        }
    }

    pub(super) fn tab_title(&self) -> &str {
        self.custom_title
            .as_deref()
            .or(self.selected_name.as_deref())
            .unwrap_or("Device")
    }

    pub(super) fn set_tab_title(&mut self, title: &str, cx: &mut Context<Self>) {
        let title = device_tab_title(title);
        if self.custom_title != title {
            self.custom_title = title;
            cx.emit(DeviceStateChanged);
        }
    }

    pub(super) fn tab_metadata(&self) -> Option<String> {
        self.selected.as_ref()?;
        let host = self
            .source
            .as_ref()
            .map(|host| host.label.as_str())
            .unwrap_or_else(|| {
                if self.missing_source.is_some() {
                    "Device host"
                } else {
                    "Local"
                }
            });
        let version = self
            .selected_device()
            .map(|device| device.version.as_str())
            .or(match self.selected_platform {
                Some(SavedDevicePlatform::Ios) => Some("iOS"),
                Some(SavedDevicePlatform::Android) => Some("Android"),
                None => None,
            });
        Some(version.map_or_else(|| host.to_owned(), |version| format!("{host} · {version}")))
    }

    pub(super) fn saved_state(&self) -> SavedDevice {
        SavedDevice {
            source_id: self
                .source
                .as_ref()
                .map(|host| host.id.clone())
                .or_else(|| self.missing_source.clone()),
            routing_id: self.selected.clone(),
            show_3d: self.show_3d,
            title: self.custom_title.clone(),
            target: self
                .selected_name
                .clone()
                .zip(self.selected_platform)
                .map(|(name, platform)| SavedDeviceTarget { name, platform }),
        }
    }

    pub(super) fn restore_state(&mut self, saved: SavedDevice, cx: &mut Context<Self>) {
        self.task = None;
        self.source = saved.source_id.as_ref().and_then(|id| {
            SettingsStore::get(cx)
                .ssh_device_hosts
                .iter()
                .find(|host| &host.id == id)
                .cloned()
        });
        self.missing_source = saved.source_id.filter(|_| self.source.is_none());
        self.selected = saved.routing_id;
        self.custom_title = saved.title.as_deref().and_then(device_tab_title);
        let target = saved.target.filter(|_| self.selected.is_some());
        self.selected_name = target.as_ref().map(|target| target.name.clone());
        self.selected_platform = target.map(|target| target.platform);
        self.show_3d = saved.show_3d;
        self.mode_explicit = true;
        self.devices.clear();
        if self.visible {
            self.refresh(cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.enabled || !self.visible {
            return;
        }
        self.loading = true;
        let sources = self.sources.clone();
        let routing_id = self.selected.clone();
        let executor = cx.background_executor().clone();
        let jobs = std::iter::once(None)
            .chain(sources.iter().cloned().map(Some))
            .map(|host| {
                executor.spawn(async move {
                    let (devices, errors) = host
                        .as_ref()
                        .map_or_else(device_backend::discover, device_backend::discover_host);
                    let warning = selector::DiscoveryWarning::from_listing(host.as_ref(), errors);
                    (devices, warning)
                })
            })
            .collect::<Vec<_>>();
        self.task = Some(cx.spawn(async move |entity, cx| {
            let mut devices = Vec::new();
            let mut errors = Vec::new();
            for (listed, warnings) in futures::future::join_all(jobs).await {
                devices.extend(listed);
                errors.extend(warnings);
            }
            let _ = entity.update(cx, |panel, cx| {
                if !panel.enabled || panel.sources != sources {
                    return;
                }
                panel.task = None;
                panel.loading = false;
                if panel.selected != routing_id {
                    cx.notify();
                    return;
                }
                panel.devices = devices;
                panel.replace_discovery_warnings(errors);
                if panel.selected.as_ref().is_some_and(|id| {
                    !panel
                        .devices
                        .iter()
                        .any(|device| device.routing_key() == *id && device.booted)
                }) {
                    panel.stop_pointer(cx);
                    panel.stream = None;
                    panel.image = None;
                    panel.dimensions = None;
                    panel.input_dimensions = None;
                    panel.overlay = None;
                    panel.show_overlay = false;
                    panel.tools = None;
                    panel.tools_visible = false;
                    panel.hinge = None;
                    panel.hinge_task = None;
                    panel.viewport.update(cx, |viewport, _| viewport.hide());
                }
                if panel.visible
                    && panel.stream.is_none()
                    && let Some(device) = panel
                        .devices
                        .iter()
                        .find(|device| {
                            Some(device.routing_key().as_str()) == panel.selected.as_deref()
                                && device.booted
                        })
                        .cloned()
                {
                    panel.select(device, cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn select(&mut self, device: Device, cx: &mut Context<Self>) {
        if !self.enabled {
            return;
        }
        let changed = self.selected.as_deref() != Some(device.routing_key().as_str());
        self.stop_pointer(cx);
        if self.selected.as_deref() != Some(device.routing_key().as_str()) {
            self.event_log.update(cx, |events, cx| events.clear(cx));
            self.keyboard = false;
            self.hinge = None;
            self.hinge_task = None;
            self.overlay = None;
            self.show_overlay = false;
            self.tools = None;
            self.tools_visible = false;
            self.device_settings = None;
            self.settings_task = None;
            self.show_3d = false;
            self.mode_explicit = false;
            self.viewport.update(cx, |viewport, _| viewport.hide());
        }
        self.source = device.host.clone();
        self.missing_source = None;
        self.selected = Some(device.routing_key());
        self.selected_name = Some(device.name.clone());
        self.selected_platform = Some(match device.platform {
            Platform::Ios => SavedDevicePlatform::Ios,
            Platform::Android => SavedDevicePlatform::Android,
        });
        if changed {
            cx.emit(DeviceStateChanged);
        }
        self.viewport.update(cx, |viewport, cx| {
            viewport.set_device(Some(device.clone()), cx)
        });
        self.image = None;
        self.dimensions = None;
        self.input_dimensions = None;
        self.stream = None;
        #[cfg(feature = "dev-control")]
        {
            self.stream_frame = None;
        }
        if !device.booted || !self.visible {
            cx.notify();
            return;
        }
        let (pointer, errors) = device_backend::DevicePointer::start(device.clone());
        self.pointer = Some(pointer.clone());
        self.viewport
            .update(cx, |viewport, _| viewport.set_pointer(Some(pointer)));
        let pointer_key = device.routing_key();
        self.pointer_errors = Some(cx.spawn(async move |entity, cx| {
            while let Ok(error) = errors.recv().await {
                let _ = entity.update(cx, |panel, cx| {
                    if panel.selected.as_ref() == Some(&pointer_key) {
                        panel.errors = vec![error];
                        cx.notify();
                    }
                });
            }
        }));
        self.refresh_device_settings(device.clone(), cx);
        if self.show_overlay && !self.tools_visible {
            self.overlay =
                Some(cx.new(|cx| super::device_overlay::DeviceOverlay::new(device.clone(), cx)));
        }
        self.watch_hinge(device.clone(), cx);
        self.rotation_available = device.platform == Platform::Android;
        let key = device.routing_key();
        if device.platform == Platform::Ios {
            let selected = device.clone();
            let key = key.clone();
            let check = cx
                .background_executor()
                .spawn(async move { device_backend::rotation_available(&selected) });
            cx.spawn(async move |entity, cx| {
                let available = check.await;
                let _ = entity.update(cx, |panel, cx| {
                    if panel.selected.as_ref() == Some(&key) {
                        panel.rotation_available = available;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.stream = Some(cx.spawn(async move |entity, cx| {
            let selected = device.clone();
            let initial = cx
                .background_executor()
                .spawn(async move {
                    let data = device_backend::screen(&selected)?;
                    let size =
                        png_size(&data).ok_or("The device returned an invalid screen image")?;
                    let input = device_backend::logical_size(&selected, size);
                    Ok::<_, String>((data, size, input))
                })
                .await;
            if let Ok((data, size, input)) = initial {
                let _ = entity.update(cx, |panel, cx| {
                    if panel.selected.as_ref() != Some(&key) {
                        return;
                    }
                    panel.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, data)));
                    panel.dimensions = Some(size);
                    match input {
                        Ok(dimensions) => panel.input_dimensions = Some(dimensions),
                        Err(error) => {
                            panel.errors = vec![format!("Screen controls unavailable: {error}")]
                        }
                    }
                    if panel.show_3d
                        && let Some(image) = &panel.image
                    {
                        panel.viewport.update(cx, |viewport, cx| {
                            viewport.set_frame(image, size, panel.input_dimensions, cx)
                        });
                    }
                    cx.notify();
                });
            }
            loop {
                let selected = device.clone();
                let started = cx
                    .background_executor()
                    .spawn(async move { device_backend::start_stream(&selected) })
                    .await;
                let (stream, mut output) = match started {
                    Ok(stream) => stream,
                    Err(error) => {
                        if entity
                            .update(cx, |panel, cx| {
                                if panel.selected.as_ref() != Some(&key) {
                                    return;
                                }
                                panel.errors =
                                    vec![format!("Could not start device stream: {error}")];
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                        cx.background_executor().timer(Duration::from_secs(3)).await;
                        continue;
                    }
                };
                let mut input_size = None;
                loop {
                    let frame = cx
                        .background_executor()
                        .spawn(async move {
                            let result = output.next_frame();
                            (result, output)
                        })
                        .await;
                    output = frame.1;
                    let data = match frame.0 {
                        Ok(data) => data,
                        Err(error) => {
                            let _ = entity.update(cx, |panel, cx| {
                                if panel.selected.as_ref() != Some(&key) {
                                    return;
                                }
                                panel.errors = vec![format!("Device stream stopped: {error}")];
                                cx.notify();
                            });
                            break;
                        }
                    };
                    let Some(size) = png_size(&data) else {
                        continue;
                    };
                    let input = if input_size == Some(size) {
                        None
                    } else {
                        let selected = device.clone();
                        Some(
                            cx.background_executor()
                                .spawn(async move { device_backend::logical_size(&selected, size) })
                                .await,
                        )
                    };
                    if entity
                        .update(cx, |panel, cx| {
                            if panel.selected.as_ref() != Some(&key) {
                                return;
                            }
                            #[cfg(feature = "dev-control")]
                            {
                                use std::hash::Hasher as _;
                                let mut hash = std::collections::hash_map::DefaultHasher::new();
                                hash.write(&data);
                                let sequence =
                                    panel.stream_frame.map_or(1, |(number, _, _)| number + 1);
                                panel.stream_frame =
                                    Some((sequence, hash.finish(), output.transport()));
                            }
                            panel.image = Some(Arc::new(Image::from_bytes(ImageFormat::Png, data)));
                            panel.dimensions = Some(size);
                            if let Some(input) = input {
                                match input {
                                    Ok(dimensions) => {
                                        panel.input_dimensions = Some(dimensions);
                                        panel.errors.clear();
                                    }
                                    Err(error) => {
                                        panel.input_dimensions = None;
                                        panel.errors =
                                            vec![format!("Screen controls unavailable: {error}")];
                                    }
                                }
                                input_size = Some(size);
                            }
                            if panel.show_3d
                                && let Some(image) = &panel.image
                            {
                                panel.viewport.update(cx, |viewport, cx| {
                                    viewport.set_frame(image, size, panel.input_dimensions, cx)
                                });
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                drop(stream);
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
        cx.notify();
    }

    fn stop_pointer(&mut self, cx: &mut Context<Self>) {
        if let Some(pointer) = self.pointer.take() {
            pointer.cancel();
        }
        self.pressed = None;
        self.pointer_errors = None;
        self.viewport
            .update(cx, |viewport, _| viewport.set_pointer(None));
    }

    fn watch_hinge(&mut self, device: Device, cx: &mut Context<Self>) {
        self.hinge_task = None;
        if device.is_android_hardware() {
            return;
        }
        let key = device.routing_key();
        self.hinge_task = Some(cx.spawn(async move |entity, cx| loop {
            let current = device.clone();
            let result = cx
                .background_executor()
                .spawn(async move { device_backend::hinge(&current) })
                .await;
            let supported = result.as_ref().is_ok_and(Option::is_some);
            let ok = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() != Some(&key) {
                    return;
                }
                let first_reading = panel.hinge.is_none() && supported;
                panel.hinge = result.ok().flatten();
                if first_reading
                    && !panel.mode_explicit
                    && device.frame_model == device_backend::FrameModel::IPhoneDuo
                {
                    panel.show_3d = true;
                    cx.emit(DeviceStateChanged);
                }
                let angle = panel.hinge.map(|hinge| hinge.angle);
                panel.viewport.update(cx, |viewport, cx| {
                    viewport.set_hinge(angle, cx);
                    if !supports_3d(&device, panel.hinge) {
                        viewport.hide();
                    }
                });
                cx.notify();
            });
            if ok.is_err() || !supported {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(3)).await;
        }));
    }

    fn change_hinge(&mut self, device: Device, angle: f32, cx: &mut Context<Self>) {
        let id = device.routing_key();
        let job = cx
            .background_executor()
            .spawn(async move { device_backend::set_hinge(&device, angle) });
        cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() != Some(&id) {
                    return;
                }
                match result {
                    Ok(hinge) => {
                        panel.hinge = Some(hinge);
                        panel
                            .viewport
                            .update(cx, |viewport, cx| viewport.set_hinge(Some(hinge.angle), cx));
                    }
                    Err(error) => panel.errors = vec![error],
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn boot_device(&mut self, device: Device, cx: &mut Context<Self>) {
        if self.boot_poll.is_some() {
            return;
        }
        let key = device.routing_key();
        self.select(device.clone(), cx);
        self.errors.clear();
        let executor = cx.background_executor().clone();
        self.boot_poll = Some(cx.spawn(async move |entity, cx| {
            let booting = device.clone();
            let boot_error = executor
                .spawn(async move { device_backend::boot(&booting) })
                .await
                .err();
            let error = if let Some(error) = boot_error {
                error
            } else {
                for _ in 0..30 {
                    executor.timer(Duration::from_secs(2)).await;
                    let booting = device.clone();
                    let found = executor
                        .spawn(async move {
                            let (devices, _) = booting.host.as_ref().map_or_else(
                                device_backend::discover,
                                device_backend::discover_host,
                            );
                            devices.into_iter().find(|candidate| {
                                selector::started_device_matches(&booting, candidate)
                            })
                        })
                        .await;
                    if let Some(ready) = found {
                        let _ = entity.update(cx, |panel, cx| {
                            if !panel.enabled || panel.selected.as_ref() != Some(&key) {
                                return;
                            }
                            panel.boot_poll = None;
                            panel.devices.retain(|entry| {
                                entry.routing_key() != key
                                    && entry.routing_key() != ready.routing_key()
                            });
                            panel.devices.push(ready.clone());
                            panel.select(ready, cx);
                        });
                        return;
                    }
                }
                format!(
                    "{} did not finish starting. Refresh devices to try again.",
                    device.name
                )
            };
            let _ = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() == Some(&key) {
                    panel.boot_poll = None;
                    panel.errors = vec![error];
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn save_screen(&mut self, device: Device, cx: &mut Context<Self>) {
        if self.capture_pending {
            return;
        }
        self.capture_pending = true;
        let directory = crate::store::home_dir().unwrap_or_else(std::env::temp_dir);
        let choice = cx.prompt_for_new_path(&directory, Some("device-screen.png"));
        cx.spawn(async move |panel, cx| {
            let result = match choice.await {
                Ok(Ok(Some(path))) => {
                    cx.background_executor()
                        .spawn(async move {
                            let bytes =
                                device_backend::screen(&device).map_err(anyhow::Error::msg)?;
                            std::fs::write(path, bytes).map_err(anyhow::Error::from)
                        })
                        .await
                }
                Ok(Ok(None)) => Ok(()),
                Ok(Err(error)) => Err(error),
                Err(error) => Err(error.into()),
            };
            let _ = panel.update(cx, |panel, cx| {
                panel.capture_pending = false;
                cx.notify();
            });
            if let Err(error) = result {
                cx.update(|cx| crate::toast::error("Could not save screen", error.to_string(), cx));
            }
        })
        .detach();
    }

    fn action(
        &mut self,
        device: Device,
        action: fn(&Device) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let key = device.routing_key();
        let job = cx
            .background_executor()
            .spawn(async move { action(&device) });
        self.task = Some(cx.spawn(async move |entity, cx| {
            let result = job.await;
            let _ = entity.update(cx, |panel, cx| {
                if panel.selected.as_ref() != Some(&key) {
                    return;
                }
                if let Err(error) = result {
                    panel.boot_poll = None;
                    panel.errors = vec![error];
                    cx.notify();
                } else {
                    panel.refresh(cx);
                }
            });
        }));
    }

    fn coordinate(&self, point: Point<Pixels>, clamp: bool) -> Option<(u32, u32)> {
        let bounds = self.bounds.get()?;
        let (width, height) = self.input_dimensions?;
        if !clamp && !bounds.contains(&point) {
            return None;
        }
        let (screen_width, screen_height) = self.dimensions?;
        let host_width: f32 = bounds.size.width.into();
        let host_height: f32 = bounds.size.height.into();
        let (fitted_width, fitted_height) = fit_device_frame(
            screen_width as f32 / screen_height as f32,
            host_width,
            host_height,
            0.,
        );
        if fitted_width <= 0. || fitted_height <= 0. {
            return None;
        }
        let x_offset = px((host_width - fitted_width) / 2.);
        let y_offset = px((host_height - fitted_height) / 2.);
        let x = (point.x - bounds.left() - x_offset) / px(fitted_width);
        let y = (point.y - bounds.top() - y_offset) / px(fitted_height);
        if !clamp && (!(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y)) {
            return None;
        }
        Some((
            ((x.clamp(0., 1.) * width as f32) as u32).min(width - 1),
            ((y.clamp(0., 1.) * height as f32) as u32).min(height - 1),
        ))
    }

    fn finish_gesture(&mut self, start: (u32, u32), end: (u32, u32), cx: &mut Context<Self>) {
        let Some(device) = self
            .devices
            .iter()
            .find(|device| Some(device.routing_key().as_str()) == self.selected.as_deref())
            .cloned()
        else {
            return;
        };
        if device.platform == Platform::Ios {
            let summary = if start.0.abs_diff(end.0) + start.1.abs_diff(end.1) < 8 {
                format!("Tap {}, {}", end.0, end.1)
            } else {
                format!("Drag {}, {} → {}, {}", start.0, start.1, end.0, end.1)
            };
            self.event_log
                .update(cx, |events, cx| events.record(&summary, cx));
        }
        if let Some(pointer) = &self.pointer {
            pointer.send(device_backend::PointerPhase::Up, end.0, end.1);
        }
    }
}

pub(super) fn fit_device_frame(
    aspect: f32,
    width: f32,
    height: f32,
    right_inset: f32,
) -> (f32, f32) {
    let available = (width - right_inset).max(0.);
    if available == 0. || height <= 0. || aspect <= 0. {
        return (0., 0.);
    }
    let by_height = height * aspect;
    if by_height <= available {
        (by_height, height)
    } else {
        (available, available / aspect)
    }
}

fn supports_3d(device: &Device, hinge: Option<device_backend::HingeState>) -> bool {
    device.frame_model != device_backend::FrameModel::IPhoneDuo || hinge.is_some()
}

fn supports_magic_keyboard(device: &Device) -> bool {
    device.platform == Platform::Ios
        && device.frame_model == device_backend::FrameModel::IPadPro13M5
}

fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

fn device_tab_title(value: &str) -> Option<String> {
    let title = value.trim();
    (!title.is_empty()).then(|| title.to_owned())
}

impl Focusable for DevicePanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for DevicePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if !self.enabled {
            return div()
                .flex()
                .flex_col()
                .gap(theme.spacing(DynamicSpacing::Base08))
                .p(theme.spacing(DynamicSpacing::Base12))
                .text_color(theme.text)
                .child("Devices are turned off.")
                .child(
                    div().child(
                        button("enable-devices", None, "Turn on devices", &theme)
                            .debug_selector(|| "enable-devices".into())
                            .on_click(|_, _, cx| {
                                SettingsStore::update(cx, |settings| settings.device_support = true)
                            }),
                    ),
                )
                .into_any_element();
        }
        if self.floating.is_some() && !self.floating_in(window) {
            return self.floating_placeholder(&theme, cx);
        }
        let selected = self.selected_device().cloned();
        if selected.as_ref().is_none_or(|device| !device.booted) {
            return self.render_selector(&theme, cx);
        }
        let show_3d = self.show_3d
            && selected
                .as_ref()
                .is_some_and(|device| supports_3d(device, self.hinge));
        let _ = window;
        if let Some(overlay) = &self.overlay {
            overlay.update(cx, |overlay, cx| {
                overlay.set_size(self.input_dimensions, self.dimensions, cx)
            });
        }

        let frame = self.image.clone().zip(self.dimensions).map(|(image, _)| {
            let measured = self.bounds.clone();
            div()
                .on_children_prepainted(move |children, _, _| {
                    measured.set(children.first().copied())
                })
                .id("device-screen")
                .size_full()
                .min_h_0()
                .overflow_hidden()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|panel, event: &MouseDownEvent, window, cx| {
                        window.focus(&panel.focus, cx);
                        panel.pressed = panel.coordinate(event.position, false);
                        if let (Some((x, y)), Some(pointer)) = (panel.pressed, &panel.pointer) {
                            pointer.send(device_backend::PointerPhase::Down, x, y);
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|panel, event: &MouseUpEvent, _, cx| {
                        if let Some(start) = panel.pressed.take() {
                            let end = panel.coordinate(event.position, true).unwrap_or(start);
                            panel.finish_gesture(start, end, cx);
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|panel, event: &MouseUpEvent, _, cx| {
                        if let Some(start) = panel.pressed.take() {
                            let end = panel.coordinate(event.position, true).unwrap_or(start);
                            panel.finish_gesture(start, end, cx);
                        }
                    }),
                )
                .relative()
                .child(
                    img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .children(self.overlay.clone())
        });
        let active_device = selected.clone();
        let controls = selected
            .filter(|device| device.booted)
            .map(|device| self.render_controls(device, &theme, cx));
        let show_tools_instead = self.tools_visible && !self.workspace_wide;
        let show_tools_beside = self.tools_visible && self.workspace_wide;
        let overlay_tools = show_tools_instead.then(|| self.render_tools_panel(&theme, cx));
        let side_tools = show_tools_beside.then(|| self.render_tools_panel(&theme, cx));
        let entity = cx.entity().downgrade();
        div()
            .track_focus(&self.focus)
            .on_mouse_move(cx.listener(|panel, event: &MouseMoveEvent, _, _| {
                if panel.pressed.is_some()
                    && let (Some((x, y)), Some(pointer)) =
                        (panel.coordinate(event.position, true), &panel.pointer)
                {
                    pointer.send(device_backend::PointerPhase::Move, x, y);
                }
            }))
            .on_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if !panel.focus.is_focused(window) {
                    return;
                }
                let Some(device) = panel
                    .devices
                    .iter()
                    .find(|device| {
                        Some(device.routing_key().as_str()) == panel.selected.as_deref()
                            && device.booted
                    })
                    .cloned()
                else {
                    return;
                };
                if panel.rail_menu.is_some() {
                    if event.keystroke.key == "escape" {
                        panel.rail_menu = None;
                        cx.notify();
                    }
                    return;
                }
                let key = event.keystroke.key.clone();
                let text = if event.keystroke.modifiers.platform {
                    if key != "v" {
                        return;
                    }
                    cx.read_from_clipboard().and_then(|item| item.text())
                } else {
                    event.keystroke.key_char.clone()
                };
                if device.platform == Platform::Ios {
                    let summary = if text.is_some() {
                        "Type text".to_owned()
                    } else {
                        format!("Key {key}")
                    };
                    panel
                        .event_log
                        .update(cx, |events, cx| events.record(&summary, cx));
                }
                let job = cx
                    .background_executor()
                    .spawn(async move { device_backend::keyboard(&device, &key, text.as_deref()) });
                cx.spawn(async move |entity, cx| {
                    if let Err(error) = job.await {
                        let _ = entity.update(cx, |panel, cx| {
                            panel.errors = vec![error];
                            cx.notify();
                        });
                    }
                })
                .detach();
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .size_full()
            .text_color(theme.text)
            .children(self.errors.iter().map(|error| {
                div()
                    .px(theme.spacing(DynamicSpacing::Base12))
                    .py(theme.spacing(DynamicSpacing::Base08))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .bg(theme.error_surface())
                    .text_color(theme.error())
                    .text_size(LabelSize::Small.rems())
                    .child(error.clone())
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .on_children_prepainted(move |children, window, cx| {
                        let width: f32 = children
                            .iter()
                            .map(|bounds| f32::from(bounds.size.width))
                            .sum();
                        let wide = width >= 700.;
                        if let Some(panel) = entity.upgrade()
                            && panel.read(cx).workspace_wide != wide
                        {
                            window.on_next_frame(move |_, cx| {
                                panel.update(cx, |panel, cx| {
                                    panel.workspace_wide = wide;
                                    cx.notify();
                                });
                            });
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .when(self.image.is_none() && !show_tools_instead, |content| {
                                let device = active_device.clone();
                                content.child(
                                    div()
                                        .size_full()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(theme.spacing(DynamicSpacing::Base08))
                                        .child(
                                            device
                                                .as_ref()
                                                .map(|device| device.name.clone())
                                                .unwrap_or_default(),
                                        )
                                        .child(
                                            div()
                                                .text_size(LabelSize::Small.rems())
                                                .text_color(theme.text_muted)
                                                .child(if self.errors.is_empty() {
                                                    "Connecting video…"
                                                } else {
                                                    "Stream failed."
                                                }),
                                        )
                                        .when(!self.errors.is_empty(), |view| {
                                            view.child(
                                                button(
                                                    "reconnect-device",
                                                    None,
                                                    "Reconnect",
                                                    &theme,
                                                )
                                                .on_click(cx.listener(move |panel, _, _, cx| {
                                                    if let Some(device) = device.clone() {
                                                        panel.errors.clear();
                                                        panel.select(device, cx);
                                                    }
                                                })),
                                            )
                                        }),
                                )
                            })
                            .when(show_tools_instead, |content| {
                                content.children(overlay_tools)
                            })
                            .when(
                                !show_tools_instead
                                    && self.rail_menu.is_none()
                                    && show_3d
                                    && self.image.is_some(),
                                |content| {
                                    content.child(div().size_full().child(self.viewport.clone()))
                                },
                            )
                            .when_some(
                                frame.filter(|_| !show_3d && !show_tools_instead),
                                |content, frame| content.child(frame),
                            ),
                    )
                    .children(controls)
                    .when(show_tools_beside, |row| {
                        row.child(
                            div()
                                .w(px(288.))
                                .h_full()
                                .flex_none()
                                .border_l_1()
                                .border_color(theme.hairline())
                                .children(side_tools),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_device_round_trips_with_existing_device_tab() {
        let panel = crate::store::ThreadPanelState {
            tabs: vec![crate::store::SavedSurface::Devices],
            device: Some(SavedDevice {
                source_id: Some("host-1".into()),
                routing_id: Some("ssh:6:host-1:serial".into()),
                show_3d: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let json = serde_json::to_string(&panel).unwrap();
        assert_eq!(
            serde_json::from_str::<crate::store::ThreadPanelState>(&json).unwrap(),
            panel
        );
        let older: crate::store::ThreadPanelState =
            serde_json::from_str(r#"{"tabs":["devices"]}"#).unwrap();
        assert_eq!(older.tabs, vec![crate::store::SavedSurface::Devices]);
        assert!(older.device.is_none());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn missing_saved_source_keeps_selection_without_discovering_local_devices() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        panel.update(cx, |panel, cx| {
            panel.set_visible(false, cx);
            let saved = SavedDevice {
                source_id: Some("absent".into()),
                routing_id: Some("ssh:6:absent:device".into()),
                show_3d: true,
                ..Default::default()
            };
            panel.restore_state(saved.clone(), cx);
            assert_eq!(panel.saved_state(), saved);
            assert!(panel.task.is_none());
            assert!(panel.devices.is_empty());
            assert!(panel.stream.is_none());
            panel.refresh(cx);
            assert!(panel.task.is_none());
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn removing_source_preserves_device_choice() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        let host = SshDeviceHost {
            id: "host-1".into(),
            label: "Host".into(),
            target: "example.test".into(),
            port: None,
            identity_file: None,
            config_file: None,
        };
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
            SettingsStore::update(cx, |settings| settings.ssh_device_hosts.push(host.clone()));
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        let saved = SavedDevice {
            source_id: Some(host.id.clone()),
            routing_id: Some("ssh:6:host-1:device".into()),
            show_3d: true,
            ..Default::default()
        };
        panel.update(cx, |panel, cx| {
            panel.set_visible(false, cx);
            panel.restore_state(saved.clone(), cx);
        });
        cx.update(|_, cx| SettingsStore::update(cx, |settings| settings.ssh_device_hosts.clear()));
        cx.run_until_parked();
        panel.update(cx, |panel, _| {
            assert_eq!(panel.saved_state(), saved);
            assert!(panel.source.is_none());
            assert_eq!(panel.missing_source.as_deref(), Some("host-1"));
            assert!(panel.stream.is_none());
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn master_switch_suspends_open_panel_and_preserves_selection() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        panel.update(cx, |panel, cx| {
            panel.selected = Some("saved-device".into());
            panel.show_3d = true;
            panel.mode_explicit = true;
            assert!(!panel.enabled);
            assert!(panel.task.is_none());
            panel.refresh(cx);
            assert!(panel.task.is_none());
        });
        cx.run_until_parked();
        let enable = cx.debug_bounds("enable-devices").unwrap();
        cx.simulate_click(enable.center(), gpui::Modifiers::default());
        panel.update(cx, |panel, cx| {
            assert!(panel.enabled);
            assert_eq!(panel.selected.as_deref(), Some("saved-device"));
            panel.stream = Some(cx.spawn(async |_, _| std::future::pending::<()>().await));
            panel.hinge_task = Some(cx.spawn(async |_, _| std::future::pending::<()>().await));
            SettingsStore::update(cx, |settings| settings.device_support = false);
        });
        panel.update(cx, |panel, cx| {
            assert!(!panel.enabled);
            assert!(!panel.loading);
            assert!(panel.task.is_none());
            assert!(panel.stream.is_none());
            assert!(panel.hinge_task.is_none());
            assert!(panel.devices.is_empty());
            assert!(panel.visible);
            assert!(panel.show_3d);
            assert_eq!(panel.selected.as_deref(), Some("saved-device"));
            panel.refresh(cx);
            assert!(panel.task.is_none());
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    #[ignore = "requires an explicitly designated disposable Android emulator"]
    fn disposable_android_panel_selects_and_hides_the_device() {
        let id = std::env::var("MICRO_DEVICE_QA_ID")
            .expect("set MICRO_DEVICE_QA_ID to a disposable emulator");
        assert!(id.starts_with("emulator-"));
        let device = device_backend::discover()
            .0
            .into_iter()
            .find(|device| device.id == id && device.booted)
            .expect("disposable emulator not found");
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
            SettingsStore::update(cx, |settings| settings.device_support = true);
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        panel.update(cx, |panel, cx| {
            panel.task = None;
            panel.devices = vec![device];
            panel.loading = false;
            panel.errors.clear();
            cx.notify();
        });
        panel.update(cx, |panel, cx| {
            let device = panel.devices[0].clone();
            panel.select(device, cx);
            assert_eq!(panel.selected.as_deref(), Some(id.as_str()));
            assert!(panel.stream.is_some());
            SettingsStore::update(cx, |settings| settings.device_support = false);
        });
        panel.update(cx, |panel, cx| {
            assert!(panel.stream.is_none());
            assert_eq!(panel.selected.as_deref(), Some(id.as_str()));
            SettingsStore::update(cx, |settings| settings.device_support = true);
        });
        panel.update(cx, |panel, cx| {
            assert!(panel.enabled);
            assert_eq!(panel.selected.as_deref(), Some(id.as_str()));
            assert!(
                panel.task.is_some(),
                "the open panel should discover the selected device again"
            );
            panel.task = None;
            panel.set_visible(false, cx);
            assert!(panel.stream.is_none());
        });
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn empty_device_panel_shows_an_actionable_empty_state() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
            SettingsStore::update(cx, |settings| settings.device_support = true);
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        panel.update(cx, |panel, cx| {
            panel.task = None;
            panel.loading = false;
            panel.devices.clear();
            panel.errors.clear();
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-empty").is_some());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn picker_groups_running_devices_first_and_only_stops_virtual_devices() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            crate::theme::init(cx);
        });
        let (panel, cx) = app.add_window_view(|_, cx| DevicePanel::new(cx));
        panel.update(cx, |panel, cx| {
            panel.enabled = true;
            panel.devices = [
                ("avd:Early", "A Emulator", Platform::Android, false),
                ("usb-phone", "Physical Phone", Platform::Android, true),
                ("stopped-ios", "A iPhone", Platform::Ios, false),
                ("running-ios", "Z iPhone", Platform::Ios, true),
            ]
            .into_iter()
            .map(|(id, name, platform, booted)| Device {
                id: id.into(),
                name: name.into(),
                version: "Runtime".into(),
                platform,
                frame_model: device_backend::FrameModel::Generic,
                booted,
                host: None,
            })
            .collect();
            cx.notify();
        });
        cx.run_until_parked();
        let mut previous = px(0.);
        for selector in [
            "device-row-running-ios",
            "device-row-stopped-ios",
            "device-row-usb-phone",
            "device-row-avd:Early",
        ] {
            let row = cx.debug_bounds(selector).unwrap();
            assert!(row.top() > previous);
            previous = row.top();
        }
        assert!(cx.debug_bounds("device-stop-running-ios").is_some());
        assert!(cx.debug_bounds("device-stop-stopped-ios").is_none());
        assert!(cx.debug_bounds("device-stop-usb-phone").is_none());
        assert!(cx.debug_bounds("stop-all-devices").is_some());
        assert!(cx.debug_bounds("refresh-devices").is_some());
        let viewport = cx.debug_bounds("device-picker-list").unwrap();
        let content = cx.debug_bounds("device-picker-content").unwrap();
        assert_eq!(content.top(), viewport.top() + px(32.));
        assert_eq!(content.size.width, px(576.));
        let ios = cx.debug_bounds("device-group-iOS Simulators").unwrap();
        let running = cx.debug_bounds("device-row-running-ios").unwrap();
        let stopped = cx.debug_bounds("device-row-stopped-ios").unwrap();
        assert_eq!(running.top(), ios.top() + px(1.));
        assert_eq!(stopped.top(), running.bottom());
        assert_eq!(stopped.bottom(), ios.bottom() - px(1.));

        let warning =
            selector::DiscoveryWarning::from_listing(None, vec!["adb: unavailable".into()])
                .unwrap();
        panel.update(cx, |panel, cx| {
            panel.replace_discovery_warnings(vec![warning.clone()]);
            panel.errors = vec!["Device could not open".into()];
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-warning-retry").is_some());
        let details = cx.debug_bounds("device-warning-details").unwrap();
        cx.simulate_click(details.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("device-warning-detail").is_some());
        let dismiss = cx.debug_bounds("device-warning-dismiss").unwrap();
        cx.simulate_click(dismiss.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("device-discovery-warning").is_none());
        let dismiss_error = cx.debug_bounds("dismiss-device-error").unwrap();
        cx.simulate_click(dismiss_error.center(), gpui::Modifiers::default());
        assert!(cx.debug_bounds("dismiss-device-error").is_none());
        panel.update(cx, |panel, cx| {
            panel.replace_discovery_warnings(vec![warning.clone()]);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-discovery-warning").is_none());
        panel.update(cx, |panel, cx| {
            panel.replace_discovery_warnings(vec![]);
            panel.replace_discovery_warnings(vec![warning]);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("device-discovery-warning").is_some());
    }

    #[test]
    fn opening_an_avd_matches_its_running_emulator_serial() {
        let mut avd = Device {
            id: "avd:Pixel_9".into(),
            name: "Pixel 9".into(),
            version: "Android".into(),
            platform: Platform::Android,
            frame_model: device_backend::FrameModel::Generic,
            booted: false,
            host: None,
        };
        let mut ready = Device {
            id: "emulator-5554".into(),
            booted: true,
            ..avd.clone()
        };
        assert!(selector::started_device_matches(&avd, &ready));
        ready.id = "physical-phone".into();
        assert!(!selector::started_device_matches(&avd, &ready));
        ready.id = "emulator-5554".into();
        avd.name = "Pixel 8".into();
        assert!(!selector::started_device_matches(&avd, &ready));
    }

    #[test]
    fn device_frame_fits_both_dimensions_and_reserves_the_rail() {
        assert_eq!(fit_device_frame(0.5, 400., 600., 40.), (300., 600.));
        assert_eq!(fit_device_frame(0.5, 200., 600., 40.), (160., 320.));
        assert_eq!(fit_device_frame(0.5, 20., 600., 40.), (0., 0.));
        assert_eq!(fit_device_frame(2., 1200., 500., 40.), (1000., 500.));
    }

    #[test]
    fn keyboard_attachment_matches_only_the_supported_ipad() {
        let mut device = Device {
            id: "test".into(),
            frame_model: device_backend::FrameModel::IPadPro13M5,
            name: "Writing desk".into(),
            host: None,
            version: "test".into(),
            platform: Platform::Ios,
            booted: true,
        };
        assert!(supports_magic_keyboard(&device));
        device.frame_model = device_backend::FrameModel::Generic;
        assert!(!supports_magic_keyboard(&device));
        device.frame_model = device_backend::FrameModel::IPadPro13M5;
        device.platform = Platform::Android;
        assert!(!supports_magic_keyboard(&device));
    }

    #[test]
    fn screen_dimensions_are_read_from_png_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(1170u32.to_be_bytes());
        png.extend(2532u32.to_be_bytes());
        assert_eq!(png_size(&png), Some((1170, 2532)));
        assert_eq!(png_size(b"not a png"), None);
        png[16..20].fill(0);
        assert_eq!(png_size(&png), None);
    }
}
