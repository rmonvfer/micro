// The automatic JSX runtime: `jsxImportSource: "@micro/ui"` resolves here.

export const ELEMENT = Symbol.for("micro.ui.element");
export const Fragment = Symbol.for("micro.ui.fragment");

export type Key = string | number | null | undefined;

export interface UiElement {
	$$typeof: typeof ELEMENT;
	type: string | symbol | ((props: any) => unknown);
	props: Record<string, any>;
	key: string | null;
	ref: unknown;
}

export function isElement(value: unknown): value is UiElement {
	return typeof value === "object" && value !== null && (value as { $$typeof?: symbol }).$$typeof === ELEMENT;
}

export function createElement(type: UiElement["type"], props?: Record<string, any> | null, key?: Key): UiElement {
	const given = props ?? {};
	return {
		$$typeof: ELEMENT,
		type,
		props: given,
		key: key === undefined || key === null ? (given.key != null ? String(given.key) : null) : String(key),
		ref: given.ref ?? null,
	};
}

export function jsx(type: UiElement["type"], props: Record<string, any> | null, key?: Key): UiElement {
	return createElement(type, props, key);
}

export const jsxs = jsx;
export const jsxDEV = jsx;

export declare namespace JSX {
	type Element = UiElement;
	interface ElementChildrenAttribute {
		children: {};
	}
	interface IntrinsicElements {}
}
