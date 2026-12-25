// Hooks: React-like state and effects, and the harness hooks that read what Rust pushes.

import { type EffectCell, type FiberLike, setContext, ui } from "./state.ts";

function fiber(): FiberLike {
	const current = ui.current;
	if (!current) {
		throw new Error("hooks can only be called while a component is rendering");
	}
	return current;
}

/** The slot of the next hook call in the component being rendered. */
function slot<T>(init: (owner: FiberLike) => T): T {
	const owner = fiber();
	const index = ui.hookIndex++;
	if (index >= owner.hooks.length) {
		owner.hooks.push(init(owner));
	}
	return owner.hooks[index] as T;
}

function same(a: unknown[] | undefined, b: unknown[] | undefined): boolean {
	if (!a || !b || a.length !== b.length) {
		return false;
	}
	return a.every((value, index) => Object.is(value, b[index]));
}

type Updater<T> = T | ((previous: T) => T);

export function useState<T>(initial: T | (() => T)): [T, (next: Updater<T>) => void] {
	const cell = slot((owner) => {
		const made = {
			value: typeof initial === "function" ? (initial as () => T)() : initial,
			set: (next: Updater<T>) => {
				const value = typeof next === "function" ? (next as (previous: T) => T)(made.value) : next;
				if (Object.is(value, made.value)) {
					return;
				}
				made.value = value;
				owner.instance.schedule(owner);
			},
		};
		return made;
	});
	return [cell.value, cell.set];
}

export function useReducer<S, A>(reducer: (state: S, action: A) => S, initial: S, init?: (initial: S) => S): [S, (action: A) => void] {
	const cell = slot((owner) => {
		const made = {
			value: init ? init(initial) : initial,
			reducer,
			dispatch: (action: A) => {
				const value = made.reducer(made.value, action);
				if (Object.is(value, made.value)) {
					return;
				}
				made.value = value;
				owner.instance.schedule(owner);
			},
		};
		return made;
	});
	cell.reducer = reducer;
	return [cell.value, cell.dispatch];
}

export function useEffect(effect: () => void | (() => void), deps?: unknown[]): void {
	const owner = fiber();
	const cell = slot<EffectCell>(() => ({ isEffect: true }));
	if (deps === undefined || !same(cell.deps, deps)) {
		cell.deps = deps;
		cell.effect = effect;
		owner.instance.pending.push(cell);
	}
}

export const useLayoutEffect = useEffect;

export function useMemo<T>(factory: () => T, deps: unknown[]): T {
	const cell = slot(() => ({ deps: undefined as unknown[] | undefined, value: undefined as T }));
	if (!same(cell.deps, deps)) {
		cell.value = factory();
		cell.deps = deps;
	}
	return cell.value;
}

export function useCallback<F extends (...args: any[]) => unknown>(callback: F, deps: unknown[]): F {
	return useMemo(() => callback, deps);
}

export function useRef<T>(initial: T): { current: T };
export function useRef<T = undefined>(): { current: T | undefined };
export function useRef<T>(initial?: T): { current: T | undefined } {
	return slot(() => ({ current: initial }));
}

export interface Context<T> {
	defaultValue: T;
	Provider: (props: { value: T; children?: unknown }) => unknown;
}

export function createContext<T>(defaultValue: T): Context<T> {
	const context = { defaultValue } as Context<T>;
	const Provider = (props: { value: T; children?: unknown }) => props.children;
	(Provider as unknown as { __context: unknown }).__context = context;
	context.Provider = Provider;
	return context;
}

export function useContext<T>(context: Context<T>): T {
	let up = fiber().parent;
	while (up) {
		if ((up.type as { __context?: unknown } | undefined)?.__context === context) {
			return up.props.value as T;
		}
		up = up.parent;
	}
	return context.defaultValue;
}

export interface AsyncState<T> {
	data: T | undefined;
	error: unknown;
	loading: boolean;
	reload: () => void;
}

/**
 * Run `fn` whenever `deps` change and say what it came to. A call that was overtaken by a later
 * one, or by unmounting, never lands: the last call wins.
 */
