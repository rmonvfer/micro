//! Shared command/autocomplete menu item contract.

use serde::Deserialize;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuItem {
    /// The command name or value that gets inserted.
    pub value: String,
    /// The argument hint and description shown beside `value`.
    pub description: String,
}
