//! What the plugins that are running offer the app: pages, panel tabs, thread-details blocks, tool
//! renderers and mentions.
//!
//! The extension host says which views each extension registered; the package's manifest says how
//! to present them (a title, an icon, whether a page gets a button in the sidebar).

#![allow(dead_code)]

use micro_extensions::{Host, Registered};
use micro_plugin::PluginManifest;
use micro_runtime::host_pool::{PoolKey, Pooled};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

/// A view a plugin registered, and where to ask for it.
#[derive(Clone)]
pub struct ViewEntry {
    /// The package name, or the file it was loaded from.
    pub plugin: String,
    /// The extension file that registered it.
    pub extension: String,
    /// The id it was registered under.
    pub id: String,
    /// The host that runs it; `None` only in tests.
    pub host: Option<Arc<Host>>,
}

impl ViewEntry {
    pub fn key(&self) -> String {
        format!("{}:{}", self.plugin, self.id)
    }
}

impl std::fmt::Debug for ViewEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ViewEntry")
            .field("plugin", &self.plugin)
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct PageEntry {
    pub view: ViewEntry,
    pub title: String,
    pub icon: String,
    pub shortcut: Option<String>,
    /// Whether the page has a button in the sidebar footer.
    pub footer: bool,
}

#[derive(Clone, Debug)]
pub struct SurfaceEntry {
    pub view: ViewEntry,
    pub title: String,
    pub icon: String,
    /// Whether the panel's launcher offers it.
    pub launcher: bool,
    pub shortcut: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DetailsEntry {
    pub view: ViewEntry,
    pub label: String,
    pub default_visible: bool,
}

#[derive(Clone, Debug)]
pub struct MentionEntry {
    pub view: ViewEntry,
    pub trigger: String,
    pub description: String,
}

#[derive(Clone, Debug)]
pub struct PluginInfo {
    pub name: String,
    pub version: String,
    pub manifest: Option<Arc<PluginManifest>>,
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub plugins: Vec<PluginInfo>,
    pub pages: Vec<PageEntry>,
    pub surfaces: Vec<SurfaceEntry>,
    pub details: Vec<DetailsEntry>,
    /// Views that draw a tool's calls; the id is the tool's name.
    pub tool_renderers: Vec<ViewEntry>,
    pub mentions: Vec<MentionEntry>,
}

/// What one host offers.
pub struct Offer {
    pub key: PoolKey,
    pub host: Option<Arc<Host>>,
    pub extensions: Vec<Registered>,
}

impl Registry {
    /// What the running hosts offer. A plugin that more than one host loaded is shown from the
    /// global host, so it appears once.
    pub fn collect(hosts: &[Arc<Pooled>]) -> Registry {
        let offers: Vec<Offer> = hosts
            .iter()
            .map(|pooled| Offer {
                key: pooled.key.clone(),
                host: Some(Arc::clone(&pooled.host)),
                extensions: pooled.host.loaded().extensions.clone(),
            })
            .collect();
        Registry::from_offers(offers)
    }

    pub fn from_offers(mut offers: Vec<Offer>) -> Registry {
        // The global host first, then projects in a steady order.
        offers.sort_by(|a, b| match (&a.key, &b.key) {
            (PoolKey::Global, PoolKey::Global) => std::cmp::Ordering::Equal,
            (PoolKey::Global, _) => std::cmp::Ordering::Less,
            (_, PoolKey::Global) => std::cmp::Ordering::Greater,
            (PoolKey::Project(a), PoolKey::Project(b)) => a.cmp(b),
        });
        let mut registry = Registry::default();
        let mut seen_extensions = HashSet::new();
        for offer in offers {
            for extension in &offer.extensions {
                if !seen_extensions.insert(extension.path.clone()) {
                    continue;
                }
                registry.add(&offer, extension);
            }
        }
        registry
    }

