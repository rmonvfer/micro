//! Shared command/autocomplete menu item contract.

use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuItem {
    /// The command name or value that gets inserted.
    pub value: String,
    /// The argument hint and description shown beside `value`.
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Value>,
}

impl MenuItem {
    /// Construct a menu row from an extension's `AutocompleteItem` JSON object.
    pub fn from_extension_item(raw: Value) -> Option<MenuItem> {
        let label = raw.get("label").and_then(Value::as_str)?.to_string();
        let description = raw
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Some(MenuItem {
            value: label,
            description,
            raw: Some(raw),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_extension_autocomplete_item() {
        let item = MenuItem::from_extension_item(serde_json::json!({
            "label": "deploy",
            "description": "Deploy staging"
        }))
        .unwrap();
        assert_eq!(item.value, "deploy");
        assert_eq!(item.description, "Deploy staging");
        assert!(item.raw.is_some());
    }
}
