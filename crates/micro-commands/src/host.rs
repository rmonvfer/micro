//! The seam between a slash command and the state it changes.

use crate::Command;
use crate::CommandOutcome;
use crate::MessageKind;
use crate::Picker;
use async_trait::async_trait;
use micro_auth::PendingBrowserLogin;
use micro_auth::PendingDeviceLogin;
use micro_types::Message;

pub use micro_ui_core::MenuItem;

impl From<Command> for MenuItem {
    fn from(command: Command) -> Self {
        let description = match command.argument {
            Some(argument) => format!("{argument} — {}", command.description),
            None => command.description.to_string(),
        };
        MenuItem {
            value: command.name.to_string(),
            description,
            raw: None,
        }
    }
}

/// What the interface knows about the conversation when a command runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConversationState {
    pub message_count: usize,
    /// Everything the models have been billed for in this conversation.
    pub usage: micro_types::Usage,
}

/// What the host did with an outcome the interface handed it.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Applied {
    /// Ask the agent loop to run this shell command after its access request was approved.
    RunGrantedCommand { command: String },
    /// Nothing to report.
    #[default]
    Nothing,
    /// Say this, and leave the conversation alone.
    Note { text: String, kind: MessageKind },
    /// The conversation is now this.
    Conversation {
        messages: Vec<Message>,
        note: Option<String>,
        /// What to put in the editor, for the conversation to go on from.
        draft: Option<String>,
        /// The model the conversation was held with, to run from now on.
        model: Option<Box<micro_agent::ModelSwap>>,
    },
    /// Tell the model this instead of what it was told at launch.
    SystemPrompt {
        prompt: String,
        note: Option<String>,
    },
    /// Run this model from now on.
    Model {
        swap: Box<micro_agent::ModelSwap>,
        note: Option<String>,
    },
}

impl Applied {
    pub fn note(text: impl Into<String>) -> Self {
        Applied::Note {
            text: text.into(),
            kind: MessageKind::Info,
        }
    }

    /// Worth knowing, but nothing failed.
    pub fn warning(text: impl Into<String>) -> Self {
        Applied::Note {
            text: text.into(),
            kind: MessageKind::Warning,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Applied::Note {
            text: text.into(),
            kind: MessageKind::Error,
        }
    }

    /// Whether this reports a failure, for a caller that only cares about that.
    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Applied::Note {
                kind: MessageKind::Error,
                ..
            }
        )
    }
}

/// What running a `!` command amounted to, when whatever was listening decided instead of the
/// shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashRun {
    pub output: String,
    pub failed: bool,
}

/// What asking every provider what it serves came back with.
#[derive(Debug, Default)]
pub struct Listings {
    /// Models the providers named, to be merged over what was already known.
    pub models: Vec<micro_models::ModelDef>,
    /// Providers that could not be reached, said in their own words.
    pub errors: Vec<String>,
}

/// How the interface runs slash commands.
#[async_trait]
pub trait Commands: Send {
    /// Re-read durable cost and usage from the persisted ledger.
    fn command_menu(&self) -> Option<Vec<MenuItem>> {
        None
    }

    async fn session_observability(
        &mut self,
    ) -> Option<(Option<f64>, micro_types::Usage, micro_types::Usage)> {
        None
    }

    /// Tell whatever is listening what the user typed, before anything is done with it.
    async fn submitted(&mut self, line: String) -> Option<String> {
        Some(line)
    }

    /// Ask whatever is listening before running what the user typed with `!`, and let it take over
    /// the run entirely.
    async fn before_bash(
        &mut self,
        command: &str,
        exclude_from_context: bool,
        cwd: &str,
    ) -> Option<BashRun> {
        let _ = (command, exclude_from_context, cwd);
        None
    }

    /// Run whatever is bound to this key, if anything is.
    async fn shortcut(&mut self, key: &str) -> bool {
        let _ = key;
        false
    }

    /// Tell whatever is listening that the reasoning effort changed, and whether it is to be the
    /// default for later sessions too.
    async fn thinking_changed(&mut self, level: micro_types::ThinkingLevel, save: bool) {
        let _ = (level, save);
    }

    /// Ask whatever is listening whether the conversation may be summarized.
    async fn compacting(&mut self) -> bool {
        true
    }

    /// Tell whatever is listening that the conversation was summarized.
    async fn compacted(&mut self, summary: &str) {
        let _ = summary;
    }

    /// Start refreshing the model catalogs behind a list that has just opened.
    fn begin_model_refresh(&mut self) -> Option<tokio::sync::oneshot::Receiver<Listings>> {
        None
    }

    /// Take in what a refresh found, and say how the list should read now.
    async fn apply_model_refresh(&mut self, listings: Listings) -> Option<Picker> {
        let _ = listings;
        None
    }

    /// Run a submitted line.
    async fn dispatch(&mut self, line: &str, state: ConversationState) -> Option<CommandOutcome>;

    /// Carry out an outcome the interface cannot: swapping the model or provider, replacing the
    /// conversation, compacting it.
    async fn apply(&mut self, outcome: CommandOutcome) -> Applied;

    /// Store a key the user typed at the interface's prompt.
    async fn store_api_key(&mut self, provider: String, key: String) -> Applied;

    async fn finish_device_login(&mut self, pending: Box<PendingDeviceLogin>) -> Applied;

    /// Wait for the browser to return, or for `pasted` to deliver what the user pasted from it;
    /// `pasted` closes unsent when the user dismissed the prompt.
    async fn finish_browser_login(
        &mut self,
        pending: Box<PendingBrowserLogin>,
        pasted: tokio::sync::oneshot::Receiver<String>,
    ) -> Applied;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_applied_result_carries_what_to_say() {
        assert_eq!(
            Applied::note("switched"),
            Applied::Note {
                text: "switched".into(),
                kind: MessageKind::Info,
            }
        );
        assert!(matches!(
            Applied::error("nope"),
            Applied::Note {
                kind: MessageKind::Error,
                ..
            }
        ));
        assert!(matches!(
            Applied::warning("mind this"),
            Applied::Note {
                kind: MessageKind::Warning,
                ..
            }
        ));
        assert!(Applied::error("nope").is_error());
        assert!(!Applied::warning("mind this").is_error());
        assert_eq!(Applied::default(), Applied::Nothing);
    }
}
