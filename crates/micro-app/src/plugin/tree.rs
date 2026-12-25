//! The retained node tree of one plugin view, kept in step with the patches the plugin's runtime
//! sends. Painting reads this tree; nothing in it waits on the plugin.

use micro_extensions::GuiOp;
use micro_extensions::GuiPatch;
use serde_json::Map;
use serde_json::Value;
use std::collections::HashMap;

/// One element of a view.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: String,
    pub props: Map<String, Value>,
    pub children: Vec<u64>,
}

impl Node {
    /// A text prop, if the plugin gave one.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.props.get(name).and_then(Value::as_str)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.props
            .get(name)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.props.get(name).and_then(Value::as_f64)
    }

    /// The id of the callback a prop holds, when it holds one.
    pub fn callback(&self, name: &str) -> Option<u64> {
        self.props.get(name)?.get("$cb")?.as_u64()
    }

    /// The id of the node a slot prop holds, when it holds one.
    pub fn slot(&self, name: &str) -> Option<u64> {
        slot_of(self.props.get(name)?)
    }
}

/// The node id a slot value names.
pub fn slot_of(value: &Value) -> Option<u64> {
    value.get("$node")?.as_u64()
}

/// A callback id out of a prop value.
#[allow(dead_code)]
pub fn callback_of(value: &Value) -> Option<u64> {
    value.get("$cb")?.as_u64()
}

/// Everything a view is made of.
#[derive(Debug, Default)]
pub struct Tree {
    nodes: HashMap<u64, Node>,
    root: Option<u64>,
    /// The `seq` of the last patch applied, to notice one that went missing.
    seq: u64,
}

/// Maximum allowed nesting depth in a plugin view tree.
pub const MAX_TREE_DEPTH: usize = 128;

/// Why a patch could not be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// A patch did not follow the one before it, so the tree may have drifted.
    Gap {
        expected: u64,
        got: u64,
    },
    UnknownNode(u64),
    /// A node references one of its own ancestors, forming a cycle.
    Cycle(u64),
    /// The tree exceeded `MAX_TREE_DEPTH`.
    DepthExceeded {
        max: usize,
    },
}

impl std::fmt::Display for PatchError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatchError::Gap { expected, got } => {
                write!(
                    formatter,
                    "the view missed an update (expected {expected}, got {got})"
                )
            }
            PatchError::UnknownNode(id) => {
                write!(formatter, "an update named node {id}, which is not there")
            }
            PatchError::Cycle(id) => {
                write!(formatter, "the view tree contains a cycle at node {id}")
            }
            PatchError::DepthExceeded { max } => {
                write!(
                    formatter,
                    "the view tree exceeded the maximum depth of {max}"
                )
            }
        }
    }
}

#[allow(dead_code)]
impl Tree {
    pub fn root(&self) -> Option<u64> {
        self.root
    }

