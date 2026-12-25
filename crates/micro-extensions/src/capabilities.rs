use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;

/// One thing an extension may be allowed to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Register tools the model may call.
    Tools,
    /// Register slash commands.
    Commands,
    /// Subscribe to what happens during a run.
    Events,
    /// Run a program.
    Exec,
    /// Run one of micro's own built-in tools.
    BuiltinTools,
    /// Stream a request through micro's provider clients.
    ProviderStream,
    /// Put a message into the conversation as though it had been typed.
    SendUserMessage,
    /// Show a message of its own beside the conversation.
    SendMessage,
    /// Write to the session log: keep an entry, label one, name the session.
    SessionWrite,
    /// Move the conversation: the model, the thinking level, compaction, forking, switching,
    /// reloading, interrupting, quitting.
    SessionControl,
    /// Change what the model is told: the system prompt, the conversation on its way to a request,
    /// the headers that request carries.
    Context,
    /// Draw on the screen and ask the reader questions.
    Ui,
    /// Declare a provider.
    Providers,
    /// Declare a command-line flag.
    Flags,
    /// Add an MCP server, which runs or is reached outside the command sandbox.
    McpServers,
    /// Read what the harness knows: projects, threads, their transcripts, and their entity links.
    HarnessRead,
    /// Act on the harness: start and steer threads, link entities, open pages and panels.
    HarnessControl,
    /// Keep data of its own in micro's data directory.
    Storage,
    /// Add views to the desktop app.
    Gui,
}

impl Capability {
    /// Every capability there is, in the order they are listed to a reader.
    pub const ALL: &'static [Capability] = &[
        Capability::Tools,
        Capability::Commands,
        Capability::Events,
        Capability::Exec,
        Capability::BuiltinTools,
        Capability::ProviderStream,
        Capability::SendUserMessage,
        Capability::SendMessage,
        Capability::SessionWrite,
        Capability::SessionControl,
        Capability::Context,
        Capability::Ui,
        Capability::Providers,
        Capability::Flags,
        Capability::McpServers,
        Capability::HarnessRead,
        Capability::HarnessControl,
        Capability::Storage,
        Capability::Gui,
    ];

    /// What this is called in a manifest and in the ledger.
    pub fn as_str(&self) -> &'static str {
        match self {
            Capability::Tools => "tools",
            Capability::Commands => "commands",
            Capability::Events => "events",
            Capability::Exec => "exec",
            Capability::BuiltinTools => "builtin_tools",
            Capability::ProviderStream => "provider_stream",
            Capability::SendUserMessage => "send_user_message",
            Capability::SendMessage => "send_message",
            Capability::SessionWrite => "session_write",
            Capability::SessionControl => "session_control",
            Capability::Context => "context",
            Capability::Ui => "ui",
            Capability::Providers => "providers",
            Capability::Flags => "flags",
            Capability::McpServers => "mcp_servers",
            Capability::HarnessRead => "harness_read",
            Capability::HarnessControl => "harness_control",
            Capability::Storage => "storage",
            Capability::Gui => "gui",
        }
    }

    /// The capability a name stands for, or nothing when it names none.
    pub fn parse(name: &str) -> Option<Capability> {
        let normalized: String = name
            .trim()
            .chars()
            .flat_map(|letter| match letter {
                ':' => vec!['_'],
                c if c.is_ascii_uppercase() => vec!['_', c.to_ascii_lowercase()],
                c => vec![c],
            })
            .collect();
        Capability::ALL
            .iter()
            .find(|capability| capability.as_str() == normalized)
            .copied()
    }
}

impl std::fmt::Display for Capability {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.pad(self.as_str())
    }
}

/// What one extension may do, and how that was settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub path: String,
    /// What a reader calls it: the package name where there is one, the file otherwise.
    pub name: String,

    pub declared: bool,
    pub allowed: BTreeSet<Capability>,
    /// What it may reach, as `network:<host>` and `auth:<provider>` names.
    pub scopes: BTreeSet<String>,
}

impl Grant {
    pub fn allows(&self, capability: Capability) -> bool {
        self.allowed.contains(&capability)
    }

