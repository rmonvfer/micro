import { expect, test } from "bun:test";
import { applyModelsDevReasoningOptionMetadata, getOpenRouterThinkingLevelMap } from "./generate-models.ts";
import type { Model } from "./model-types.ts";

function grok(id: string): Model<"openai-completions"> {
	return {
		id,
		name: id,
		provider: "xai",
		api: "openai-completions",
		baseUrl: "https://api.x.ai/v1",
		reasoning: true,
		input: ["text"],
		cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
		contextWindow: 128000,
		maxTokens: 4096,
	};
}

test("Grok effort choices follow the model's explicit levels and exclude aliases", () => {
	for (const id of ["grok-4.3", "grok-4.5", "grok-4.7"]) {
		const model = grok(id);
		applyModelsDevReasoningOptionMetadata(model, [{ type: "effort", values: ["low", "medium", "high", "xhigh"] }]);
		expect(model.compat?.supportsReasoningEffort).toBe(true);
		expect(model.thinkingLevelMap).toEqual({
			off: null, minimal: null, low: "low", medium: "medium",
			high: id === "grok-4.3" ? null : "high", xhigh: id === "grok-4.7" ? "xhigh" : null, max: null,
		});
	}
});

test("a reasoning toggle alone does not enable named efforts", () => {
	const model = grok("grok-4");
	applyModelsDevReasoningOptionMetadata(model, [{ type: "toggle" }]);
	expect(model.thinkingLevelMap).toBeUndefined();
	expect(model.compat?.supportsReasoningEffort).toBeUndefined();
});

test("OpenRouter only offers off for an explicit, optional none effort", () => {
	expect(getOpenRouterThinkingLevelMap({ supported_efforts: ["low"] })?.off).toBeNull();
	expect(getOpenRouterThinkingLevelMap({ supported_efforts: ["none", "low"] })?.off).toBe("none");
	expect(getOpenRouterThinkingLevelMap({ mandatory: true, supported_efforts: ["none", "low"] })?.off).toBeNull();
});
