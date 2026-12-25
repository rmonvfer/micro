//! The tools the model can call, and the trait every tool implements.

mod access;
mod bash;
mod call;
mod deferred;
mod docs;
mod files;
mod fuzzy;
mod guard;
pub mod images;
mod mutations;
mod paths;
mod search;
pub mod summary;

pub use access::AccessApproval;
pub use access::AccessApprover;
pub use access::AccessCapability;
pub use access::AccessRequest;
pub use access::RequestSandboxAccess;
pub use bash::Bash;
pub use call::spill;
pub use call::CallableTool;
pub use call::Loadout;
pub use call::LoadoutChanges;
pub use call::NestedOutcome;
pub use call::ToolCaller;
pub use call::ToolContext;
pub use call::ToolOutput;
pub use deferred::Arrivals;
pub use deferred::Expected;
pub use deferred::ToolSearch;
pub use docs::MicroDocs;
pub use files::Edit;
pub use files::Ls;
pub use files::MultiEdit;
pub use files::Read;
pub use files::Write;
pub use guard::Guard;
pub use search::Find;
pub use search::Grep;
pub use summary::describe_call;
pub use summary::ToolKind;
pub use summary::ToolSummary;

use async_trait::async_trait;
use micro_types::ContentBlock;
use micro_types::ToolAnnotations;
use micro_types::ToolDefinition;
use micro_types::ToolExecutionMode;
use micro_types::ToolExposure;
use micro_types::ToolNamespace;
use serde_json::Value;
use std::ffi::OsStr;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

/// Output longer than this is truncated before it reaches the model.
pub const MAX_OUTPUT_CHARS: usize = 30_000;

/// A capability the model can invoke.
#[async_trait]
pub trait Tool: Send + Sync {
    fn definition(&self) -> ToolDefinition;

    /// How the model reaches this tool: declared to it, or found by searching, or only through
    /// other tools.
    fn exposure(&self) -> ToolExposure {
        ToolExposure::Direct
    }

    /// The group this tool belongs to, such as the MCP server that offers it.
    fn namespace(&self) -> Option<ToolNamespace> {
        None
    }

    /// Hints about what the tool does.
    fn annotations(&self) -> Option<ToolAnnotations> {
        None
    }

    /// The JSON Schema of the data the tool answers with in `ToolOutput::structured`, for tools
    /// whose answer is data rather than text.
    fn output_schema(&self) -> Option<Value> {
        None
    }

    /// Change how the run's tools are presented to the model while this one is declared, for a
    /// tool that orchestrates the others.
    fn prepare_loadout(&self, loadout: &Loadout) -> LoadoutChanges {
        let _ = loadout;
        LoadoutChanges::default()
    }

    /// Whether this tool must run alone among a turn's tool calls, or may run alongside them.
    fn execution_mode(&self) -> Option<ToolExecutionMode> {
        None
    }

    async fn execute(&self, arguments: &Value) -> Result<String, String>;

    /// Run, reporting what is happening as it happens.
    async fn execute_reporting(
        &self,
        arguments: &Value,
        progress: &Progress,
    ) -> Result<String, String> {
        let _ = progress;
        self.execute(arguments).await
    }

    async fn execute_content(
        &self,
        arguments: &Value,
        progress: &Progress,
    ) -> Result<Vec<ContentBlock>, String> {
        self.execute_reporting(arguments, progress)
            .await
            .map(|text| vec![ContentBlock::text(text)])
    }

    /// Answer one call, with everything the run hands a tool while it runs.
    async fn call(&self, arguments: &Value, context: &ToolContext<'_>) -> ToolOutput {
        ToolOutput::from_result(self.execute_content(arguments, &context.progress).await)
    }
}

/// Where a tool says what it is doing while it does it.
#[derive(Clone, Default)]
pub struct Progress {
    sender: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

impl Progress {
    pub fn new(sender: tokio::sync::mpsc::UnboundedSender<String>) -> Self {
        Progress {
            sender: Some(sender),
        }
    }

    /// Say what has happened so far.
    pub fn report(&self, text: impl Into<String>) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(text.into());
        }
    }
}

/// The default tool set, rooted at `root` and held to `guard`'s policy.
pub fn builtin_tools(root: impl Into<PathBuf>, guard: Guard) -> Vec<Arc<dyn Tool>> {
    let root = root.into();
    vec![
        Arc::new(Read::new(root.clone(), guard.clone())),
        Arc::new(Write::new(root.clone(), guard.clone())),
        Arc::new(Edit::new(root.clone(), guard.clone())),
        Arc::new(MultiEdit::new(root.clone(), guard.clone())),
        Arc::new(Ls::new(root.clone(), guard.clone())),
        Arc::new(Grep::new(root.clone(), guard.clone())),
        Arc::new(Find::new(root.clone(), guard.clone())),
        Arc::new(MicroDocs::new()),
        Arc::new(Bash::new(root, guard)),
    ]
}

