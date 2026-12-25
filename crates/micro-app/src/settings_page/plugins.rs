//! Plugins marketplace, individual plugin details, and connection management in Settings.

use super::*;
use crate::components::primary_button;
use gpui::ClipboardItem;
use micro_plugin::{MethodDescriptor, PluginAuth, PluginManifest, ProviderDescriptor};
use serde_json::Value;

/// State for the Plugins marketplace & connection detail section.
pub(super) struct PluginSectionState {
    pub(super) install_input: Entity<TextInput>,
    pub(super) key_input: Entity<TextInput>,
    pub(super) busy: bool,
    pub(super) token_open: bool,
    pub(super) selected: Option<String>,
    pub(super) device_flow: Option<PluginDevicePrompt>,
    pub(super) catalog: Vec<MarketplaceItem>,
    pub(super) catalog_loading: bool,
}

impl PluginSectionState {
    pub(super) fn new(install_input: Entity<TextInput>, cx: &mut Context<SettingsPage>) -> Self {
        Self {
            install_input,
            key_input: cx
                .new(|cx| TextInput::secret("Paste Personal Access Token or API key…", cx)),
            busy: false,
            token_open: false,
            selected: None,
            device_flow: None,
            catalog: Vec::new(),
            catalog_loading: false,
        }
    }
}

#[derive(Clone)]
pub(super) struct PluginDevicePrompt {
    pub provider_id: String,
    #[allow(dead_code)]
    pub provider_name: String,
    pub user_code: String,
    pub verification_uri: String,
}

#[derive(Clone)]
pub(super) struct MarketplaceItem {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub icon: &'static str,
    pub source: String,
    pub path: Option<PathBuf>,
    pub capabilities: Vec<String>,
    pub manifest: Option<PluginManifest>,
}

pub(super) fn marketplace_catalog() -> Vec<MarketplaceItem> {
    let mut items = Vec::new();
    let mut roots = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd.join("examples/plugins"));
    }
    let manifest_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("examples/plugins");
    if !roots.contains(&manifest_root) {
        roots.push(manifest_root);
    }

    let mut seen_ids = HashSet::new();
    for dir in roots {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let Some(manifest) = PluginManifest::read(&path) else {
                continue;
            };
            if !seen_ids.insert(manifest.name.clone()) {
                continue;
            }
            let pkg_desc = std::fs::read_to_string(path.join("package.json"))
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| {
                    v.get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "Extension package for micro.".to_string());
            let canonical_path = std::fs::canonicalize(&path).unwrap_or(path);
            let icon = if manifest.name.contains("github") {
                "circle-dot"
            } else {
                "puzzle"
            };
            items.push(MarketplaceItem {
                id: manifest.name.clone(),
                name: title_case(&manifest.name),
                version: manifest.version.clone(),
                description: pkg_desc,
                icon,
                source: canonical_path.display().to_string(),
                path: Some(canonical_path),
                capabilities: manifest.capabilities.clone(),
                manifest: Some(manifest),
            });
        }
    }

    if !seen_ids.contains("github-issues") {
        items.push(MarketplaceItem {
            id: "github-issues".into(),
            name: "GitHub Issues".into(),
            version: "0.1.0".into(),
            description:
                "Track, filter, and comment on GitHub issues, and start linked agent threads."
                    .into(),
            icon: "circle-dot",
            source: "git:https://github.com/rmonvfer/micro".into(),
            path: None,
            capabilities: vec![
                "network:api.github.com".into(),
                "auth:github".into(),
                "storage".into(),
                "harness:read".into(),
                "harness:control".into(),
                "gui".into(),
            ],
            manifest: None,
        });
    }

    items
}

