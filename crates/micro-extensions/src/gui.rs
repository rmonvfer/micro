//! The GUI wire protocol, Rust side: what the `@micro/ui` runtime in the Bun host registers and
//! the patches it sends to the renderer.

use serde::Deserialize;
use serde_json::Value;

/// The views an extension registered through `micro.gui`, by id.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct GuiRegistrations {
    #[serde(default)]
    pub pages: Vec<String>,
    #[serde(default)]
    pub surfaces: Vec<String>,
    #[serde(default)]
    pub thread_details: Vec<String>,
    #[serde(default)]
    pub tool_renderers: Vec<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
}

impl GuiRegistrations {
    /// Whether nothing was registered.
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
            && self.surfaces.is_empty()
            && self.thread_details.is_empty()
            && self.tool_renderers.is_empty()
            && self.mentions.is_empty()
    }
}

/// One change to a view instance's retained node tree. Props are encoded as the protocol says:
/// a function is `{"$cb": n}`, a slot element is `{"$node": id}`, and in `SetProps` a `null`
/// value removes the key.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GuiOp {
    Create { id: u64, kind: String, props: Value },
    SetProps { id: u64, props: Value },
    SetChildren { id: u64, children: Vec<u64> },
    Remove { id: u64 },
    Root { id: u64 },
}

/// The ops one microtask flush produced for one instance, in the order to apply them.
#[derive(Debug, Clone, PartialEq)]
pub struct GuiPatch {
    pub instance_id: String,
    pub seq: u64,
    pub ops: Vec<GuiOp>,
}

impl GuiPatch {
    /// Read a `gui_patch` message. Ops this side does not know are skipped.
    pub(crate) fn from_message(message: &Value) -> Option<GuiPatch> {
        let instance_id = message.get("instance_id")?.as_str()?.to_string();
        let seq = message.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let ops = message
            .get("ops")
            .and_then(Value::as_array)
            .map(|ops| {
                ops.iter()
                    .filter_map(|op| serde_json::from_value(op.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Some(GuiPatch {
            instance_id,
            seq,
            ops,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_is_read_from_the_wire() {
        let patch = GuiPatch::from_message(&serde_json::json!({
            "type": "gui_patch",
            "instance_id": "page:issues:1",
            "seq": 3,
            "ops": [
                { "op": "create", "id": 2, "kind": "Text", "props": { "text": "hi" } },
                { "op": "set_children", "id": 1, "children": [2] },
                { "op": "set_props", "id": 2, "props": { "tone": null } },
                { "op": "remove", "id": 9 },
                { "op": "root", "id": 1 },
                { "op": "future" },
            ],
        }))
        .unwrap();
        assert_eq!(patch.instance_id, "page:issues:1");
        assert_eq!(patch.seq, 3);
        assert_eq!(patch.ops.len(), 5);
        assert_eq!(
            patch.ops[0],
            GuiOp::Create {
                id: 2,
                kind: "Text".into(),
                props: serde_json::json!({ "text": "hi" })
            }
        );
        assert_eq!(patch.ops[4], GuiOp::Root { id: 1 });
    }

    #[test]
    fn registrations_default_to_empty() {
        let registered: GuiRegistrations =
            serde_json::from_value(serde_json::json!({ "pages": ["issues"] })).unwrap();
        assert_eq!(registered.pages, vec!["issues"]);
        assert!(registered.surfaces.is_empty());
        assert!(!registered.is_empty());
        assert!(GuiRegistrations::default().is_empty());
    }
}