/// Resolve a model-supplied path to the file it names, wherever that is. A relative path joins the
/// workspace root, `~` and a leading `~/` stand for the home directory, and symlinks are followed.
pub(crate) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String> {
    resolve_with_home(root, path, std::env::var_os("HOME").as_deref())
}

/// `resolve`, with `~` standing for `home`. Without a home directory `~` is an ordinary name.
fn resolve_with_home(root: &Path, path: &str, home: Option<&OsStr>) -> Result<PathBuf, String> {
    if path.trim().is_empty() {
        return Err("path must not be empty".to_string());
    }
    let requested = Path::new(path);
    let home = home.filter(|home| !home.is_empty());
    let expanded = match (requested.strip_prefix("~"), home) {
        (Ok(below), Some(home)) => Path::new(home).join(below),
        _ => requested.to_path_buf(),
    };
    Ok(paths::resolve(root, &expanded))
}

/// Describe a path argument to the model, with the rule every file tool resolves it by.
pub(crate) fn path_description(purpose: &str) -> String {
    format!(
        "{purpose}. Relative paths resolve against the workspace root; absolute paths and ~ are \
         accepted"
    )
}

/// Truncate long output around the middle, keeping the head and tail the model needs.
pub(crate) fn truncate(text: &str) -> String {
    if text.chars().count() <= MAX_OUTPUT_CHARS {
        return text.to_string();
    }
    let head: String = text.chars().take(MAX_OUTPUT_CHARS / 2).collect();
    let tail: String = text
        .chars()
        .skip(text.chars().count() - MAX_OUTPUT_CHARS / 2)
        .collect();
    let omitted = text.chars().count() - MAX_OUTPUT_CHARS;
    format!("{head}\n\n… {omitted} characters omitted …\n\n{tail}")
}

pub(crate) fn required_str(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing required argument: {key}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("micro-tools-resolve-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("workspace")).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn a_relative_path_joins_the_root() {
        let root = scratch("relative").join("workspace");
        assert_eq!(resolve(&root, "a/b.txt").unwrap(), root.join("a/b.txt"));
    }

    #[test]
    fn traversal_that_stays_inside_the_root_is_allowed() {
        let root = Path::new("/work");
        assert_eq!(
            resolve(root, "src/../README.md").unwrap(),
            PathBuf::from("/work/README.md")
        );
    }

    #[test]
    fn a_parent_path_leaves_the_root() {
        let base = scratch("parent");
        let root = base.join("workspace");
        assert_eq!(resolve(&root, "../x").unwrap(), base.join("x"));
    }

    #[test]
    fn an_absolute_path_is_used_as_given() {
        let base = scratch("absolute");
        let root = base.join("workspace");
        let file = base.join("other/f");
        assert_eq!(resolve(&root, file.to_str().unwrap()).unwrap(), file);
    }

    #[test]
    fn a_tilde_expands_from_home() {
        let base = scratch("tilde");
        let root = base.join("workspace");
        let home = base.join("home");
        std::fs::create_dir(&home).unwrap();
        let expand = |path| resolve_with_home(&root, path, Some(home.as_os_str())).unwrap();

        assert_eq!(expand("~/n.md"), home.join("n.md"));
        assert_eq!(expand("~"), home);
        assert_eq!(expand("~//n.md"), home.join("n.md"));
    }

    #[test]
    fn a_tilde_is_literal_without_a_home() {
        let root = scratch("tilde-homeless").join("workspace");
        for home in [None, Some(OsStr::new(""))] {
            assert_eq!(
                resolve_with_home(&root, "~/n.md", home).unwrap(),
                root.join("~/n.md")
            );
        }
    }

    #[test]
    fn a_named_tilde_is_literal() {
        let root = scratch("named-tilde").join("workspace");
        assert_eq!(resolve(&root, "~bob/x").unwrap(), root.join("~bob/x"));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_out_of_the_root_is_followed() {
        let base = scratch("symlink");
        let root = base.join("workspace");
        let outside = base.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

        assert_eq!(resolve(&root, "link/f").unwrap(), outside.join("f"));
    }

    #[test]
    fn an_empty_path_is_refused() {
        let root = Path::new("/work");
        for path in ["", "  "] {
            assert_eq!(resolve(root, path).unwrap_err(), "path must not be empty");
        }
    }

    #[test]
    fn short_output_is_returned_verbatim() {
        assert_eq!(truncate("hello"), "hello");
    }

    #[test]
    fn long_output_keeps_head_and_tail() {
        let text = "a".repeat(MAX_OUTPUT_CHARS + 100);
        let truncated = truncate(&text);
        assert!(truncated.contains("characters omitted"));
        assert!(truncated.len() < text.len());
    }
}