    fn add(&mut self, offer: &Offer, extension: &Registered) {
        let manifest = PluginManifest::for_entry(Path::new(&extension.path)).map(Arc::new);
        let plugin = match &manifest {
            Some(manifest) => manifest.name.clone(),
            None => Path::new(&extension.path)
                .file_stem()
                .map(|stem| format!("file-{}", stem.to_string_lossy()))
                .unwrap_or_else(|| extension.path.clone()),
        };
        let view = |id: &str| ViewEntry {
            plugin: plugin.clone(),
            extension: extension.path.clone(),
            id: id.to_string(),
            host: offer.host.clone(),
        };
        let contributes = manifest.as_ref().map(|manifest| &manifest.contributes);
        let gui = &extension.gui;

        for id in &gui.pages {
            let declared = contributes.and_then(|c| c.pages.iter().find(|page| &page.id == id));
            self.pages.push(PageEntry {
                view: view(id),
                title: declared
                    .map(|page| page.title.clone())
                    .unwrap_or_else(|| id.clone()),
                icon: declared
                    .map(|page| page.icon.clone())
                    .unwrap_or_else(|| "puzzle".to_string()),
                shortcut: declared.and_then(|page| page.shortcut.clone()),
                footer: declared.is_some_and(|page| page.footer),
            });
        }
        for id in &gui.surfaces {
            let declared =
                contributes.and_then(|c| c.surfaces.iter().find(|surface| &surface.id == id));
            self.surfaces.push(SurfaceEntry {
                view: view(id),
                title: declared
                    .map(|surface| surface.title.clone())
                    .unwrap_or_else(|| id.clone()),
                icon: declared
                    .map(|surface| surface.icon.clone())
                    .unwrap_or_else(|| "puzzle".to_string()),
                launcher: declared.is_some_and(|surface| surface.launcher),
                shortcut: declared.and_then(|surface| surface.shortcut.clone()),
            });
        }
        for id in &gui.thread_details {
            let declared =
                contributes.and_then(|c| c.thread_details.iter().find(|block| &block.id == id));
            self.details.push(DetailsEntry {
                view: view(id),
                label: declared
                    .map(|block| block.label.clone())
                    .unwrap_or_else(|| id.clone()),
                default_visible: declared.map(|block| block.default_visible).unwrap_or(true),
            });
        }
        for tool in &gui.tool_renderers {
            self.tool_renderers.push(view(tool));
        }
        for id in &gui.mentions {
            let declared =
                contributes.and_then(|c| c.mentions.iter().find(|mention| &mention.id == id));
            // A mention without a declared trigger has nothing to be typed after.
            if let Some(declared) = declared {
                self.mentions.push(MentionEntry {
                    view: view(id),
                    trigger: declared.trigger.clone(),
                    description: declared.description.clone(),
                });
            }
        }
        if !gui.is_empty() && !self.plugins.iter().any(|known| known.name == plugin) {
            self.plugins.push(PluginInfo {
                name: plugin.clone(),
                version: manifest
                    .as_ref()
                    .map(|manifest| manifest.version.clone())
                    .unwrap_or_default(),
                manifest,
            });
        }
    }

    pub fn page(&self, plugin: &str, id: &str) -> Option<&PageEntry> {
        self.pages
            .iter()
            .find(|page| page.view.plugin == plugin && page.view.id == id)
    }

    pub fn surface(&self, plugin: &str, id: &str) -> Option<&SurfaceEntry> {
        self.surfaces
            .iter()
            .find(|surface| surface.view.plugin == plugin && surface.view.id == id)
    }

