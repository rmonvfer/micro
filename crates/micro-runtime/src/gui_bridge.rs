//! Where the views plugins draw are sent.
//!
//! The extension host reports a view's patches, errors and titles through the same pipe as every
//! other question. Only the desktop app can draw them, so it registers a sink; in any other
//! interface they have nowhere to go and are dropped.

use micro_extensions::FromHost;
use micro_extensions::GuiPatch;
use std::sync::Arc;
use std::sync::OnceLock;

/// What draws plugin views.
pub trait GuiSink: Send + Sync {
    fn patch(&self, patch: GuiPatch);
    fn error(&self, instance_id: String, message: String, stack: Option<String>);
    fn title(&self, instance_id: String, title: Option<String>, badge: Option<String>);
    /// Something a plugin with no session wants the person to see, such as where to sign in.
    fn notice(&self, _title: String, _detail: Option<String>) {}
}

static SINK: OnceLock<Arc<dyn GuiSink>> = OnceLock::new();

/// Register what draws views. Only the first registration counts.
pub fn set_sink(sink: Arc<dyn GuiSink>) -> bool {
    SINK.set(sink).is_ok()
}

/// Whether anything draws views in this process (either injected or process-global).
pub fn has_sink() -> bool {
    SINK.get().is_some()
}

/// Return the injected sink if present, otherwise the process-global fallback sink.
pub fn resolve_sink(injected: Option<&Arc<dyn GuiSink>>) -> Option<Arc<dyn GuiSink>> {
    injected.cloned().or_else(|| SINK.get().cloned())
}

/// Hand a view message to a specific sink (or the process-global fallback). Anything else is ignored.
pub fn dispatch_to(sink: Option<&Arc<dyn GuiSink>>, message: FromHost) {
    let Some(sink) = resolve_sink(sink) else {
        return;
    };
    match message {
        FromHost::GuiPatch(patch) => sink.patch(patch),
        FromHost::GuiError {
            instance_id,
            message,
            stack,
        } => sink.error(instance_id, message, stack),
        FromHost::GuiTitle {
            instance_id,
            title,
            badge,
        } => sink.title(instance_id, title, badge),
        _ => {}
    }
}

/// Hand a view message to the process-global sink. Anything else is ignored.
pub fn dispatch(message: FromHost) {
    dispatch_to(None, message);
}

/// Tell the person something on a plugin's behalf, targeting an injected sink or process-global fallback.
pub fn notice_to(sink: Option<&Arc<dyn GuiSink>>, title: String, detail: Option<String>) {
    match resolve_sink(sink) {
        Some(sink) => sink.notice(title, detail),
        None => match detail {
            Some(detail) => eprintln!("{title}: {detail}"),
            None => eprintln!("{title}"),
        },
    }
}

/// Tell the person something on a plugin's behalf, when there is somewhere to show it.
pub fn notice(title: String, detail: Option<String>) {
    notice_to(None, title, detail);
}
