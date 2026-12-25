use serde::{Deserialize, Serialize};

/// Tokens consumed by one request, as reported by the provider.
///
/// Unified with [`micro_types::Usage`].
pub type TokenUsage = micro_types::Usage;

/// Prices in US dollars per million tokens, with whatever tiers the service charges.
///
/// Unified with [`micro_types::ModelPricing`].
pub type ModelCost = micro_types::ModelPricing;

/// Prices that replace the standard ones once a request is large enough.
///
/// Unified with [`micro_types::ModelPricingTier`].
pub type ModelCostTier = micro_types::ModelPricingTier;

/// Prices in US dollars per million tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Rates {
    #[serde(default)]
    pub input: f64,
    #[serde(default)]
    pub output: f64,
    #[serde(default)]
    pub cache_read: f64,
    #[serde(default)]
    pub cache_write: f64,
}

/// Construct a [`TokenUsage`] from input and output token counts.
pub fn token_usage(input: u64, output: u64) -> TokenUsage {
    TokenUsage {
        input,
        output,
        ..Default::default()
    }
}

/// Convenience builder extension for [`micro_types::Usage`].
pub trait TokenUsageExt {
    fn with_cache(self, read: u64, write: u64) -> Self;
}

impl TokenUsageExt for TokenUsage {
    fn with_cache(mut self, read: u64, write: u64) -> Self {
        self.cache_read = read;
        self.cache_write = write;
        self
    }
}

/// Pricing calculation helpers for [`micro_types::ModelPricing`].
pub trait ModelPricingExt {
    /// The standard rates, before any tier applies.
    fn rates(&self) -> Rates;

    /// The rates for a request of this size.
    fn rates_for(&self, usage: TokenUsage) -> Rates;

    /// Price a single request.
    fn price(&self, usage: TokenUsage) -> RequestCost;

    /// Whether any price is set.
    fn is_free(&self) -> bool;
}

impl ModelPricingExt for ModelCost {
    fn rates(&self) -> Rates {
        Rates {
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
        }
    }

    fn rates_for(&self, usage: TokenUsage) -> Rates {
        let read = usage.input + usage.cache_read + usage.cache_write;
        self.tiers
            .iter()
            .filter(|tier| read > tier.input_tokens_above)
            .max_by_key(|tier| tier.input_tokens_above)
            .map(|tier| Rates {
                input: tier.input,
                output: tier.output,
                cache_read: tier.cache_read,
                cache_write: tier.cache_write,
            })
            .unwrap_or_else(|| self.rates())
    }

    fn price(&self, usage: TokenUsage) -> RequestCost {
        const PER_MILLION: f64 = 1_000_000.0;
        let rates = self.rates_for(usage);
        let scale = |tokens: u64, rate: f64| (tokens as f64 / PER_MILLION) * rate;
        RequestCost {
            input: scale(usage.input, rates.input),
            output: scale(usage.output, rates.output),
            cache_read: scale(usage.cache_read, rates.cache_read),
            cache_write: scale(usage.cache_write, rates.cache_write),
        }
    }

    fn is_free(&self) -> bool {
        self.input == 0.0 && self.output == 0.0 && self.cache_read == 0.0 && self.cache_write == 0.0
    }
}

/// What a request cost, in US dollars, broken down by what was billed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestCost {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

impl RequestCost {
    pub fn total(&self) -> f64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    /// This estimate made to match what the provider said it charged, when it said: the charge
    /// is spread over what was billed in the proportions the listed rates give, or counted as
    /// input when the rates give nothing to go by.
    pub fn charged(self, charged: Option<f64>) -> RequestCost {
        let Some(charged) = charged else {
            return self;
        };
        let estimated = self.total();
        if estimated <= 0.0 {
            return RequestCost {
                input: charged,
                ..RequestCost::default()
            };
        }
        let scale = charged / estimated;
        RequestCost {
            input: self.input * scale,
            output: self.output * scale,
            cache_read: self.cache_read * scale,
            cache_write: self.cache_write * scale,
        }
    }
}

impl std::ops::Add for RequestCost {
    type Output = RequestCost;

    fn add(self, rhs: RequestCost) -> RequestCost {
        RequestCost {
            input: self.input + rhs.input,
            output: self.output + rhs.output,
            cache_read: self.cache_read + rhs.cache_read,
            cache_write: self.cache_write + rhs.cache_write,
        }
    }
}

