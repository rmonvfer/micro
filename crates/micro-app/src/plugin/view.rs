//! One view a plugin draws: its retained tree, and the state the native controls in it keep.

use super::render;
use super::tree::Tree;
use gpui::{
    div, prelude::*, AnyElement, Context, Entity, EventEmitter, IntoElement, ScrollHandle, Window,
};
use micro_extensions::{GuiPatch, Host};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a view tells whoever holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginViewEvent {
    /// The title or badge the view wants on its tab changed.
    TitleChanged,
    /// The view failed, or recovered.
    ErrorChanged,
}

/// Why a view cannot be drawn right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewError {
    pub message: String,
    pub detail: Option<String>,
}

/// A text control whose buffer micro owns, so typing never waits on the plugin.
pub(crate) struct InputState {
    pub entity: Entity<crate::text_input::TextInput>,
    /// The newest version of the text this side has seen, from the plugin or from the person.
    pub version: u64,
    pub _subscription: gpui::Subscription,
}

/// Where tests (and nothing else) can watch the events a view sends.
pub type EventTap = tokio::sync::mpsc::UnboundedSender<(u64, Vec<Value>)>;

pub struct PluginView {
    pub(crate) instance_id: String,
    pub(crate) tree: Tree,
    host: Option<Arc<Host>>,
    pub(crate) title: Option<String>,
    pub(crate) badge: Option<String>,
    pub(crate) error: Option<ViewError>,
    /// Text controls by node id.
    pub(crate) inputs: HashMap<u64, InputState>,
    /// Menus and pickers that are open, by node id.
    pub(crate) open: HashSet<u64>,
    /// Scrolling lists and panes, by node id.
    pub(crate) scrolls: HashMap<u64, ScrollHandle>,
    /// Which groups and sections the person collapsed, by node id.
    pub(crate) collapsed: HashSet<u64>,
    /// Tabs the person chose, by node id, where the plugin did not say.
    pub(crate) tab_choice: HashMap<u64, String>,
    /// What the plugin's `value` was when the person chose a tab, to tell when it has answered.
    pub(crate) tab_seen: HashMap<u64, Option<String>>,
    /// How far each split's first pane reaches, by node id.
    pub(crate) split_ratio: HashMap<u64, f32>,
    /// Composers showing their preview, by node id.
    pub(crate) previews: HashSet<u64>,
    event_tap: Option<EventTap>,
}

impl EventEmitter<PluginViewEvent> for PluginView {}

#[allow(dead_code)]
impl PluginView {
    /// A view with nothing drawn yet. `host` is where its events go; a view with none (in a test)
    /// drops them.
    pub fn new(instance_id: impl Into<String>, host: Option<Arc<Host>>) -> Self {
        PluginView {
            instance_id: instance_id.into(),
            tree: Tree::default(),
            host,
            title: None,
            badge: None,
            error: None,
            inputs: HashMap::new(),
            open: HashSet::new(),
            scrolls: HashMap::new(),
            collapsed: HashSet::new(),
            tab_choice: HashMap::new(),
            tab_seen: HashMap::new(),
            split_ratio: HashMap::new(),
            previews: HashSet::new(),
            event_tap: None,
        }
    }

    /// Watch the events this view sends. They are only reported here when the view has no host,
    /// which is how tests see them.
    pub fn set_event_tap(&mut self, tap: Option<EventTap>) {
        self.event_tap = tap;
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn badge(&self) -> Option<&str> {
        self.badge.as_deref()
    }

    pub fn error(&self) -> Option<&ViewError> {
        self.error.as_ref()
    }

    /// Whether the plugin has drawn anything yet.
    pub fn is_drawn(&self) -> bool {
        self.tree.root().is_some()
    }

    /// Take in what the plugin changed.
    pub fn apply(&mut self, patch: &GuiPatch, cx: &mut Context<Self>) {
        match self.tree.apply(patch) {
            Ok(()) => {
                if self.error.is_some() {
                    self.error = None;
                    cx.emit(PluginViewEvent::ErrorChanged);
                }
                self.forget_gone_nodes();
            }
            Err(error) => {
                self.set_error(error.to_string(), None, cx);
            }
        }
        cx.notify();
    }

    /// State kept for nodes the plugin removed has nothing to belong to any more.
    fn forget_gone_nodes(&mut self) {
        let tree = &self.tree;
        self.inputs.retain(|id, _| tree.get(*id).is_some());
        self.open.retain(|id| tree.get(*id).is_some());
        self.scrolls.retain(|id, _| tree.get(*id).is_some());
        self.collapsed.retain(|id| tree.get(*id).is_some());
        self.tab_choice.retain(|id, _| tree.get(*id).is_some());
        self.tab_seen.retain(|id, _| tree.get(*id).is_some());
        self.split_ratio.retain(|id, _| tree.get(*id).is_some());
        self.previews.retain(|id| tree.get(*id).is_some());
    }

    pub fn set_error(&mut self, message: String, detail: Option<String>, cx: &mut Context<Self>) {
        self.error = Some(ViewError { message, detail });
        cx.emit(PluginViewEvent::ErrorChanged);
        cx.notify();
    }

    pub fn set_title(
        &mut self,
        title: Option<String>,
        badge: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.title != title || self.badge != badge {
            self.title = title;
            self.badge = badge;
            cx.emit(PluginViewEvent::TitleChanged);
            cx.notify();
        }
    }

    /// Tell the plugin something happened to a control it gave a handler for.
    pub fn event(&self, callback: u64, args: Vec<Value>, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else {
            if let Some(tap) = &self.event_tap {
                let _ = tap.send((callback, args));
            }
            return;
        };
        let instance = self.instance_id.clone();
        crate::engine::handle(cx).spawn(async move {
            if let Err(error) = host.gui_event(&instance, callback, args).await {
                log::warn!("a plugin view event was lost: {error}");
            }
        });
    }
}

impl Render for PluginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render::root(self, window, cx)
    }
}

/// What a view shows before the plugin has drawn anything.
pub(crate) fn placeholder() -> AnyElement {
    div().into_any_element()
}