export function useAsync<T>(fn: (options: { signal: AbortSignal }) => Promise<T> | T, deps: unknown[] = []): AsyncState<T> {
	const [reloads, setReloads] = useState(0);
	const [state, setState] = useState<{ key: unknown[] | undefined; data: T | undefined; error: unknown }>({
		key: undefined,
		data: undefined,
		error: undefined,
	});
	const latest = useRef(fn);
	latest.current = fn;
	const key = [reloads, ...deps];

	useEffect(() => {
		const controller = new AbortController();
		let current = true;
		Promise.resolve()
			.then(() => latest.current({ signal: controller.signal }))
			.then(
				(data) => {
					if (current) {
						setState({ key, data, error: undefined });
					}
				},
				(error) => {
					if (current) {
						setState((previous) => ({ key, data: previous.data, error }));
					}
				},
			);
		return () => {
			current = false;
			controller.abort();
		};
	}, key);

	const reload = useCallback(() => setReloads((count) => count + 1), []);
	return { data: state.data, error: state.error, loading: !same(state.key, key), reload };
}

// ---- harness hooks ----------------------------------------------------------------------------

/** The plugin API the extension was given. */
export function usePlugin<T = any>(): T {
	return fiber().instance.plugin as T;
}

/** Re-render this component whenever `scope` changes, and give back what was last pushed for it. */
function useScope<T>(scope: string, fallback: T): T {
	const owner = fiber();
	const seen = ui.versions.get(scope) ?? 0;
	useEffect(() => {
		const listener = (changed: string) => {
			if (changed === scope) {
				owner.instance.schedule(owner);
			}
		};
		ui.listeners.add(listener);
		// A push between render and subscription would otherwise be missed.
		if ((ui.versions.get(scope) ?? 0) !== seen) {
			owner.instance.schedule(owner);
		}
		return () => {
			ui.listeners.delete(listener);
		};
	}, [scope]);
	return (ui.store.has(scope) ? ui.store.get(scope) : fallback) as T;
}

type Filter = Record<string, unknown> | ((item: any) => boolean) | undefined | null;

function matching<T>(items: T[], filter: Filter): T[] {
	if (!filter) {
		return items;
	}
	if (typeof filter === "function") {
		return items.filter(filter);
	}
	const entries = Object.entries(filter).filter(([, wanted]) => wanted !== undefined);
	return items.filter((item) => entries.every(([name, wanted]) => (item as Record<string, unknown>)?.[name] === wanted));
}

const NO_ITEMS: never[] = [];

export function useScopedProjects<T = any>(): T[] {
	return useScope<T[]>("projects", NO_ITEMS);
}

export function useThreads<T = any>(filter?: Filter): T[] {
	const all = useScope<T[]>("threads", NO_ITEMS);
	return matching(all, filter);
}

export function useEntityLinks<T = any>(query?: Filter): T[] {
	const all = useScope<T[]>("links", NO_ITEMS);
	return matching(all, query);
}

export function useToolCalls<T = any>(sessionId: string): T[] {
	return useScope<T[]>(`tool_calls:${sessionId}`, NO_ITEMS);
}

export function useAuth(provider: string): {
	connected: boolean;
	accountLabel: string | undefined;
	loading: boolean;
	signIn: () => Promise<boolean>;
} {
	const plugin = usePlugin();
	const status = useScope<{ connected?: boolean; accountLabel?: string } | undefined>(`auth:${provider}`, undefined);
	const signIn = useCallback(async () => Boolean(await plugin?.auth?.promptSignIn?.(provider)), [plugin, provider]);
	return {
		connected: status?.connected === true,
		accountLabel: status?.accountLabel,
		loading: status === undefined,
		signIn,
	};
}

/** `[value, setValue]` for one of the plugin's settings. Pushed values (`gui_context` scope
 *  `settings`) win over what the plugin API says. */
export function useSetting<T = unknown>(key: string): [T | undefined, (value: T) => void] {
	const plugin = usePlugin();
	const pushed = useScope<Record<string, unknown> | undefined>("settings", undefined);
	let value: unknown;
	if (pushed && key in pushed) {
		value = pushed[key];
	} else {
		try {
			value = plugin?.settings?.get?.(key);
		} catch {
			value = undefined;
		}
		if (value && typeof (value as { then?: unknown }).then === "function") {
			value = undefined;
		}
	}
	const set = useCallback(
		(next: T) => {
			setContext("settings", { ...((ui.store.get("settings") as Record<string, unknown> | undefined) ?? {}), [key]: next });
			void Promise.resolve(plugin?.settings?.set?.(key, next)).catch(() => {});
		},
		[plugin, key],
	);
	return [value as T | undefined, set];
}