impl std::ops::AddAssign for RequestCost {
    fn add_assign(&mut self, rhs: RequestCost) {
        *self = *self + rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    #[test]
    fn a_reported_charge_replaces_the_estimate_in_proportion() {
        let estimate = RequestCost {
            input: 1.0,
            output: 3.0,
            cache_read: 0.0,
            cache_write: 0.0,
        };
        let charged = estimate.charged(Some(8.0));
        assert_close(charged.total(), 8.0);
        assert_close(charged.input, 2.0);
        assert_close(charged.output, 6.0);

        assert_eq!(estimate.charged(None), estimate);
        assert_close(RequestCost::default().charged(Some(0.5)).input, 0.5);
    }

    /// Comparing dollar amounts, tolerant of binary floating-point rounding.
    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn prices_each_token_class_at_its_own_rate() {
        let cost = ModelCost {
            input: 5.0,
            output: 25.0,
            cache_read: 0.5,
            cache_write: 6.25,
            tiers: Vec::new(),
        };

        let priced = cost.price(TokenUsage {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
        });

        assert_close(priced.input, 5.0);
        assert_close(priced.output, 25.0);
        assert_close(priced.cache_read, 0.5);
        assert_close(priced.cache_write, 6.25);
        assert_close(priced.total(), 36.75);
    }

    #[test]
    fn prices_a_realistic_request() {
        let catalog = Catalog::bundled();
        let opus = catalog.get("anthropic", "claude-opus-5").unwrap();

        let priced = opus.price(token_usage(12_000, 3_000).with_cache(40_000, 0));

        assert_close(priced.input, 0.06);
        assert_close(priced.output, 0.075);
        assert_close(priced.cache_read, 0.02);
        assert_close(priced.total(), 0.155);
    }

    #[test]
    fn a_zero_priced_model_costs_nothing() {
        let cost = ModelCost::default();
        assert!(cost.is_free());
        assert_close(cost.price(token_usage(500_000, 200_000)).total(), 0.0);
    }

    #[test]
    fn empty_usage_costs_nothing() {
        let catalog = Catalog::bundled();
        let opus = catalog.get("anthropic", "claude-opus-5").unwrap();
        assert_close(opus.price(TokenUsage::default()).total(), 0.0);
    }

    #[test]
    fn sub_million_token_counts_scale_linearly() {
        let cost = ModelCost {
            input: 3.0,
            ..Default::default()
        };
        assert_close(cost.price(token_usage(1, 0)).input, 0.000_003);
        assert_close(cost.price(token_usage(333_333, 0)).input, 0.999_999);
    }

    #[test]
    fn usage_and_cost_accumulate_across_a_session() {
        let catalog = Catalog::bundled();
        let sonnet = catalog.get("anthropic", "claude-sonnet-5").unwrap();

        let mut usage = TokenUsage::default();
        let mut spent = RequestCost::default();
        for _ in 0..3 {
            let turn = token_usage(10_000, 1_000);
            usage += turn;
            spent += sonnet.price(turn);
        }

        assert_eq!(usage, token_usage(30_000, 3_000));
        assert_eq!(usage.total(), 33_000);

        assert_close(spent.total(), 0.06 + 0.03);
    }
}

#[cfg(test)]
mod tiers {
    use super::*;
    use crate::catalog::Catalog;

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "expected {expected}, got {actual}"
        );
    }

    fn tiered() -> ModelCost {
        ModelCost {
            input: 5.0,
            output: 30.0,
            cache_read: 0.5,
            cache_write: 0.0,
            tiers: vec![ModelCostTier {
                input_tokens_above: 272_000,
                input: 10.0,
                output: 45.0,
                cache_read: 1.0,
                cache_write: 0.0,
            }],
        }
    }

    /// A request under the threshold is billed at the standard rates.
    #[test]
    fn a_short_request_pays_the_standard_rate() {
        let priced = tiered().price(TokenUsage {
            input: 100_000,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        });
        assert_close(priced.input, 0.5);
    }

    /// Past the threshold the whole request is billed at the tier, not only the part above it.
    #[test]
    fn a_long_request_pays_the_tier_on_everything() {
        let priced = tiered().price(TokenUsage {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 0,
            cache_write: 0,
        });
        assert_close(priced.input, 10.0);
        assert_close(priced.output, 45.0);
    }

    /// Everything the model read counts towards the threshold, cached or not.
    #[test]
    fn cached_tokens_count_towards_the_threshold() {
        let priced = tiered().price(TokenUsage {
            input: 1_000,
            output: 0,
            cache_read: 300_000,
            cache_write: 0,
        });
        assert_close(priced.cache_read, 0.3);
    }

    /// The bundled catalog carries the tiers, so a long request against a real model is priced the
    /// way the service charges for it.
    #[test]
    fn the_catalog_carries_long_context_pricing() {
        let catalog = Catalog::bundled();
        let model = catalog
            .get("openai", "gpt-5.5")
            .expect("the bundled catalog lists gpt-5.5");
        assert!(
            !model.cost.tiers.is_empty(),
            "gpt-5.5 carries its long-context pricing tier in the catalog"
        );
        let short = model.price(TokenUsage {
            input: 100_000,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        });
        let long = model.price(TokenUsage {
            input: 500_000,
            output: 0,
            cache_read: 0,
            cache_write: 0,
        });
        assert!(
            long.input / 5.0 > short.input,
            "the per-token rate rises past the threshold"
        );
    }
}