    pub fn get(&self, id: u64) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The children of a node, as nodes, skipping any that are not there.
    pub fn children_of(&self, id: u64) -> Vec<(u64, &Node)> {
        self.get(id)
            .map(|node| {
                node.children
                    .iter()
                    .filter_map(|child| self.get(*child).map(|node| (*child, node)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Apply one patch. A patch out of order is refused, since everything after it would be built
    /// on a tree that is not the plugin's.
    pub fn apply(&mut self, patch: &GuiPatch) -> Result<(), PatchError> {
        // The first patch of an instance may start anywhere; after that they count up by one.
        if self.seq != 0 && patch.seq != 0 && patch.seq != self.seq + 1 {
            return Err(PatchError::Gap {
                expected: self.seq + 1,
                got: patch.seq,
            });
        }
        for op in &patch.ops {
            match op {
                GuiOp::Create { id, kind, props } => {
                    self.nodes.insert(
                        *id,
                        Node {
                            kind: kind.clone(),
                            props: props.as_object().cloned().unwrap_or_default(),
                            children: Vec::new(),
                        },
                    );
                }
                GuiOp::SetProps { id, props } => {
                    let node = self.nodes.get_mut(id).ok_or(PatchError::UnknownNode(*id))?;
                    if let Some(changed) = props.as_object() {
                        for (name, value) in changed {
                            if value.is_null() {
                                node.props.remove(name);
                            } else {
                                node.props.insert(name.clone(), value.clone());
                            }
                        }
                    }
                }
                GuiOp::SetChildren { id, children } => {
                    let node = self.nodes.get_mut(id).ok_or(PatchError::UnknownNode(*id))?;
                    node.children = children.clone();
                }
                GuiOp::Remove { id } => self.remove(*id),
                GuiOp::Root { id } => self.root = Some(*id),
            }
        }
        self.validate_structure()?;
        if patch.seq != 0 {
            self.seq = patch.seq;
        }
        Ok(())
    }

    /// Reject cycles and excessive nesting depth across both child lists and slot props.
    fn validate_structure(&self) -> Result<(), PatchError> {
        use std::collections::HashSet;
        let Some(root) = self.root else {
            return Ok(());
        };
        let mut active = HashSet::new();
        let mut visited = HashSet::new();
        let mut stack: Vec<(u64, usize, bool)> = vec![(root, 1, false)];
        while let Some((id, depth, leaving)) = stack.pop() {
            if leaving {
                active.remove(&id);
                visited.insert(id);
                continue;
            }
            if active.contains(&id) {
                return Err(PatchError::Cycle(id));
            }
            if depth > MAX_TREE_DEPTH {
                return Err(PatchError::DepthExceeded {
                    max: MAX_TREE_DEPTH,
                });
            }
            if visited.contains(&id) {
                continue;
            }
            let Some(node) = self.nodes.get(&id) else {
                continue;
            };
            active.insert(id);
            stack.push((id, depth, true));
            for &child in node.children.iter().rev() {
                stack.push((child, depth + 1, false));
            }
            for slot in node.props.values().filter_map(slot_of) {
                stack.push((slot, depth + 1, false));
            }
        }
        Ok(())
    }

    /// Drop a node and everything beneath it, whether by child or by slot.
    fn remove(&mut self, id: u64) {
        let mut doomed = vec![id];
        while let Some(next) = doomed.pop() {
            let Some(node) = self.nodes.remove(&next) else {
                continue;
            };
            doomed.extend(node.children);
            doomed.extend(node.props.values().filter_map(slot_of));
        }
        if self.root == Some(id) {
            self.root = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn patch(seq: u64, ops: Vec<GuiOp>) -> GuiPatch {
        GuiPatch {
            instance_id: "page:issues:1".into(),
            seq,
            ops,
        }
    }

    fn create(id: u64, kind: &str, props: Value) -> GuiOp {
        GuiOp::Create {
            id,
            kind: kind.into(),
            props,
        }
    }

    #[test]
    fn a_first_patch_builds_the_tree() {
        let mut tree = Tree::default();
        tree.apply(&patch(
            1,
            vec![
                create(1, "Column", json!({ "gap": 2 })),
                create(2, "Text", json!({ "text": "hello" })),
                GuiOp::SetChildren {
                    id: 1,
                    children: vec![2],
                },
                GuiOp::Root { id: 1 },
            ],
        ))
        .unwrap();
        assert_eq!(tree.root(), Some(1));
        assert_eq!(tree.children_of(1)[0].1.text("text"), Some("hello"));
        assert_eq!(tree.get(1).unwrap().number("gap"), Some(2.0));
    }

    #[test]
    fn changing_props_adds_replaces_and_removes_them() {
        let mut tree = Tree::default();
        tree.apply(&patch(
            1,
            vec![create(1, "Text", json!({ "text": "a", "tone": "muted" }))],
        ))
        .unwrap();
        tree.apply(&patch(
            2,
            vec![GuiOp::SetProps {
                id: 1,
                props: json!({ "text": "b", "tone": null, "weight": "medium" }),
            }],
        ))
        .unwrap();
        let node = tree.get(1).unwrap();
        assert_eq!(node.text("text"), Some("b"));
        assert_eq!(node.text("tone"), None);
        assert_eq!(node.text("weight"), Some("medium"));
    }

    #[test]
    fn callbacks_and_slots_are_read_from_props() {
        let mut tree = Tree::default();
        tree.apply(&patch(
            1,
            vec![create(
                1,
                "Button",
                json!({ "onClick": { "$cb": 7 }, "icon": { "$node": 9 } }),
            )],
        ))
        .unwrap();
        let node = tree.get(1).unwrap();
        assert_eq!(node.callback("onClick"), Some(7));
        assert_eq!(node.slot("icon"), Some(9));
        assert_eq!(node.callback("onMissing"), None);
    }

    #[test]
    fn removing_a_node_removes_its_children_and_slots() {
        let mut tree = Tree::default();
        tree.apply(&patch(
            1,
            vec![
                create(1, "Column", json!({ "header": { "$node": 3 } })),
                create(2, "Text", json!({})),
                create(3, "Text", json!({})),
                create(4, "Text", json!({})),
                GuiOp::SetChildren {
                    id: 1,
                    children: vec![2],
                },
                GuiOp::Root { id: 1 },
            ],
        ))
        .unwrap();
        tree.apply(&patch(2, vec![GuiOp::Remove { id: 1 }]))
            .unwrap();
        assert!(tree.get(1).is_none() && tree.get(2).is_none() && tree.get(3).is_none());
        assert!(tree.get(4).is_some(), "an unrelated node stays");
        assert_eq!(tree.root(), None);
    }

    #[test]
    fn a_patch_that_skips_one_is_refused() {
        let mut tree = Tree::default();
        tree.apply(&patch(1, vec![create(1, "Text", json!({}))]))
            .unwrap();
        let error = tree.apply(&patch(3, vec![])).unwrap_err();
        assert_eq!(
            error,
            PatchError::Gap {
                expected: 2,
                got: 3
            }
        );
        assert!(tree.apply(&patch(2, vec![])).is_ok());
    }

    #[test]
    fn changing_a_node_that_is_not_there_is_an_error() {
        let mut tree = Tree::default();
        let error = tree
            .apply(&patch(
                1,
                vec![GuiOp::SetChildren {
                    id: 5,
                    children: vec![],
                }],
            ))
            .unwrap_err();
        assert_eq!(error, PatchError::UnknownNode(5));
    }
}
