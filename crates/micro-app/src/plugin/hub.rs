//! The app's side of the plugin system: which plugins are running, the views they have mounted,
//! and the two directions of traffic between them and the interface.
//!
//! Everything a plugin does arrives on a tokio thread (patches, harness calls); everything that
//! draws runs on the interface thread. The hub is where they meet.

use super::registry::{Registry, ViewEntry};
use super::view::PluginView;
use crate::theme::ActiveThemeExt as _;
use async_trait::async_trait;
use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global, Task, WeakEntity};
use micro_extensions::{GuiPatch, Host};
use micro_runtime::gui_bridge::GuiSink;
use micro_runtime::harness::{Caller, DiskBackend, HarnessBackend};
use micro_runtime::host_pool::HostPool;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How long a plugin's harness call waits for the interface before it is told it timed out.
const HARNESS_TIMEOUT: Duration = Duration::from_secs(30);

type HarnessReply = Rc<RefCell<Option<tokio::sync::oneshot::Sender<Result<Value, String>>>>>;

/// A question a plugin asked of the interface, with the place to answer it.
#[derive(Clone)]
pub(crate) struct HarnessRequest {
    pub method: String,
    pub args: Value,
    /// The plugin that asked.
    pub plugin: String,
    reply: HarnessReply,
}

impl HarnessRequest {
    /// Answer the plugin. Only the first answer counts.
    pub fn respond(&self, result: Result<Value, String>) {
        if let Some(reply) = self.reply.borrow_mut().take() {
            let _ = reply.send(result);
        }
    }
}

/// What the hub tells the interface.
#[derive(Clone)]
pub(crate) enum HubEvent {
    /// A plugin started or stopped offering views.
    RegistryChanged,
    /// A plugin asked to read or change something only the interface can.
    Harness(HarnessRequest),
    /// A plugin wants the person to see something.
    Notice {
        title: String,
        detail: Option<String>,
    },
}

impl EventEmitter<HubEvent> for PluginHub {}

/// What arrives from other threads.
enum Incoming {
    Patch(GuiPatch),
    Error {
        instance_id: String,
        message: String,
        stack: Option<String>,
    },
    Title {
        instance_id: String,
        title: Option<String>,
        badge: Option<String>,
    },
    Notice {
        title: String,
        detail: Option<String>,
    },
    Registry(Registry),
    Harness {
        method: String,
        args: Value,
        plugin: String,
        reply: tokio::sync::oneshot::Sender<Result<Value, String>>,
    },
}

struct Mounted {
    view: WeakEntity<PluginView>,
    host: Arc<Host>,
}

pub(crate) struct PluginHub {
    pool: Arc<HostPool>,
    registry: Registry,
    mounted: HashMap<String, Mounted>,
    next: u64,
    _bridge: Option<Task<()>>,
}

struct HubHandle(Entity<PluginHub>);

impl Global for HubHandle {}

/// Carries what plugins send to the interface thread.
struct Bridge(async_channel::Sender<Incoming>);

impl GuiSink for Bridge {
    fn patch(&self, patch: GuiPatch) {
        let _ = self.0.try_send(Incoming::Patch(patch));
    }

    fn error(&self, instance_id: String, message: String, stack: Option<String>) {
        let _ = self.0.try_send(Incoming::Error {
            instance_id,
            message,
            stack,
        });
    }

    fn title(&self, instance_id: String, title: Option<String>, badge: Option<String>) {
        let _ = self.0.try_send(Incoming::Title {
            instance_id,
            title,
            badge,
        });
    }

    fn notice(&self, title: String, detail: Option<String>) {
        let _ = self.0.try_send(Incoming::Notice { title, detail });
    }
}

/// Answers harness calls: what the sessions on disk can answer straight away, and the rest by
/// asking the interface thread.
struct AppBackend {
    to_interface: async_channel::Sender<Incoming>,
    disk: DiskBackend,
}

