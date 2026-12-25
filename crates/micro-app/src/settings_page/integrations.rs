use super::*;
use micro_mcp::config::{self as mcp, Transport};
use micro_plugin::{PluginAuth, PluginManifest, ProviderDescriptor, SettingDefinition};

#[derive(Clone)]
pub(super) struct PluginAuthRow {
    pub(super) plugin: String,
    pub(super) provider: ProviderDescriptor,
    pub(super) authenticated: bool,
    pub(super) detail: String,
}

#[derive(Default)]
pub(super) struct IntegrationSettings {
    servers: Vec<(String, String)>,
    pub(super) packages: Vec<(String, PathBuf)>,
    pub(super) plugin_auths: Vec<PluginAuthRow>,
    plugin_settings: Vec<(String, SettingDefinition)>,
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
        let mut settings = Self {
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
            ..Default::default()
        };
        let packages = micro_config::default_path().and_then(micro_config::Config::load_from);
        let local = project
            .as_ref()
            .map(|p| micro_config::ProjectConfig::load(p, trusted))
            .transpose();
        match (packages, local) {
            (Ok(global), Ok(local)) => {
                let root = project.as_deref().unwrap_or(Path::new("."));
                if let Some(home) = micro_dirs::data_dir() {
                    let global = global
                        .extensions
                        .unwrap_or_default()
                        .into_iter()
                        .map(|s| (s, false));
                    let local = local
                        .unwrap_or_default()
                        .extensions
                        .into_iter()
                        .map(|s| (s, true));
                    for (source, local) in global.chain(local) {
                        match micro_extensions::Source::parse(&source) {
                            Ok(package) => settings
                                .packages
                                .push((source, package.install_path(&home, root, local))),
                            Err(error) => settings.errors.push(error.to_string()),
                        }
                    }
                }
            }
            (Err(error), _) | (_, Err(error)) => settings.errors.push(error.to_string()),
        }
        let auth = PluginAuth::open().ok();
        for (_, path) in &settings.packages {
            if let Some(manifest) = PluginManifest::read(path) {
                for provider in &manifest.auth_providers {
                    let (authenticated, detail) = match &auth {
                        Some(store) => {
                            let status = store.status(provider);
                            let label = if status.connected {
                                "Connected".to_string()
                            } else {
                                "Not signed in".to_string()
                            };
                            (status.connected, label)
                        }
                        None => (false, "Auth store unavailable".to_string()),
                    };
                    settings.plugin_auths.push(PluginAuthRow {
                        plugin: manifest.name.clone(),
                        provider: provider.clone(),
                        authenticated,
                        detail,
                    });
                }
                for setting in &manifest.settings {
                    settings
                        .plugin_settings
                        .push((manifest.name.clone(), setting.clone()));
                }
            }
        }
        settings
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
                .p(px(12.))
                .text_size(theme::TEXT_SMALL)
                .text_color(theme.error_foreground())
                .child(error.clone())
                .into_any_element()
        }));
        let mut packages: Vec<_> = self
            .packages
            .iter()
            .enumerate()
            .map(|(index, (source, path))| {
                let path = path.clone();
                SettingsRow::render(source.clone(), shorten_home(&path), theme)
                    .when(path.exists(), |row| {
                        row.child(
                            outline_button(("reveal-package", index), theme)
                                .child("Reveal")
                                .on_click(move |_, _, cx| cx.reveal_path(&path)),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        if packages.is_empty() {
            packages.push(
                SettingsRow::render("No extension packages installed", "", theme)
                    .into_any_element(),
            );
        }
        let mut auth_rows: Vec<_> = self
            .plugin_auths
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let provider = row.provider.clone();
                let sub = format!("{} · {}", row.plugin, row.detail);
                let action_label = if row.authenticated {
                    "Sign out"
                } else {
                    "Sign in"
                };
                let authenticated = row.authenticated;
                SettingsRow::render(row.provider.name.clone(), sub, theme)
                    .child(
                        outline_button(("plugin-auth-btn", index), theme)
                            .child(action_label)
                            .on_click(move |_, _, cx| {
                                let provider = provider.clone();
                                if authenticated {
                                    cx.spawn(async move |cx: &mut gpui::AsyncApp| {
                                        cx.background_executor()
                                            .spawn(async move {
                                                if let Ok(store) = PluginAuth::open() {
                                                    let _ = store.logout(&provider);
                                                }
                                            })
                                            .await;
                                        cx.update(|cx| cx.refresh_windows());
                                    })
                                    .detach();
                                } else {
                                    let runtime = engine::handle(cx);
                                    runtime.spawn(async move {
                                        if let Ok(store) = PluginAuth::open()
                                            && let Some(chosen) = provider.methods.first()
                                        {
                                            match chosen.id() {
                                                "oauth_device" => {
                                                    if let Ok(pending) =
                                                        store.begin_device(chosen).await
                                                    {
                                                        let _ = std::process::Command::new("open")
                                                            .arg(&pending.verification_uri)
                                                            .spawn();
                                                        let _ = store
                                                            .complete_device(&provider, &pending)
                                                            .await;
                                                    }
                                                }
                                                "oauth_pkce" => {
                                                    if let Ok(pending) =
                                                        store.begin_browser(&provider, chosen).await
                                                    {
                                                        let _ = std::process::Command::new("open")
                                                            .arg(&pending.url)
                                                            .spawn();
                                                        let _ = store
                                                            .complete_browser(&provider, &pending)
                                                            .await;
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                    });
                                }
                            }),
                    )
                    .into_any_element()
            })
            .collect();
        if auth_rows.is_empty() {
            auth_rows.push(
                SettingsRow::render(
                    "No plugin authentication providers",
                    "Plugins declaring auth providers in package.json appear here.",
                    theme,
                )
                .into_any_element(),
            );
        }
        let mut setting_rows: Vec<_> = self
            .plugin_settings
            .iter()
            .map(|(plugin, setting)| {
                SettingsRow::render(
                    format!("{} · {}", plugin, setting.label),
                    format!("Key: {}", setting.key),
                    theme,
                )
                .into_any_element()
            })
            .collect();
        if setting_rows.is_empty() {
            setting_rows
                .push(SettingsRow::render("No plugin settings", "", theme).into_any_element());
        }
        vec![
            SettingsSection::render("MCP servers", servers, theme).into_any_element(),
            SettingsSection::render("Installed extensions", packages, theme).into_any_element(),
            SettingsSection::render("Plugin authentication", auth_rows, theme).into_any_element(),
            SettingsSection::render("Plugin settings", setting_rows, theme).into_any_element(),
        ]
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
