//! What the interface does with a request from the runtime.

use super::*;

impl App {
    /// Show what the runtime wants said, and cancel a request there is no way to show.
    pub fn ask_question(&mut self, mut request: crate::ui::UiRequest) {
        match request.method.as_str() {
            "notify" => {
                self.notice(request.title.clone(), MessageKind::Info);
                request.answer(serde_json::json!({}));
            }
            "cache_warmed" => {
                if self.settings.cache_miss_notices {
                    self.notice(request.title.clone(), MessageKind::Info);
                }
                request.answer(serde_json::json!({}));
            }
            _ => request.cancel(),
        }
    }
}
