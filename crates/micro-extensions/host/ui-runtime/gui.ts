// The host side of `micro.gui`: what extensions register, and the `gui_*` messages that drive
// the registered views.

import "./plugin.ts";
import { setContext } from "./state.ts";
import { createElement } from "./jsx-runtime.ts";
import { type Send, UiInstance } from "./reconciler.ts";

type Component = (props: any) => unknown;

interface MentionProvider {
	search(query: string, ctx: { sessionId?: string; projectRoot?: string }): Promise<unknown[]> | unknown[];
	resolve(item: unknown): Promise<unknown> | unknown;
}

interface Registry {
	plugin: unknown;
	pages: Map<string, Component>;
	surfaces: Map<string, Component>;
	threadDetails: Map<string, Component>;
	toolRenderers: Map<string, Component>;
	mentions: Map<string, MentionProvider>;
}

const registries = new Map<string, Registry>();

interface Mounted {
	instance: UiInstance;
	component: Component;
	owner: string;
}

const mounted = new Map<string, Mounted>();

type Json = Record<string, unknown>;

function wire(): { send: Send } {
	const wired = (globalThis as { __MICRO_WIRE__?: { send: Send } }).__MICRO_WIRE__;
	return { send: (message) => wired?.send(message) };
}

function pathOf(registration: string | { path: string }): string {
	return typeof registration === "string" ? registration : registration.path;
}

function registryFor(path: string, plugin?: unknown): Registry {
	let registry = registries.get(path);
	if (!registry) {
		registry = {
			plugin,
			pages: new Map(),
			surfaces: new Map(),
			threadDetails: new Map(),
			toolRenderers: new Map(),
			mentions: new Map(),
		};
		registries.set(path, registry);
	}
	if (plugin !== undefined) {
		registry.plugin = plugin;
	}
	return registry;
}

function named(id: unknown, what: string): string {
	if (typeof id !== "string" || id.length === 0) {
		throw new Error(`${what} needs a non-empty id`);
	}
	return id;
}

function component(value: unknown, what: string): Component {
	if (typeof value !== "function") {
		throw new Error(`${what} needs a component function`);
	}
	return value as Component;
}

/** The `micro.gui` object for one extension, or nothing outside the desktop app. */
export function guiFor(registration: string | { path: string }, mode: string, plugin: unknown) {
	if (mode !== "gui") {
		return undefined;
	}
	const registry = registryFor(pathOf(registration), plugin);
	return {
		registerPage(pageId: string, view: Component): void {
			registry.pages.set(named(pageId, "a page"), component(view, "a page"));
		},
		registerSurface(surfaceId: string, view: Component): void {
			registry.surfaces.set(named(surfaceId, "a surface"), component(view, "a surface"));
		},
		registerThreadDetails(blockId: string, view: Component): void {
			registry.threadDetails.set(named(blockId, "a thread details block"), component(view, "a thread details block"));
		},
		registerToolRenderer(toolName: string, view: Component): void {
			registry.toolRenderers.set(named(toolName, "a tool renderer"), component(view, "a tool renderer"));
		},
		registerMentionProvider(mentionId: string, provider: MentionProvider): void {
			if (!provider || typeof provider.search !== "function" || typeof provider.resolve !== "function") {
				throw new Error("a mention provider needs search and resolve functions");
			}
			registry.mentions.set(named(mentionId, "a mention provider"), provider);
		},
	};
}

/** What one extension registered, for the `gui` field of the `registered` message. */
export function guiRegistrationsFor(registration: string | { path: string }) {
	const registry = registries.get(pathOf(registration));
	return {
		pages: [...(registry?.pages.keys() ?? [])],
		surfaces: [...(registry?.surfaces.keys() ?? [])],
		thread_details: [...(registry?.threadDetails.keys() ?? [])],
		tool_renderers: [...(registry?.toolRenderers.keys() ?? [])],
		mentions: [...(registry?.mentions.keys() ?? [])],
	};
}

/** Forget what an extension registered, and unmount its views (it was deactivated or failed to load). */
export function forgetGui(registration: string | { path: string }): void {
	const path = pathOf(registration);
	registries.delete(path);
	for (const [id, view] of mounted) {
		if (view.owner === path) {
			view.instance.unmount();
			mounted.delete(id);
		}
	}
}

