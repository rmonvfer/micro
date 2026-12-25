//! Headless micro runtime: resolves models, credentials, tools, extensions, MCP servers,
//! and sessions into a ready agent with zero UI or CLI dependencies.

pub mod access;
pub(crate) mod archive;
pub mod attachments;
pub mod browser_tool;
pub(crate) mod bug_report;
pub mod capabilities;
pub mod codemode;
pub(crate) mod codemode_models;
pub mod codex_models;
pub mod commands;
pub(crate) mod default_tools;
pub(crate) mod extension_broker;
pub mod extensions;
pub mod gui_bridge;
pub mod harness;
pub mod host_pool;
pub mod login_options;
pub mod mcp;
pub mod model_registry;
pub(crate) mod plugin_platform;
mod questionnaire;
pub mod remote;
pub mod runtime;
pub mod sandbox;
pub(crate) mod share;
pub mod tasks;
pub(crate) mod virtual_models;

pub use commands::CliCommands as SessionController;
pub use login_options::login_options;
pub use runtime::{LoadedResources, ResourceSection, SurfaceCapabilities};
