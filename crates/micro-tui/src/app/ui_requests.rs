//! What the interface does with a request from the runtime.

use super::*;

impl App {
    /// Show what the runtime wants said, or put its question to the user.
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
            "sandbox_access" => {
                let items = request
                    .options
                    .iter()
                    .map(|option| {
                        micro_commands::PickerItem::new(
                            option.clone(),
                            String::new(),
                            option.clone(),
                        )
                    })
                    .collect();
                self.open_picker(
                    micro_commands::Picker::new(request.title.clone(), items).titled(),
                );
                self.question = Some(request);
            }
            _ => request.cancel(),
        }
    }
}