function lookup(kind: string, viewId: string, extension: string | undefined) {
	const table = (registry: Registry) =>
		kind === "page"
			? registry.pages
			: kind === "surface"
				? registry.surfaces
				: kind === "thread_details"
					? registry.threadDetails
					: kind === "tool_renderer"
						? registry.toolRenderers
						: undefined;
	const candidates = extension && registries.has(extension) ? [[extension, registries.get(extension)!] as const] : [...registries];
	for (const [path, registry] of candidates) {
		const found = table(registry)?.get(viewId);
		if (found) {
			return { path, registry, component: found };
		}
	}
	return undefined;
}

function mention(mentionId: string, extension: string | undefined) {
	const candidates = extension && registries.has(extension) ? [registries.get(extension)!] : [...registries.values()];
	for (const registry of candidates) {
		const provider = registry.mentions.get(mentionId);
		if (provider) {
			return provider;
		}
	}
	return undefined;
}

function plainProps(value: unknown): Json {
	return typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Json) : {};
}

function answer(id: unknown, outcome: { value: unknown } | { error: string }): void {
	wire().send({ type: "answer", id, ...outcome });
}

/** Handle a `gui_*` or `mention_*` message. Returns whether it was one. */
export function handleGuiMessage(message: Json): boolean {
	const { send } = wire();
	switch (message.type) {
		case "gui_mount": {
			const instanceId = String(message.instance_id);
			const kind = String(message.kind);
			const viewId = String(message.view_id);
			const found = lookup(kind, viewId, typeof message.extension === "string" ? message.extension : undefined);
			if (!found) {
				send({ type: "gui_error", instance_id: instanceId, message: `no ${kind} "${viewId}" is registered` });
				return true;
			}
			mounted.get(instanceId)?.instance.unmount();
			const instance = new UiInstance(instanceId, found.registry.plugin, send);
			const view: Mounted = { instance, component: found.component, owner: found.path };
			mounted.set(instanceId, view);
			try {
				instance.mount(createElement(found.component, plainProps(message.props)));
			} catch (error) {
				instance.report(error, "mounting the view");
			}
			return true;
		}
		case "gui_props": {
			const view = mounted.get(String(message.instance_id));
			if (view) {
				try {
					view.instance.update(createElement(view.component, plainProps(message.props)));
				} catch (error) {
					view.instance.report(error, "updating the view");
				}
			}
			return true;
		}
		case "gui_unmount": {
			const id = String(message.instance_id);
			const view = mounted.get(id);
			mounted.delete(id);
			view?.instance.unmount();
			return true;
		}
		case "gui_event": {
			const view = mounted.get(String(message.instance_id));
			view?.instance.dispatch(Number(message.callback), Array.isArray(message.args) ? message.args : []);
			return true;
		}
		case "gui_context":
			setContext(String(message.scope), message.data);
			return true;
		case "mention_search": {
			const provider = mention(String(message.mention_id), typeof message.extension === "string" ? message.extension : undefined);
			if (!provider) {
				answer(message.id, { error: `no mention provider "${String(message.mention_id)}" is registered` });
				return true;
			}
			const context = {
				...(typeof message.session_id === "string" ? { sessionId: message.session_id } : {}),
				...(typeof message.project_root === "string" ? { projectRoot: message.project_root } : {}),
			};
			Promise.resolve()
				.then(() => provider.search(String(message.query ?? ""), context))
				.then(
					(items) => answer(message.id, { value: { items: Array.isArray(items) ? items : [] } }),
					(error) => answer(message.id, { error: error instanceof Error ? error.message : String(error) }),
				);
			return true;
		}
		case "mention_resolve": {
			const provider = mention(String(message.mention_id), typeof message.extension === "string" ? message.extension : undefined);
			if (!provider) {
				answer(message.id, { error: `no mention provider "${String(message.mention_id)}" is registered` });
				return true;
			}
			Promise.resolve()
				.then(() => provider.resolve(message.item))
				.then(
					(value) => answer(message.id, { value: value ?? null }),
					(error) => answer(message.id, { error: error instanceof Error ? error.message : String(error) }),
				);
			return true;
		}
		default:
			return false;
	}
}
