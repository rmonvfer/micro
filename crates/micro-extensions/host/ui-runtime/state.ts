// State shared by every copy of the runtime in the process.
//
// The host loads this runtime once for itself and an extension may resolve `@micro/ui` to another
// copy on disk, so anything that must be one thing lives here, on `globalThis`, and not in a
// module-level variable.

/** A mounted view instance, as hooks see it. Implemented by the reconciler. */
export interface InstanceLike {
	plugin: unknown;
	schedule(fiber: unknown): void;
	report(error: unknown, context?: string): void;
	pending: EffectCell[];
}

/** A component being rendered, as hooks see it. */
export interface FiberLike {
	type: unknown;
	props: Record<string, unknown>;
	parent: FiberLike | null;
	instance: InstanceLike;
	hooks: unknown[];
	unmounted: boolean;
}

export interface EffectCell {
	effect?: () => void | (() => void);
	cleanup?: void | (() => void);
	deps?: unknown[];
	isEffect: true;
}

export interface UiState {
	current: FiberLike | undefined;
	hookIndex: number;
	/** What the harness last pushed with `gui_context`, by scope. */
	store: Map<string, unknown>;
	versions: Map<string, number>;
	listeners: Set<(scope: string) => void>;
}

const KEY = Symbol.for("micro.ui.state");
const holder = globalThis as unknown as Record<symbol, UiState | undefined>;

export const ui: UiState = (holder[KEY] ??= {
	current: undefined,
	hookIndex: 0,
	store: new Map(),
	versions: new Map(),
	listeners: new Set(),
});

/** Record what the harness pushed for a scope and tell every hook reading it. */
export function setContext(scope: string, data: unknown): void {
	ui.store.set(scope, data);
	ui.versions.set(scope, (ui.versions.get(scope) ?? 0) + 1);
	for (const listener of [...ui.listeners]) {
		try {
			listener(scope);
		} catch {
			// a broken subscriber must not keep the others from hearing
		}
	}
}

/** Forget everything pushed so far (tests). */
export function resetContext(): void {
	ui.store.clear();
	ui.versions.clear();
}
