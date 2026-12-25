//! UI-neutral browser tool request/action contracts.

use serde::Deserialize;
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::sync::oneshot;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserAction {
    Status,
    Navigate { url: String },
    Back,
    Forward,
    Reload,
    Read { selector: Option<String> },
    Select { selector: String },
    Click { selector: String },
    Type { selector: String, text: String },
    Scroll { pixels: i32 },
}

impl BrowserAction {
    pub fn validate(&self) -> Result<(), String> {
        let selector = match self {
            Self::Select { selector } | Self::Click { selector } | Self::Type { selector, .. } => {
                Some(selector)
            }
            Self::Read { selector } => selector.as_ref(),
            _ => None,
        };
        if selector.is_some_and(|selector| selector.trim().is_empty() || selector.len() > 512) {
            return Err("Supply a CSS selector between one and 512 bytes.".into());
        }
        match self {
            Self::Navigate { url } if url.len() > 8_192 => Err("The URL is too long.".into()),
            Self::Type { text, .. } if text.len() > 8_192 => Err("The text is too long.".into()),
            Self::Scroll { pixels } if pixels.unsigned_abs() > 2500 => {
                Err("Scroll at most 2,500 pixels per call.".into())
            }
            _ => Ok(()),
        }
    }
}

pub struct BrowserRequest {
    pub action: BrowserAction,
    pub response: oneshot::Sender<Result<String, String>>,
}

impl std::fmt::Debug for BrowserRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BrowserRequest")
            .field("action", &self.action)
            .finish_non_exhaustive()
    }
}

pub type BrowserSender = mpsc::UnboundedSender<BrowserRequest>;
pub type BrowserReceiver = mpsc::UnboundedReceiver<BrowserRequest>;

pub fn browser_channel() -> (BrowserSender, BrowserReceiver) {
    mpsc::unbounded_channel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_browser_actions() {
        assert!(BrowserAction::Status.validate().is_ok());
        assert!(BrowserAction::Scroll { pixels: 3000 }.validate().is_err());
        assert!(BrowserAction::Click {
            selector: "   ".into()
        }
        .validate()
        .is_err());
    }
}
