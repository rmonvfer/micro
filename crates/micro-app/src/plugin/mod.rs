//! Views that plugins draw in the desktop app.
//!
//! A plugin's code runs in an extension host and describes its views as a tree of native
//! components. This module keeps that tree, draws it, and finds the plugin the app should show.

mod hub;
mod registry;
mod render;
pub(crate) mod tree;
mod view;

pub(crate) use hub::{show_notice, HarnessRequest, HubEvent, PluginHub};
pub(crate) use view::PluginView;
