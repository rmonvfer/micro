//! What the interface is asked to do from outside it.
//!
//! Defined in `micro-ui-core::ui` so headless, CLI, TUI, and GUI hosts share the same protocol
//! without depending on the terminal interface.

pub use micro_ui_core::ui::*;
