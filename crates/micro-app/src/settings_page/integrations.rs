use super::*;
use micro_mcp::config::{self as mcp, Transport};

#[derive(Default)]
pub(super) struct IntegrationSettings {
    servers: Vec<(String, String)>,
    errors: Vec<String>,
}

impl IntegrationSettings {
    async fn load(project: Option<PathBuf>) -> Self {
        let trusted = if let Some(root) = &project {
            let trust = micro_config::TrustStore::load().await.unwrap_or_default();
            !micro_config::requires_decision(root)
                || engine::known_trust(root, &engine::settings(), &trust) == Some(true)
        } else {
            false
        };
        let project_file = project
            .as_ref()
            .filter(|_| trusted)
            .map(|p| mcp::project_path(p));
        let config = mcp::load_from(mcp::global_path().as_deref(), project_file.as_deref());
        Self {
            servers: config
                .servers
                .into_iter()
                .map(|server| {
                    let transport = match server.config.transport {
                        Transport::Stdio { .. } => "Standard input/output",
                        Transport::Http { .. } => "HTTP",
                    };
                    let detail = if server.config.enabled {
                        transport.to_owned()
                    } else {
                        format!("{transport} · Disabled")
                    };
                    (server.name, detail)
                })
                .collect(),
            errors: config.errors,
        }
    }

    pub(super) fn render(&self, theme: &Theme) -> Vec<AnyElement> {
        let mut servers: Vec<_> = self
            .servers
            .iter()
            .map(|(name, transport)| {
                SettingsRow::render(name.clone(), transport.clone(), theme).into_any_element()
            })
            .collect();
        if servers.is_empty() && self.errors.is_empty() {
            servers.push(
                SettingsRow::render(
                    "No MCP servers",
                    "No MCP servers configured on this environment.",
                    theme,
                )
                .into_any_element(),
            );
        }
        servers.extend(self.errors.iter().map(|error| {
            div()
                .p(theme.spacing(DynamicSpacing::Base12))
                .text_size(LabelSize::Small.rems())
                .text_color(theme.error_foreground())
                .child(error.clone())
                .into_any_element()
        }));
        vec![SettingsSection::render("MCP servers", servers, theme).into_any_element()]
    }
}

impl SettingsPage {
    pub(super) fn load_integrations(&mut self, cx: &mut Context<Self>) {
        let project = self.workspace_project.clone();
        cx.spawn(async move |this, cx| {
            let result =
                crate::tokio_bridge::Tokio::spawn(cx, IntegrationSettings::load(project)).await;
            let _ = this.update(cx, |page, cx| {
                page.integrations = match result {
                    Ok(settings) => Load::Ready(settings),
                    Err(error) => Load::Failed(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }
}
