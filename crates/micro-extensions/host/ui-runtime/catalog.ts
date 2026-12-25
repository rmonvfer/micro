// The native components a view may use, and light checks on what they are given.

export const KINDS = [
	// Layout
	"Page", "PageHeader", "Surface", "Row", "Column", "Split", "Section", "Tabs", "Scroll", "Card", "Divider", "Spacer",
	// Lists
	"VirtualList", "GroupedList", "ListGroup", "ListRow", "DetailRow", "MetaList", "MetaRow", "Table",
	// Content
	"Text", "Badge", "Icon", "Avatar", "Markdown", "CodeBlock", "DiffSnippet",
	// Controls
	"Button", "IconButton", "SearchInput", "TextInput", "MarkdownComposer", "FilterMenu", "CandidatePicker", "Select", "Switch", "Menu", "MenuItem",
	// Feedback
	"EmptyState", "Alert", "Skeleton", "Spinner",
] as const;

export type Kind = (typeof KINDS)[number];

const KIND_SET: ReadonlySet<string> = new Set(KINDS);

export const TONES = ["neutral", "muted", "accent", "success", "warning", "danger", "info"] as const;
export const SPACES = [0, 1, 2, 3, 4, 5, 6, 8] as const;
export const TEXT_SIZES = ["xs", "sm", "md", "lg"] as const;

export type Tone = (typeof TONES)[number];
export type Space = (typeof SPACES)[number];
export type TextSize = (typeof TEXT_SIZES)[number];
export type IconName = string;

export function isKind(value: unknown): value is Kind {
	return typeof value === "string" && KIND_SET.has(value);
}

const SPACE_PROPS = new Set(["gap", "padding"]);
const TONE_PROPS = new Set(["tone", "iconTone"]);

/** What is wrong with one prop of one component, or nothing when it is fine. */
export function checkProp(kind: string, name: string, value: unknown): string | undefined {
	if (value === undefined || value === null) {
		return undefined;
	}
	if (SPACE_PROPS.has(name) && !(SPACES as readonly unknown[]).includes(value)) {
		return `<${kind} ${name}> must be one of ${SPACES.join(", ")} (got ${JSON.stringify(value)})`;
	}
	if (TONE_PROPS.has(name) && !(TONES as readonly unknown[]).includes(value)) {
		return `<${kind} ${name}> must be one of ${TONES.join(", ")} (got ${JSON.stringify(value)})`;
	}
	if (kind === "Text" && name === "size" && !(TEXT_SIZES as readonly unknown[]).includes(value)) {
		return `<Text size> must be one of ${TEXT_SIZES.join(", ")} (got ${JSON.stringify(value)})`;
	}
	return undefined;
}

/** Whether a value is a plain object: the only kind of object that can go on the wire. */
export function isPlain(value: unknown): value is Record<string, unknown> {
	if (typeof value !== "object" || value === null) {
		return false;
	}
	const prototype = Object.getPrototypeOf(value);
	return prototype === Object.prototype || prototype === null;
}

/** What is wrong with a value being sent as a prop, or nothing. Functions and elements are fine:
 *  the reconciler turns them into callbacks and slots. */
export function checkSerializable(value: unknown, path: string, isSlot: (value: unknown) => boolean): string | undefined {
	switch (typeof value) {
		case "undefined":
		case "string":
		case "boolean":
		case "function":
			return undefined;
		case "number":
			return Number.isFinite(value) ? undefined : `prop ${path} is not a finite number`;
		case "bigint":
		case "symbol":
			return `prop ${path} is a ${typeof value}, which cannot be sent to the renderer`;
	}
	if (value === null || isSlot(value)) {
		return undefined;
	}
	if (Array.isArray(value)) {
		for (let index = 0; index < value.length; index++) {
			const problem = checkSerializable(value[index], `${path}[${index}]`, isSlot);
			if (problem) {
				return problem;
			}
		}
		return undefined;
	}
	if (!isPlain(value)) {
		const name = (value as object).constructor?.name ?? "object";
		return `prop ${path} is a ${name}, which cannot be sent to the renderer (use plain objects, arrays, strings, numbers, booleans, callbacks or elements)`;
	}
	for (const [key, inner] of Object.entries(value)) {
		const problem = checkSerializable(inner, `${path}.${key}`, isSlot);
		if (problem) {
			return problem;
		}
	}
	return undefined;
}