    /// A surface by its id alone, when only one plugin offers one of that id.
    pub fn surface_by_id(&self, id: &str) -> Option<&SurfaceEntry> {
        let mut found = self.surfaces.iter().filter(|surface| surface.view.id == id);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    pub fn page_by_id(&self, id: &str) -> Option<&PageEntry> {
        let mut found = self.pages.iter().filter(|page| page.view.id == id);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    pub fn tool_renderer(&self, tool: &str) -> Option<&ViewEntry> {
        self.tool_renderers.iter().find(|view| view.id == tool)
    }

    pub fn footer_pages(&self) -> impl Iterator<Item = &PageEntry> {
        self.pages.iter().filter(|page| page.footer)
    }

    pub fn launcher_surfaces(&self) -> impl Iterator<Item = &SurfaceEntry> {
        self.surfaces.iter().filter(|surface| surface.launcher)
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_extensions::GuiRegistrations;
    use std::path::PathBuf;

    fn package(root: &Path, name: &str, contributes: &str) -> String {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(
            root.join("package.json"),
            format!(r#"{{ "name": "{name}", "version": "1.2.3", "micro": {{ "contributes": {contributes} }} }}"#),
        )
        .unwrap();
        let entry = root.join("gui.tsx");
        std::fs::write(&entry, "").unwrap();
        entry.display().to_string()
    }

    fn registered(path: &str, gui: GuiRegistrations) -> Registered {
        Registered {
            path: path.to_string(),
            gui,
            ..Default::default()
        }
    }

    fn offer(key: PoolKey, extensions: Vec<Registered>) -> Offer {
        Offer {
            key,
            host: None,
            extensions,
        }
    }

    #[test]
    fn views_take_their_presentation_from_the_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let entry = package(
            &directory.path().join("issues"),
            "@micro/issues",
            r##"{ "pages": [{ "id": "issues", "title": "Issues", "icon": "circle-dot", "footer": true, "shortcut": "cmd-shift-i" }],
                  "surfaces": [{ "id": "detail", "title": "Issue", "icon": "circle-dot", "launcher": true }],
                  "threadDetails": [{ "id": "linked", "label": "Linked issues", "defaultVisible": false }],
                  "mentions": [{ "id": "issue", "trigger": "#", "description": "An issue" }] }"##,
        );
        let registry = Registry::from_offers(vec![offer(
            PoolKey::Global,
            vec![registered(
                &entry,
                GuiRegistrations {
                    pages: vec!["issues".into(), "undeclared".into()],
                    surfaces: vec!["detail".into()],
                    thread_details: vec!["linked".into()],
                    tool_renderers: vec!["link_issue".into()],
                    mentions: vec!["issue".into(), "no-trigger".into()],
                },
            )],
        )]);
        assert_eq!(registry.plugins.len(), 1);
        assert_eq!(registry.plugins[0].version, "1.2.3");
        let page = registry.page("@micro/issues", "issues").unwrap();
        assert_eq!(
            (page.title.as_str(), page.icon.as_str(), page.footer),
            ("Issues", "circle-dot", true)
        );
        assert_eq!(page.shortcut.as_deref(), Some("cmd-shift-i"));
        let plain = registry.page("@micro/issues", "undeclared").unwrap();
        assert_eq!(
            (plain.title.as_str(), plain.icon.as_str(), plain.footer),
            ("undeclared", "puzzle", false)
        );
        assert_eq!(registry.footer_pages().count(), 1);
        assert_eq!(registry.launcher_surfaces().count(), 1);
        assert!(!registry.details[0].default_visible);
        assert_eq!(registry.details[0].label, "Linked issues");
        assert!(registry.tool_renderer("link_issue").is_some());
        assert_eq!(
            registry.mentions.len(),
            1,
            "a mention with no trigger is not offered"
        );
        assert_eq!(registry.mentions[0].trigger, "#");
    }

    #[test]
    fn a_plugin_two_hosts_loaded_is_listed_once_from_the_global_host() {
        let directory = tempfile::tempdir().unwrap();
        let entry = package(&directory.path().join("a"), "a", r#"{}"#);
        let gui = GuiRegistrations {
            pages: vec!["home".into()],
            ..Default::default()
        };
        let registry = Registry::from_offers(vec![
            offer(
                PoolKey::Project(PathBuf::from("/work/app")),
                vec![registered(&entry, gui.clone())],
            ),
            offer(PoolKey::Global, vec![registered(&entry, gui)]),
        ]);
        assert_eq!(registry.pages.len(), 1);
        assert_eq!(registry.plugins.len(), 1);
    }

    #[test]
    fn a_page_is_found_by_id_only_when_one_plugin_has_it() {
        let directory = tempfile::tempdir().unwrap();
        let one = package(&directory.path().join("one"), "one", r#"{}"#);
        let two = package(&directory.path().join("two"), "two", r#"{}"#);
        let gui = |id: &str| GuiRegistrations {
            pages: vec![id.into()],
            ..Default::default()
        };
        let registry = Registry::from_offers(vec![offer(
            PoolKey::Global,
            vec![registered(&one, gui("home")), registered(&two, gui("home"))],
        )]);
        assert!(registry.page_by_id("home").is_none());
        assert!(registry.page("one", "home").is_some());
    }

    #[test]
    fn a_loose_file_is_named_after_itself() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("tool.tsx");
        std::fs::write(&path, "").unwrap();
        let registry = Registry::from_offers(vec![offer(
            PoolKey::Global,
            vec![registered(
                &path.display().to_string(),
                GuiRegistrations {
                    pages: vec!["x".into()],
                    ..Default::default()
                },
            )],
        )]);
        assert_eq!(registry.pages[0].view.plugin, "file-tool");
    }
}