fn title_case(slug: &str) -> String {
    slug.split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            if part.eq_ignore_ascii_case("github") {
                return "GitHub".to_string();
            }
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn capability_row(cap: &str) -> (String, String) {
    if let Some(host) = cap.strip_prefix("network:") {
        return (
            format!("Network · {host}"),
            "Brokered HTTPS requests limited to this host".into(),
        );
    }
    if let Some(provider) = cap.strip_prefix("auth:") {
        return (
            format!("Account · {}", title_case(provider)),
            "Host-managed credentials; tokens never enter plugin code".into(),
        );
    }
    match cap {
        "gui" => (
            "Native interface".into(),
            "Adds pages, surfaces, or thread detail views".into(),
        ),
        "storage" => (
            "Local storage".into(),
            "Isolated key-value and SQLite database".into(),
        ),
        "harness:read" | "harness_read" => (
            "Read workspace".into(),
            "Inspects projects, threads, git metadata, and links".into(),
        ),
        "harness:control" | "harness_control" => (
            "Control threads".into(),
            "Starts or prompts threads and navigates views".into(),
        ),
        "tools" => (
            "Agent tools".into(),
            "Registers tools the agent can invoke during runs".into(),
        ),
        "commands" => (
            "Slash commands".into(),
            "Adds slash commands to the composer".into(),
        ),
        "exec" => (
            "Run commands".into(),
            "Executes commands inside the project sandbox".into(),
        ),
        "mcp_servers" => (
            "MCP servers".into(),
            "Contributes Model Context Protocol servers".into(),
        ),
        other => (other.to_string(), "Declared capability".into()),
    }
}

use crate::services::config_io::{install_global_extension, remove_global_extension};

fn push_auth_update(provider_id: &str, connected: bool, cx: &App) {
    if let Some(hub) = crate::plugin::PluginHub::get(cx) {
        hub.read(cx).push_context(
            &format!("auth:{provider_id}"),
            serde_json::json!({ "connected": connected }),
            cx,
        );
    }
}

impl SettingsPage {
    pub(crate) fn open_plugins(&mut self, cx: &mut Context<Self>) {
        self.usage_only = false;
        self.plugins.selected = None;
        self.plugins.device_flow = None;
        self.plugins.token_open = false;
        self.select_section(Section::Plugins, cx);
        self.load_integrations(cx);
        self.load_marketplace_catalog(cx);
        cx.notify();
    }

    pub(super) fn load_marketplace_catalog(&mut self, cx: &mut Context<Self>) {
        if self.plugins.catalog_loading {
            return;
        }
        self.plugins.catalog_loading = true;
        cx.spawn(async move |this, cx| {
            let catalog = cx
                .background_executor()
                .spawn(async move { marketplace_catalog() })
                .await;
            let _ = this.update(cx, |page, cx| {
                page.plugins.catalog = catalog;
                page.plugins.catalog_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn install_plugin_source(&mut self, source: String, cx: &mut Context<Self>) {
        if self.plugins.busy {
            return;
        }
        self.plugins.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = crate::tokio_bridge::Tokio::spawn(cx, install_global_extension(source))
                .await
                .map_err(|e| e.to_string())
                .and_then(|inner| inner);
            let _ = this.update(cx, |page, cx| {
                page.plugins.busy = false;
                match res {
                    Ok(_) => {
                        page.plugins
                            .install_input
                            .update(cx, |input, cx| input.set_text("", cx));
                        if let Some(hub) = crate::plugin::PluginHub::get(cx) {
                            hub.read(cx).reload(cx);
                        }
                        page.load_integrations(cx);
                    }
                    Err(error) => {
                        crate::toast::error("Could not install plugin", error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn uninstall_plugin_source(&mut self, source: String, cx: &mut Context<Self>) {
        if self.plugins.busy {
            return;
        }
        self.plugins.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { remove_global_extension(&source) })
                .await;
            let _ = this.update(cx, |page, cx| {
                page.plugins.busy = false;
                match result {
                    Ok(()) => {
                        if let Some(hub) = crate::plugin::PluginHub::get(cx) {
                            hub.read(cx).reload(cx);
                        }
                        page.load_integrations(cx);
                    }
                    Err(error) => {
                        crate::toast::error("Could not uninstall plugin", error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_plugin_oauth(
        &mut self,
        provider: ProviderDescriptor,
        method: MethodDescriptor,
        cx: &mut Context<Self>,
    ) {
        self.plugins.device_flow = None;
        self.plugins.token_open = false;
        cx.notify();

        cx.spawn(async move |this, cx| match method.id() {
            "oauth_device" => {
                let begin = crate::tokio_bridge::Tokio::spawn(cx, {
                    let method = method.clone();
                    async move {
                        let store = PluginAuth::open()?;
                        store.begin_device(&method).await
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let pending = match begin {
                    Ok(pending) => pending,
                    Err(err) => {
                        let _ = this.update(cx, |_, cx| {
                            crate::toast::error(
                                format!("{} sign-in failed", provider.name),
                                err,
                                cx,
                            );
                        });
                        return;
                    }
                };

                let code = pending.user_code.clone();
                let uri = pending.verification_uri.clone();
                let _ = std::process::Command::new("open").arg(&uri).spawn();

                let _ = this.update(cx, |page, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                    page.plugins.device_flow = Some(PluginDevicePrompt {
                        provider_id: provider.id.clone(),
                        provider_name: provider.name.clone(),
                        user_code: code,
                        verification_uri: uri,
                    });
                    cx.notify();
                });

                let finish = crate::tokio_bridge::Tokio::spawn(cx, {
                    let provider = provider.clone();
                    async move {
                        let store = PluginAuth::open()?;
                        store.complete_device(&provider, &pending).await
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = this.update(cx, |page, cx| {
                    page.plugins.device_flow = None;
                    match finish {
                        Ok(()) => {
                            push_auth_update(&provider.id, true, cx);
                            page.load_integrations(cx);
                        }
                        Err(err) => {
                            crate::toast::error(
                                format!("{} sign-in failed", provider.name),
                                err,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            }
            "oauth_pkce" => {
                let res = crate::tokio_bridge::Tokio::spawn(cx, {
                    let provider = provider.clone();
                    let method = method.clone();
                    async move {
                        let store = PluginAuth::open()?;
                        let pending = store.begin_browser(&provider, &method).await?;
                        let _ = std::process::Command::new("open").arg(&pending.url).spawn();
                        store.complete_browser(&provider, &pending).await
                    }
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);

                let _ = this.update(cx, |page, cx| {
                    match res {
                        Ok(()) => {
                            push_auth_update(&provider.id, true, cx);
                            page.load_integrations(cx);
                        }
                        Err(err) => {
                            crate::toast::error(
                                format!("{} sign-in failed", provider.name),
                                err,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    pub(super) fn render_plugins(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let installed_packages: Vec<(String, PathBuf)> = match &self.integrations {
            Load::Ready(integrations) => integrations.packages.clone(),
            _ => Vec::new(),
        };
        let catalog = &self.plugins.catalog;

        if let Some(selected_id) = self.plugins.selected.as_deref() {
            return self.render_plugin_detail(selected_id, catalog, &installed_packages, theme, cx);
        }

        let mut cards = Vec::new();
        let query = self
            .plugins
            .install_input
            .read(cx)
            .text()
            .trim()
            .to_string();
        let looks_like_source = query.starts_with("npm:")
            || query.starts_with("git:")
            || query.starts_with("https://")
            || query.starts_with('/')
            || query.starts_with("./")
            || query.starts_with("~/");

        // Quiet toolbar: search catalog or paste a package source, plus Local folder picker.
        let toolbar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(
                field_frame(false, theme)
                    .flex_1()
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(6.))
                    .child(icon("search", theme::ICON_SMALL, theme.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.plugins.install_input.clone()),
                    ),
            )
            .when(looks_like_source, |row| {
                row.child(
                    primary_button("plugin-install-submit", "Install", theme)
                        .when(self.plugins.busy, |btn| btn.opacity(0.5))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let text = this.plugins.install_input.read(cx).text().to_string();
                            if !text.trim().is_empty() {
                                this.install_plugin_source(text, cx);
                            }
                        })),
                )
            })
            .child(
                outline_button("plugin-browse-folder", theme)
                    .child("Add local…")
                    .on_click(cx.listener(|_this, _, _, cx| {
                        let prompt = cx.prompt_for_paths(PathPromptOptions {
                            files: false,
                            directories: true,
                            multiple: false,
                            prompt: Some("Choose a plugin folder".into()),
                        });
                        cx.spawn(async move |this, cx| {
                            if let Ok(Ok(Some(paths))) = prompt.await
                                && let Some(path) = paths.into_iter().next()
                            {
                                let _ = this.update(cx, |page, cx| {
                                    page.install_plugin_source(path.display().to_string(), cx);
                                });
                            }
                        })
                        .detach();
                    })),
            );
        cards.push(toolbar.into_any_element());

        // Installed plugins (clean v0-style rows)
        if !installed_packages.is_empty() {
            let installed_rows: Vec<AnyElement> = installed_packages
                .iter()
                .enumerate()
                .map(|(idx, (source, path))| {
                    let manifest = PluginManifest::read(path);
                    let id = manifest
                        .as_ref()
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| source.clone());
                    let catalog_match = catalog.iter().find(|c| c.id == id);
                    let name = catalog_match
                        .map(|c| c.name.clone())
                        .or_else(|| manifest.as_ref().map(|m| title_case(&m.name)))
                        .unwrap_or_else(|| source.clone());
                    let desc = catalog_match
                        .map(|c| c.description.clone())
                        .unwrap_or_else(|| shorten_home(path));
                    let icon_name = catalog_match.map(|c| c.icon).unwrap_or("puzzle");
                    let detail_id = id.clone();
                    let hover = theme.control_hover();

                    div()
                        .id(("installed-plugin-row", idx))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(12.))
                        .px(px(14.))
                        .py(px(12.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.plugins.selected = Some(detail_id.clone());
                            this.plugins.token_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(12.))
                                .min_w_0()
                                .child(plugin_icon_box(icon_name, px(34.), px(16.), theme))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_size(theme::TEXT_DEFAULT)
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(theme.text)
                                                .child(name),
                                        )
                                        .child(
                                            div()
                                                .text_size(theme::TEXT_SMALL)
                                                .text_color(theme.text_muted)
                                                .truncate()
                                                .child(desc),
                                        ),
                                ),
                        )
                        .child(icon("chevron-right", theme::ICON_SMALL, theme.text_muted))
                        .into_any_element()
                })
                .collect();
            cards.push(
                SettingsSection::render("Installed", installed_rows, theme).into_any_element(),
            );
        }

        // Available / Marketplace
        let available_rows: Vec<AnyElement> = catalog
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let already_installed = installed_packages.iter().any(|(src, path)| {
                    src == &item.source
                        || path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n == item.id)
                });
                if already_installed {
                    return false;
                }
                query.is_empty()
                    || item.name.to_lowercase().contains(&query.to_lowercase())
                    || item.id.to_lowercase().contains(&query.to_lowercase())
                    || item
                        .description
                        .to_lowercase()
                        .contains(&query.to_lowercase())
            })
            .map(|(idx, item)| {
                let detail_id = item.id.clone();
                let source_for_click = item.source.clone();
                let hover = theme.control_hover();

                div()
                    .id(("marketplace-card", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .px(px(14.))
                    .py(px(12.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.plugins.selected = Some(detail_id.clone());
                        this.plugins.token_open = false;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(12.))
                            .min_w_0()
                            .child(plugin_icon_box(item.icon, px(34.), px(16.), theme))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_DEFAULT)
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .child(item.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme.text_muted)
                                            .truncate()
                                            .child(item.description.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                outline_button(("marketplace-install", idx), theme)
                                    .child("Install")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.install_plugin_source(source_for_click.clone(), cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            })
            .collect();

        if !available_rows.is_empty() {
            cards.push(
                SettingsSection::render("Directory", available_rows, theme).into_any_element(),
            );
        } else if installed_packages.is_empty() {
            cards.push(
                SettingsSection::render(
                    "Directory",
                    vec![SettingsRow::render(
                        "No matching plugins",
                        "Paste an npm:, git:, or local folder path above to install one directly.",
                        theme,
                    )
                    .into_any_element()],
                    theme,
                )
                .into_any_element(),
            );
        }

        cards
    }

    fn render_plugin_detail(
        &self,
        selected_id: &str,
        catalog: &[MarketplaceItem],
        installed_packages: &[(String, PathBuf)],
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut cards = Vec::new();

        let catalog_item = catalog
            .iter()
            .find(|item| item.id == selected_id || item.source == selected_id);
        let installed_match = installed_packages.iter().find(|(src, path)| {
            src == selected_id
                || PluginManifest::read(path).is_some_and(|m| m.name == selected_id)
                || catalog_item.is_some_and(|c| c.source == *src)
        });

        let manifest = installed_match
            .and_then(|(_, path)| PluginManifest::read(path))
            .or_else(|| catalog_item.and_then(|c| c.manifest.clone()));
        let name = catalog_item
            .map(|c| c.name.clone())
            .or_else(|| manifest.as_ref().map(|m| title_case(&m.name)))
            .unwrap_or_else(|| selected_id.to_string());
        let version = manifest
            .as_ref()
            .map(|m| m.version.clone())
            .or_else(|| catalog_item.map(|c| c.version.clone()))
            .unwrap_or_else(|| "0.1.0".to_string());
        let description = catalog_item
            .map(|c| c.description.clone())
            .unwrap_or_else(|| "Extension package for micro.".to_string());
        let icon_name = catalog_item.map(|c| c.icon).unwrap_or("puzzle");
        let is_installed = installed_match.is_some();
        let source = installed_match
            .map(|(src, _)| src.clone())
            .or_else(|| catalog_item.map(|c| c.source.clone()))
            .unwrap_or_else(|| selected_id.to_string());
        let path_opt = installed_match
            .map(|(_, p)| p.clone())
            .or_else(|| catalog_item.and_then(|c| c.path.clone()));

        // Subtle ghost breadcrumb (Slite pattern)
        let hover = theme.control_hover();
        let back_link = div()
            .id("plugin-detail-back")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.))
            .self_start()
            .px(px(6.))
            .py(px(4.))
            .rounded(theme::RADIUS_SM)
            .text_size(theme::TEXT_SMALL)
            .text_color(theme.text_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.plugins.selected = None;
                this.plugins.device_flow = None;
                this.plugins.token_open = false;
                cx.notify();
            }))
            .child(icon("chevron-left", theme::ICON_XSMALL, theme.text_muted))
            .child("All plugins");
        cards.push(back_link.into_any_element());

        // Hero card (Slite-style calm header)
        let hero = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .p(px(16.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.))
                    .min_w_0()
                    .child(plugin_icon_box(icon_name, px(40.), px(20.), theme))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_baseline()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(15.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(theme.text)
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme.text_muted)
                                            .child(format!("v{version}")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(theme::TEXT_SMALL)
                                    .text_color(theme.text_muted)
                                    .child(description),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .children(path_opt.filter(|p| p.exists()).map(|p| {
                        outline_button("plugin-detail-reveal", theme)
                            .child("Reveal")
                            .on_click(move |_, _, cx| cx.reveal_path(&p))
                    }))
                    .child(if is_installed {
                        let src = source.clone();
                        outline_button("plugin-detail-uninstall", theme)
                            .child("Uninstall")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.uninstall_plugin_source(src.clone(), cx);
                            }))
                            .into_any_element()
                    } else {
                        let src = source.clone();
                        primary_button("plugin-detail-install", "Install", theme)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.install_plugin_source(src.clone(), cx);
                            }))
                            .into_any_element()
                    }),
            );
        cards.push(card(theme).child(hero).into_any_element());

        // Account / Authentication
        if let Some(m) = &manifest
            && !m.auth_providers.is_empty()
        {
            let auth_store = PluginAuth::open().ok();
            let auth_rows: Vec<AnyElement> = m
                .auth_providers
                .iter()
                .enumerate()
                .map(|(idx, provider)| {
                    let connected = auth_store
                        .as_ref()
                        .is_some_and(|store| store.status(provider).connected);
                    self.render_plugin_auth_row(idx, provider, connected, theme, cx)
                })
                .collect();
            cards.push(SettingsSection::render("Account", auth_rows, theme).into_any_element());
        }

        // Contributed views (clean human labels, no raw JSON ids)
        if let Some(m) = &manifest {
            let mut view_rows: Vec<AnyElement> = Vec::new();
            for page in &m.contributes.pages {
                let placement = if page.footer {
                    "Sidebar page"
                } else {
                    "Workspace page"
                };
                view_rows.push(
                    SettingsRow::render(page.title.clone(), placement, theme).into_any_element(),
                );
            }
            for surface in &m.contributes.surfaces {
                view_rows.push(
                    SettingsRow::render(surface.title.clone(), "Right-panel surface", theme)
                        .into_any_element(),
                );
            }
            for detail in &m.contributes.thread_details {
                view_rows.push(
                    SettingsRow::render(detail.label.clone(), "Thread details block", theme)
                        .into_any_element(),
                );
            }
            if !view_rows.is_empty() {
                cards
                    .push(SettingsSection::render("Includes", view_rows, theme).into_any_element());
            }
        }

        // Permissions
        let caps = manifest
            .as_ref()
            .map(|m| m.capabilities.clone())
            .or_else(|| catalog_item.map(|c| c.capabilities.clone()))
            .unwrap_or_default();
        if !caps.is_empty() {
            let cap_rows: Vec<AnyElement> = caps
                .iter()
                .map(|cap| {
                    let (title, sub) = capability_row(cap);
                    SettingsRow::render(title, sub, theme).into_any_element()
                })
                .collect();
            cards.push(SettingsSection::render("Permissions", cap_rows, theme).into_any_element());
        }

        cards
    }

    fn render_plugin_auth_row(
        &self,
        idx: usize,
        provider: &ProviderDescriptor,
        connected: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let has_api_key = provider
            .methods
            .iter()
            .any(|m| matches!(m, MethodDescriptor::ApiKey { .. }));
        let oauth_method = provider.methods.iter().find(|m| {
            matches!(
                m,
                MethodDescriptor::OAuthDevice { .. } | MethodDescriptor::OAuthPkce { .. }
            )
        });
        let active_device = self
            .plugins
            .device_flow
            .as_ref()
            .filter(|d| d.provider_id == provider.id)
            .cloned();

        let provider_out = provider.clone();
        let provider_oauth = provider.clone();
        let provider_key = provider.clone();
        let oauth_clone = oauth_method.cloned();

        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(14.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(theme::TEXT_DEFAULT)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(provider.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().size(px(7.)).rounded_full().bg(if connected {
                                        theme.success()
                                    } else {
                                        theme.text_muted.opacity(0.4)
                                    }))
                                    .child(
                                        div()
                                            .text_size(theme::TEXT_SMALL)
                                            .text_color(theme.text_muted)
                                            .child(if connected {
                                                "Connected"
                                            } else {
                                                "Not connected"
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .when(
                                !connected && has_api_key && !self.plugins.token_open,
                                |row| {
                                    row.child(
                                        outline_button(("plugin-use-token", idx), theme)
                                            .child("Use token")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.plugins.token_open = true;
                                                cx.notify();
                                            })),
                                    )
                                },
                            )
                            .when(!connected && oauth_clone.is_some(), |row| {
                                let chosen = oauth_clone.clone().unwrap();
                                let prov = provider_oauth.clone();
                                row.child(
                                    primary_button(("plugin-oauth-btn", idx), "Connect", theme)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.start_plugin_oauth(
                                                prov.clone(),
                                                chosen.clone(),
                                                cx,
                                            );
                                        })),
                                )
                            })
                            .when(connected, |row| {
                                let prov = provider_out.clone();
                                row.child(
                                    outline_button(("plugin-signout-btn", idx), theme)
                                        .child("Disconnect")
                                        .on_click(cx.listener(move |_this, _, _, cx| {
                                            let prov = prov.clone();
                                            let prov_id = prov.id.clone();
                                            cx.spawn(async move |this, cx| {
                                                cx.background_executor()
                                                    .spawn(async move {
                                                        if let Ok(store) = PluginAuth::open() {
                                                            let _ = store.logout(&prov);
                                                        }
                                                    })
                                                    .await;
                                                let _ = this.update(cx, |this, cx| {
                                                    push_auth_update(&prov_id, false, cx);
                                                    this.load_integrations(cx);
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        })),
                                )
                            }),
                    ),
            )
            .children(active_device.map(|device| {
                super::oauth_flow::inline_device_flow_banner(
                    device.user_code,
                    device.verification_uri,
                    "Open browser",
                    theme,
                )
            }))
            .when(
                !connected && has_api_key && self.plugins.token_open,
                |card| {
                    let prov = provider_key.clone();
                    card.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                field_frame(false, theme)
                                    .flex_1()
                                    .h(px(30.))
                                    .px(px(8.))
                                    .child(self.plugins.key_input.clone()),
                            )
                            .child(
                                primary_button(("plugin-save-key", idx), "Save", theme).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        let token = this
                                            .plugins
                                            .key_input
                                            .read(cx)
                                            .text()
                                            .trim()
                                            .to_string();
                                        if token.is_empty() {
                                            return;
                                        }
                                        let prov = prov.clone();
                                        let prov_id = prov.id.clone();
                                        cx.spawn(async move |this, cx| {
                                            let result = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    let store = PluginAuth::open()?;
                                                    store.store_api_key(&prov, &token)
                                                })
                                                .await;
                                            let _ = this.update(cx, |this, cx| {
                                                match result {
                                                    Ok(()) => {
                                                        this.plugins
                                                            .key_input
                                                            .update(cx, |i, cx| i.set_text("", cx));
                                                        this.plugins.token_open = false;
                                                        push_auth_update(&prov_id, true, cx);
                                                        this.load_integrations(cx);
                                                    }
                                                    Err(err) => {
                                                        crate::toast::error(
                                                            "Could not save token",
                                                            err,
                                                            cx,
                                                        );
                                                    }
                                                }
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                        cx.notify();
                                    }),
                                ),
                            ),
                    )
                },
            )
            .into_any_element()
    }
}

fn plugin_icon_box(name: &'static str, box_size: Pixels, icon_size: Pixels, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(box_size)
        .rounded(theme::RADIUS_MD)
        .bg(theme.card_surface())
        .border_1()
        .border_color(theme.hairline())
        .child(icon(name, icon_size, theme.text))
}
