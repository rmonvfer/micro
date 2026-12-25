//! Shared token budgets for conversation compaction.

use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;

/// Compaction budgets in tokens rather than shares of the context window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionBudget {
    /// Tokens kept free below the context window: compaction fires once the conversation needs
    /// more than the window less this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserve_tokens: Option<usize>,
    /// Tokens of the most recent conversation kept verbatim.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_recent_tokens: Option<usize>,
}

impl CompactionBudget {
    /// Each budget this one sets, and `fallback`'s where it sets none.
    pub fn or(self, fallback: CompactionBudget) -> CompactionBudget {
        CompactionBudget {
            reserve_tokens: self.reserve_tokens.or(fallback.reserve_tokens),
            keep_recent_tokens: self.keep_recent_tokens.or(fallback.keep_recent_tokens),
        }
    }
}

/// Compaction budgets for every model: the ordinary ones, and those particular models override,
/// keyed by `provider/model`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompactionBudgets {
    #[serde(default)]
    pub ordinary: CompactionBudget,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, CompactionBudget>,
}

impl CompactionBudgets {
    /// The budgets in force for one model: its own where it has them, the ordinary ones otherwise.
    pub fn for_model(&self, qualified_id: &str) -> CompactionBudget {
        self.models
            .get(qualified_id)
            .copied()
            .unwrap_or_default()
            .or(self.ordinary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_budget_overrides_fall_back_to_ordinary() {
        let mut budgets = CompactionBudgets {
            ordinary: CompactionBudget {
                reserve_tokens: Some(16_000),
                keep_recent_tokens: Some(8_000),
            },
            models: BTreeMap::new(),
        };
        budgets.models.insert(
            "anthropic/claude-opus-4".into(),
            CompactionBudget {
                reserve_tokens: Some(32_000),
                keep_recent_tokens: None,
            },
        );
        let resolved = budgets.for_model("anthropic/claude-opus-4");
        assert_eq!(resolved.reserve_tokens, Some(32_000));
        assert_eq!(resolved.keep_recent_tokens, Some(8_000));

        let encoded = serde_json::to_string(&budgets).unwrap();
        let decoded: CompactionBudgets = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, budgets);
    }
}