#[async_trait]
impl HarnessBackend for AppBackend {
    async fn call(&self, method: &str, args: &Value, caller: &Caller) -> Result<Value, String> {
        if matches!(
            method,
            "threads.get_entries" | "threads.get_usage" | "projects.git_info"
        ) {
            return self.disk.call(method, args, caller).await;
        }
        let (reply, answer) = tokio::sync::oneshot::channel();
        self.to_interface
            .send(Incoming::Harness {
                method: method.to_string(),
                args: args.clone(),
                plugin: caller.plugin.clone(),
                reply,
            })
            .await
            .map_err(|_| "the app is closing".to_string())?;
        match tokio::time::timeout(HARNESS_TIMEOUT, answer).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("the app did not answer".to_string()),
            Err(_) => Err(format!("the app did not answer `{method}` in time")),
        }
    }
}

impl PluginHub {
    /// Start the plugin system: register what receives from plugins, start the global host, and
    /// keep the registry of what is offered.
    pub(crate) fn init(cx: &mut App) {
        let Some(pool) = crate::engine::hosts().cloned() else {
            return;
        };
        let (sender, receiver) = async_channel::unbounded::<Incoming>();
        micro_runtime::gui_bridge::set_sink(Arc::new(Bridge(sender.clone())));
        micro_runtime::harness::set_backend(Arc::new(AppBackend {
            to_interface: sender.clone(),
            disk: DiskBackend::with_store(crate::engine::session_store(cx).clone()),
        }));

        let hub = cx.new(|cx| {
            let bridge = cx.spawn(async move |this: WeakEntity<PluginHub>, cx| {
                while let Ok(incoming) = receiver.recv().await {
                    if this
                        .update(cx, |hub, cx| hub.receive(incoming, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            });
            PluginHub {
                pool: Arc::clone(&pool),
                registry: Registry::default(),
                mounted: HashMap::new(),
                next: 0,
                _bridge: Some(bridge),
            }
        });
        cx.set_global(HubHandle(hub));

        // Start what every project shares, then look again whenever another host starts.
        let runtime = crate::engine::handle(cx);
        let started = pool.started();
        let refresh = sender.clone();
        let watching = Arc::clone(&pool);
        runtime.spawn(async move {
            let settings = crate::engine::settings();
            let home = micro_dirs::data_dir().unwrap_or_default();
            let configured = micro_runtime::runtime::configured_extension_paths(
                &home,
                &home,
                &settings.extensions,
                false,
            );
            let mut roots = Vec::new();
            let paths = micro_runtime::runtime::extension_paths(
                &home,
                &home,
                &configured,
                &[],
                false,
                "gui",
                &mut roots,
            );
            watching.ensure_global(&settings, paths, &roots).await;
            let mut started = started;
            loop {
                let hosts = watching.hosts().await;
                if refresh
                    .send(Incoming::Registry(Registry::collect(&hosts)))
                    .await
                    .is_err()
                {
                    return;
                }
                if started.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    /// The hub, once the app has started it.
    pub(crate) fn get(cx: &App) -> Option<Entity<PluginHub>> {
        cx.try_global::<HubHandle>().map(|handle| handle.0.clone())
    }

    pub(crate) fn registry(&self) -> &Registry {
        &self.registry
    }

    fn receive(&mut self, incoming: Incoming, cx: &mut Context<Self>) {
        match incoming {
            Incoming::Patch(patch) => {
                if let Some(view) = self.view(&patch.instance_id) {
                    view.update(cx, |view, cx| view.apply(&patch, cx));
                }
            }
            Incoming::Error {
                instance_id,
                message,
                stack,
            } => {
                if let Some(view) = self.view(&instance_id) {
                    view.update(cx, |view, cx| view.set_error(message, stack, cx));
                }
            }
            Incoming::Title {
                instance_id,
                title,
                badge,
            } => {
                if let Some(view) = self.view(&instance_id) {
                    view.update(cx, |view, cx| view.set_title(title, badge, cx));
                }
            }
            Incoming::Notice { title, detail } => cx.emit(HubEvent::Notice { title, detail }),
            Incoming::Registry(registry) => {
                self.registry = registry;
                cx.emit(HubEvent::RegistryChanged);
                cx.notify();
            }
            Incoming::Harness {
                method,
                args,
                plugin,
                reply,
            } => cx.emit(HubEvent::Harness(HarnessRequest {
                method,
                args,
                plugin,
                reply: Rc::new(RefCell::new(Some(reply))),
            })),
        }
    }

    fn view(&self, instance_id: &str) -> Option<Entity<PluginView>> {
        self.mounted.get(instance_id)?.view.upgrade()
    }

    /// Start a view of a plugin and hand back what draws it.
    ///
    /// `kind` is `page`, `surface`, `thread_details` or `tool_renderer`; `props` are what the
    /// plugin's component is given. The view is unmounted when it is dropped.
    pub(crate) fn mount(
        &mut self,
        kind: &str,
        entry: &ViewEntry,
        props: Value,
        cx: &mut Context<Self>,
    ) -> Option<Entity<PluginView>> {
        let host = entry.host.clone()?;
        self.next += 1;
        let instance_id = format!("{kind}:{}:{}:{}", entry.plugin, entry.id, self.next);
        let view = cx.new(|_| PluginView::new(instance_id.clone(), Some(Arc::clone(&host))));
        self.mounted.insert(
            instance_id.clone(),
            Mounted {
                view: view.downgrade(),
                host: Arc::clone(&host),
            },
        );
        let released = instance_id.clone();
        cx.observe_release(&view, move |hub, _, cx| hub.unmount(&released, cx))
            .detach();

        let (kind, view_id, extension) =
            (kind.to_string(), entry.id.clone(), entry.extension.clone());
        crate::engine::handle(cx).spawn(async move {
            if let Err(error) = host
                .gui_mount(&instance_id, &kind, &view_id, &extension, props)
                .await
            {
                log::warn!("a plugin view could not start: {error}");
            }
        });
        Some(view)
    }

    /// Give a mounted view new props.
    pub(crate) fn update_props(
        &self,
        view: &Entity<PluginView>,
        props: Value,
        cx: &mut Context<Self>,
    ) {
        let instance_id = view.read(cx).instance_id().to_string();
        let Some(mounted) = self.mounted.get(&instance_id) else {
            return;
        };
        let host = Arc::clone(&mounted.host);
        crate::engine::handle(cx).spawn(async move {
            let _ = host.gui_props(&instance_id, props).await;
        });
    }

    fn unmount(&mut self, instance_id: &str, cx: &mut Context<Self>) {
        let Some(mounted) = self.mounted.remove(instance_id) else {
            return;
        };
        let instance_id = instance_id.to_string();
        let host = mounted.host;
        crate::engine::handle(cx).spawn(async move {
            let _ = host.gui_unmount(&instance_id).await;
        });
    }

    /// Reload the global plugin host after an extension is installed or removed.
    pub(crate) fn reload(&self, cx: &App) {
        let pool = Arc::clone(&self.pool);
        crate::engine::handle(cx).spawn(async move {
            let settings = crate::engine::settings();
            let home = micro_dirs::data_dir().unwrap_or_default();
            let configured = micro_runtime::runtime::configured_extension_paths(
                &home,
                &home,
                &settings.extensions,
                false,
            );
            let mut roots = Vec::new();
            let paths = micro_runtime::runtime::extension_paths(
                &home,
                &home,
                &configured,
                &[],
                false,
                "gui",
                &mut roots,
            );
            pool.reload_global(&settings, paths, &roots).await;
        });
    }

    /// Push a context update (`projects`, `threads`, `links`, `auth:<provider>`, `tool_calls:<sessionId>`)
    /// to all running plugin hosts.
    pub(crate) fn push_context(&self, scope: &str, data: Value, cx: &App) {
        let pool = Arc::clone(&self.pool);
        let scope = scope.to_string();
        crate::engine::handle(cx).spawn(async move {
            let hosts = pool.hosts().await;
            for pooled in hosts {
                let _ = pooled.host.gui_context(&scope, data.clone()).await;
            }
        });
    }

    /// How many views are mounted, for tests and diagnostics.
    #[allow(dead_code)]
    pub(crate) fn mounted_count(&self) -> usize {
        self.mounted.len()
    }
}

/// Show a plugin's notice the way the app shows its own.
pub(crate) fn show_notice(title: String, detail: Option<String>, cx: &mut App) {
    let _ = cx.theme();
    crate::toast::error(title, detail.unwrap_or_default(), cx);
}