    pub fn listed(&self) -> Vec<&'static str> {
        Capability::ALL
            .iter()
            .filter(|capability| self.allowed.contains(capability))
            .map(Capability::as_str)
            .collect()
    }

    /// The values of every granted `prefix:value` scope.
    pub fn scoped(&self, prefix: &str) -> Vec<String> {
        let lead = format!("{prefix}:");
        self.scopes
            .iter()
            .filter_map(|scope| scope.strip_prefix(&lead))
            .map(str::to_string)
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Grants {
    grants: Vec<Grant>,
}

impl Grants {
    pub fn new(grants: Vec<Grant>) -> Grants {
        Grants { grants }
    }

    /// Whether this ask is one the extension that made it may make.
    pub fn allows(&self, path: Option<&str>, capability: Capability) -> bool {
        match self.grant(path) {
            Some(grant) => grant.allows(capability),
            None => true,
        }
    }

    pub fn grant(&self, path: Option<&str>) -> Option<&Grant> {
        let path = path?;
        self.grants.iter().find(|grant| grant.path == path)
    }

    /// What to call whoever made this ask.
    pub fn name_of(&self, path: Option<&str>) -> String {
        match self.grant(path) {
            Some(grant) => grant.name.clone(),
            None => path.unwrap_or("an extension").to_string(),
        }
    }

    /// The values of the `prefix:value` scopes an extension was granted, such as every host it may
    /// reach. An ask from nobody this run loaded is attributable to no one and gets none.
    pub fn scoped(&self, path: Option<&str>, prefix: &str) -> Vec<String> {
        self.grant(path)
            .map(|grant| grant.scoped(prefix))
            .unwrap_or_default()
    }

    pub fn all(&self) -> &[Grant] {
        &self.grants
    }

    pub fn is_empty(&self) -> bool {
        self.grants.is_empty()
    }
}

/// The capability set an extension would need for what it registered.
pub fn derived(registered: &crate::Registered) -> BTreeSet<Capability> {
    let mut allowed = BTreeSet::new();
    if !registered.tools.is_empty() {
        allowed.insert(Capability::Tools);
    }
    if !registered.commands.is_empty() {
        allowed.insert(Capability::Commands);
    }
    if !registered.events.is_empty() {
        allowed.insert(Capability::Events);
    }
    if !registered.flags.is_empty() {
        allowed.insert(Capability::Flags);
    }
    if !registered.providers.is_empty() {
        allowed.insert(Capability::Providers);
    }
    if !registered.mcp_servers.is_empty() {
        allowed.insert(Capability::McpServers);
    }
    allowed.extend([
        Capability::Exec,
        Capability::BuiltinTools,
        Capability::ProviderStream,
        Capability::SendUserMessage,
        Capability::SendMessage,
        Capability::SessionWrite,
        Capability::SessionControl,
        Capability::Context,
        Capability::Ui,
    ]);
    allowed
}

/// The set named in a list of capability names, and the names that stand for nothing.
pub fn parse_all(names: &[String]) -> (BTreeSet<Capability>, Vec<String>) {
    let mut allowed = BTreeSet::new();
    let mut unknown = Vec::new();
    for name in names {
        if is_scoped(name) {
            continue;
        }
        match Capability::parse(name) {
            Some(capability) => {
                allowed.insert(capability);
            }
            None => unknown.push(name.clone()),
        }
    }
    (allowed, unknown)
}

/// The scopes in a list of capability names: `network:<host>` and `auth:<provider>`.
pub fn scopes_in(names: &[String]) -> BTreeSet<String> {
    names
        .iter()
        .map(|name| name.trim())
        .filter(|name| is_scoped(name))
        .map(str::to_string)
        .collect()
}

/// Whether a capability name carries a value after a colon, as `network:api.github.com` does.
pub fn is_scoped(name: &str) -> bool {
    let name = name.trim();
    ["network:", "auth:"].iter().any(|prefix| {
        name.strip_prefix(prefix)
            .is_some_and(|value| !value.trim().is_empty())
    })
}

/// What a package's own `package.json` declares its extensions may do.
pub fn declared(entry: &Path) -> Option<Vec<String>> {
    crate::plugin::manifest::declared_capabilities(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extension_that_adds_mcp_servers_needs_the_capability_for_it() {
        let registered: crate::Registered = serde_json::from_value(serde_json::json!({
            "path": "/x/servers.ts",
            "mcp_servers": [{ "name": "docs", "config": { "url": "https://x/mcp" } }],
        }))
        .unwrap();
        assert_eq!(registered.mcp_servers[0].name, "docs");
        assert!(derived(&registered).contains(&Capability::McpServers));
        assert_eq!(
            Capability::parse("mcpServers"),
            Some(Capability::McpServers)
        );
    }

    #[test]
    fn every_capability_reads_back_from_the_name_it_is_written_as() {
        for capability in Capability::ALL {
            assert_eq!(Capability::parse(capability.as_str()), Some(*capability));
        }
        assert_eq!(Capability::parse("telepathy"), None);
    }

    /// A manifest lives in a `package.json`, where the convention around it is camelCase.
    #[test]
    fn a_camel_cased_name_means_the_same_capability() {
        assert_eq!(
            Capability::parse("builtinTools"),
            Some(Capability::BuiltinTools)
        );
        assert_eq!(
            Capability::parse("sendUserMessage"),
            Some(Capability::SendUserMessage)
        );
        assert_eq!(Capability::parse("  exec "), Some(Capability::Exec));
    }

    #[test]
    fn the_platform_capabilities_read_back_from_their_names() {
        for (name, capability) in [
            ("harness_read", Capability::HarnessRead),
            ("harnessControl", Capability::HarnessControl),
            ("storage", Capability::Storage),
            ("gui", Capability::Gui),
        ] {
            assert_eq!(Capability::parse(name), Some(capability), "{name}");
        }
    }

    #[test]
    fn a_scoped_name_is_a_scope_and_not_an_unknown_capability() {
        let names: Vec<String> = [
            "tools",
            "network:api.github.com",
            "auth:github",
            "network:",
            "telepathy",
        ]
        .iter()
        .map(|name| name.to_string())
        .collect();
        let (allowed, unknown) = parse_all(&names);
        assert!(allowed.contains(&Capability::Tools));
        assert_eq!(unknown, ["network:", "telepathy"]);
        let scopes = scopes_in(&names);
        assert!(scopes.contains("network:api.github.com"));
        assert!(scopes.contains("auth:github"));
        assert_eq!(scopes.len(), 2);

        let grant = Grant {
            path: "/x/a.ts".into(),
            name: "a".into(),
            declared: true,
            allowed,
            scopes,
        };
        assert_eq!(grant.scoped("network"), ["api.github.com"]);
        assert_eq!(
            Grants::new(vec![grant]).scoped(Some("/x/a.ts"), "auth"),
            ["github"]
        );
        assert!(Grants::default()
            .scoped(Some("/nowhere.ts"), "auth")
            .is_empty());
    }

    #[test]
    fn a_name_that_stands_for_nothing_is_reported_rather_than_dropped() {
        let (allowed, unknown) = parse_all(&["exec".into(), "telepathy".into()]);
        assert!(allowed.contains(&Capability::Exec));
        assert_eq!(unknown, vec!["telepathy".to_string()]);
    }

    /// An ask from a path this run never loaded is not attributable to anyone.
    #[test]
    fn an_ask_from_nobody_is_allowed() {
        let grants = Grants::default();
        assert!(grants.allows(None, Capability::Exec));
        assert!(grants.allows(Some("/nowhere.ts"), Capability::Exec));
        assert_eq!(grants.name_of(Some("/nowhere.ts")), "/nowhere.ts");
    }

    #[test]
    fn a_declared_manifest_is_read_from_above_the_entry_file() {
        let root = std::env::temp_dir().join(format!(
            "micro-capabilities-manifest-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(root.join("dist")).unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{ "name": "thing", "micro": { "capabilities": ["tools", "exec"] } }"#,
        )
        .unwrap();
        std::fs::write(root.join("dist/index.js"), "export default () => {}").unwrap();

        let declared = declared(&root.join("dist/index.js")).expect("the manifest is found");
        assert_eq!(declared, vec!["tools".to_string(), "exec".to_string()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_legacy_set_covers_what_was_registered_and_what_cannot_be_seen() {
        let registered = crate::Registered {
            path: "/x/thing.ts".into(),
            tools: vec![crate::RegisteredTool {
                name: "thing".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let allowed = derived(&registered);
        assert!(allowed.contains(&Capability::Tools));
        assert!(
            !allowed.contains(&Capability::Commands),
            "nothing registered a command"
        );
        assert!(allowed.contains(&Capability::Exec));
        assert!(allowed.contains(&Capability::SessionControl));
    }
}
