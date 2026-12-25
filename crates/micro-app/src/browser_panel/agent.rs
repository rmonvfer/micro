use gpui::Context;
use micro_runtime::browser_tool::BrowserAction;
use serde_json::json;
use tokio::sync::oneshot;
use url::Url;

use super::BrowserPanel;

pub(crate) enum BrowserExecution {
    Immediate(Result<String, String>),
    Page(oneshot::Receiver<Result<String, String>>),
}

impl BrowserPanel {
    pub(crate) fn execute_agent_action(
        &mut self,
        action: BrowserAction,
        cx: &mut Context<Self>,
    ) -> BrowserExecution {
        match self.agent_action(action, cx) {
            Ok(execution) => execution,
            Err(error) => BrowserExecution::Immediate(Err(error)),
        }
    }

    fn agent_action(
        &mut self,
        action: BrowserAction,
        cx: &mut Context<Self>,
    ) -> Result<BrowserExecution, String> {
        if !self.visible {
            return Err("The browser tab is no longer visible.".into());
        }
        let native = self
            .native
            .as_ref()
            .ok_or("The browser is still opening.")?;
        let result = match action {
            BrowserAction::Status => json!({
                "url": native.agent_page_url(&self.root).map(|url| url.to_string()),
                "title": self.title,
                "loading": self.loading,
                "back": self.back,
                "forward": self.forward,
            }),
            BrowserAction::Navigate { url } => {
                let url = Url::parse(&url).map_err(|_| "Supply an absolute HTTP or HTTPS URL.")?;
                if !matches!(url.scheme(), "http" | "https")
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err("Supply an HTTP or HTTPS URL without embedded credentials.".into());
                }
                self.navigate(url.as_str(), cx);
                json!({ "url": self.url(), "loading": self.loading, "error": self.error.as_deref() })
            }
            BrowserAction::Back => {
                native.back();
                json!({ "back": true })
            }
            BrowserAction::Forward => {
                native.forward();
                json!({ "forward": true })
            }
            BrowserAction::Reload => {
                if native.agent_page_url(&self.root).is_none() {
                    return Err("Agent actions require an HTTP or HTTPS page.".into());
                }
                native.reload();
                json!({ "reload": true })
            }
            action => {
                let url = native
                    .agent_page_url(&self.root)
                    .ok_or("Open a web page or a workspace file first.")?;
                if self.loading {
                    return Err(
                        "The page is loading. Try the action again when it has finished.".into(),
                    );
                }
                return native
                    .agent_action(&action, &url)
                    .map(BrowserExecution::Page);
            }
        };
        Ok(BrowserExecution::Immediate(Ok(result.to_string())))
    }
}
