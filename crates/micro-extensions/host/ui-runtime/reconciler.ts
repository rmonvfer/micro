// Reconciles function components and catalog elements into a retained node tree, and says what
// changed as `gui_patch` ops (see the GUI wire protocol).

import { checkProp, checkSerializable, isKind } from "./catalog.ts";
import { Fragment, isElement, type UiElement } from "./jsx-runtime.ts";
import { type EffectCell, type FiberLike, type InstanceLike, ui } from "./state.ts";

export type GuiOp =
	| { op: "create"; id: number; kind: string; props: Record<string, unknown> }
	| { op: "set_props"; id: number; props: Record<string, unknown> }
	| { op: "set_children"; id: number; children: number[] }
	| { op: "remove"; id: number }
	| { op: "root"; id: number };

export type Send = (message: Record<string, unknown>) => void;

interface Fiber extends FiberLike {
	tag: "component" | "host";
	key: string;
	parent: Fiber | null;
	instance: UiInstance;
	depth: number;
	children: Fiber[];
	dirty: boolean;
	// host only
	nodeId: number;
	slots: Map<string, Fiber>;
	cbs: Map<string, number>;
	sent: Record<string, unknown>;
	sentChildren: number[];
	text: string | undefined;
}

interface Entry {
	key: string;
	element: UiElement;
}

const SKIPPED = new Set(["children", "key", "ref"]);

function deepEqual(a: unknown, b: unknown): boolean {
	if (Object.is(a, b)) {
		return true;
	}
	if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) {
		return false;
	}
	if (Array.isArray(a) !== Array.isArray(b)) {
		return false;
	}
	const left = a as Record<string, unknown>;
	const right = b as Record<string, unknown>;
	const keys = Object.keys(left);
	if (keys.length !== Object.keys(right).length) {
		return false;
	}
	return keys.every((key) => key in right && deepEqual(left[key], right[key]));
}

/** Flatten children into keyed elements and joined text. Fragments are transparent. A keyed
 *  element is identified by its key alone; an unkeyed one by its position among its siblings. */
function flatten(node: unknown, entries: Entry[], texts: string[] | null, prefix: string, position = 0): void {
	if (node === null || node === undefined || typeof node === "boolean" || typeof node === "function") {
		return;
	}
	if (typeof node === "string" || typeof node === "number") {
		texts?.push(String(node));
		return;
	}
	if (Array.isArray(node)) {
		node.forEach((child, index) => flatten(child, entries, texts, Array.isArray(child) ? `${prefix}${index}:` : prefix, index));
		return;
	}
	if (!isElement(node)) {
		return;
	}
	const own = node.key !== null ? `${prefix}k${node.key}` : `${prefix}i${position}`;
	if (node.type === Fragment) {
		flatten(node.props.children, entries, texts, `${own}/`);
		return;
	}
	entries.push({ key: own, element: node });
}

export class UiInstance implements InstanceLike {
	seq = 0;
	nextNode = 1;
	nextCallback = 1;
	ops: GuiOp[] = [];
	removals: number[] = [];
	pending: EffectCell[] = [];
	dirty = new Set<Fiber>();
	callbacks = new Map<number, (...args: any[]) => unknown>();
	scheduled = false;
	unmounted = false;
	root: Fiber | null = null;
	sentRoot: number | undefined;
	title: string | undefined;
	badge: string | undefined;
	sentTitle: string | undefined;
	sentBadge: string | undefined;
	reported = new Set<string>();

	constructor(
		readonly id: string,
		readonly plugin: unknown,
		private readonly send: Send,
	) {}

	// ---- lifecycle ----

	mount(element: UiElement): void {
		this.root = this.mountFiber(null, "root", element);
		this.refreshRoot();
		this.flushOutput();
	}

	/** Render the root again with a new element (new props). */
	update(element: UiElement): void {
		if (this.unmounted) {
			return;
		}
		if (this.root && this.root.type === element.type) {
			this.updateFiber(this.root, element);
		} else {
			if (this.root) {
				this.unmountFiber(this.root, true);
			}
			this.root = this.mountFiber(null, "root", element);
		}
		this.refreshRoot();
		this.flushOutput();
	}

	unmount(): void {
		if (this.unmounted) {
			return;
		}
		if (this.root) {
			this.unmountFiber(this.root, false);
		}
		this.unmounted = true;
		this.root = null;
		this.dirty.clear();
		this.callbacks.clear();
	}

	/** Run a callback a `$cb` stood for. */
	dispatch(callback: number, args: unknown[]): void {
		const handler = this.callbacks.get(callback);
		if (!handler || this.unmounted) {
			return;
		}
		try {
			const result = handler(...args) as { then?: Function; catch?: Function } | undefined;
			if (result && typeof result.then === "function") {
				(result as Promise<unknown>).catch((error) => this.report(error, "an event handler"));
			}
		} catch (error) {
			this.report(error, "an event handler");
		}
	}

	schedule(owner: unknown): void {
		const fiber = owner as Fiber;
		if (fiber.unmounted || this.unmounted) {
			return;
		}
		fiber.dirty = true;
		this.dirty.add(fiber);
		if (!this.scheduled) {
			this.scheduled = true;
			queueMicrotask(() => this.flush());
		}
	}

	report(error: unknown, context?: string): void {
		const message = error instanceof Error ? error.message : String(error);
		const stack = error instanceof Error ? error.stack : undefined;
		const text = context ? `${context} failed: ${message}` : message;
		if (!context) {
			// Problems with what a view is made of repeat on every render; say each once.
			if (this.reported.has(text)) {
				return;
			}
			this.reported.add(text);
		}
		try {
			this.send({ type: "gui_error", instance_id: this.id, message: text, ...(stack ? { stack } : {}) });
		} catch {
			// nowhere to say it
		}
	}

	/** Re-render what changed, emit one patch, and run the effects that came out of it. */
	flush(): void {
		this.scheduled = false;
		if (this.unmounted) {
			return;
		}
		for (let round = 0; this.dirty.size > 0 && round < 50; round++) {
			const batch = [...this.dirty].sort((a, b) => a.depth - b.depth);
			this.dirty.clear();
			for (const fiber of batch) {
				if (fiber.unmounted || !fiber.dirty) {
					continue;
				}
				this.rerender(fiber);
			}
		}
		this.flushOutput();
	}

	// ---- output ----

	private flushOutput(): void {
		for (const id of this.removals) {
			this.ops.push({ op: "remove", id });
		}
		this.removals = [];
		if (this.ops.length > 0) {
			const ops = this.ops;
			this.ops = [];
			this.send({ type: "gui_patch", instance_id: this.id, seq: ++this.seq, ops });
		}
		if (this.title !== this.sentTitle || this.badge !== this.sentBadge) {
			this.sentTitle = this.title;
			this.sentBadge = this.badge;
			this.send({
				type: "gui_title",
				instance_id: this.id,
				...(this.title !== undefined ? { title: this.title } : {}),
				...(this.badge !== undefined ? { badge: this.badge } : {}),
			});
		}
		this.runEffects();
	}

	private runEffects(): void {
		const cells = this.pending;
		this.pending = [];
		for (const cell of cells) {
			this.guard(() => (typeof cell.cleanup === "function" ? cell.cleanup() : undefined), "an effect cleanup");
			cell.cleanup = undefined;
		}
		for (const cell of cells) {
			const effect = cell.effect;
			cell.effect = undefined;
			if (effect) {
				this.guard(() => {
					cell.cleanup = effect();
				}, "an effect");
			}
		}
	}

	private guard(run: () => void, context: string): void {
		try {
			run();
		} catch (error) {
			this.report(error, context);
		}
	}

	private refreshRoot(): void {
		if (!this.root) {
			return;
		}
		const ids = hostIds(this.root);
		if (ids.length !== 1) {
			if (ids.length > 1) {
				this.report(new Error(`a view must render exactly one root element (it rendered ${ids.length})`));
			}
			return;
		}
		if (ids[0] !== this.sentRoot) {
			this.sentRoot = ids[0];
			this.ops.push({ op: "root", id: ids[0] });
		}
	}

	// ---- fibers ----

	private newFiber(parent: Fiber | null, key: string, element: UiElement): Fiber {
		return {
			tag: typeof element.type === "string" ? "host" : "component",
			type: element.type,
			key,
			props: element.props,
			parent,
			instance: this,
			depth: parent ? parent.depth + 1 : 0,
			hooks: [],
			unmounted: false,
			children: [],
			dirty: false,
			nodeId: 0,
			slots: new Map(),
			cbs: new Map(),
			sent: {},
			sentChildren: [],
			text: undefined,
		};
	}

	private mountFiber(parent: Fiber | null, key: string, element: UiElement): Fiber | null {
		if (typeof element.type === "string" && !isKind(element.type)) {
			this.report(new Error(`unknown component kind "${element.type}": views may only use the @micro/ui catalog`));
			return null;
		}
		if (typeof element.type !== "string" && typeof element.type !== "function") {
			this.report(new Error(`invalid element type ${String(element.type)}`));
			return null;
		}
		const fiber = this.newFiber(parent, key, element);
		if (fiber.tag === "host") {
			fiber.nodeId = this.nextNode++;
			const props = this.encodeProps(fiber, element, true);
			fiber.children = this.reconcileChildren(fiber, [], this.childrenOf(fiber, element, props));
			fiber.text = props.text as string | undefined;
			this.ops.push({ op: "create", id: fiber.nodeId, kind: element.type as string, props });
			const ids = childIds(fiber);
			if (ids.length > 0) {
				this.ops.push({ op: "set_children", id: fiber.nodeId, children: ids });
			}
			fiber.sent = props;
			fiber.sentChildren = ids;
			this.noteTitle(fiber, props);
		} else {
			const output = this.renderComponent(fiber);
			fiber.children = this.reconcileChildren(fiber, [], entriesOf(output.value));
		}
		return fiber;
	}

	private updateFiber(fiber: Fiber, element: UiElement): void {
		fiber.props = element.props;
		if (fiber.tag === "host") {
			const props = this.encodeProps(fiber, element, true);
			const entries = this.childrenOf(fiber, element, props);
			fiber.children = this.reconcileChildren(fiber, fiber.children, entries);
			fiber.text = props.text as string | undefined;
			this.diffHost(fiber, props);
			this.noteTitle(fiber, props);
			return;
		}
		fiber.dirty = false;
		this.dirty.delete(fiber);
		const output = this.renderComponent(fiber);
		if (output.failed) {
			return;
		}
		fiber.children = this.reconcileChildren(fiber, fiber.children, entriesOf(output.value));
	}

	/** Re-render one component whose state changed, then fix what contains it. */
	private rerender(fiber: Fiber): void {
		fiber.dirty = false;
		const output = this.renderComponent(fiber);
		if (output.failed) {
			return;
		}
		fiber.children = this.reconcileChildren(fiber, fiber.children, entriesOf(output.value));
		let up = fiber.parent;
		while (up && up.tag !== "host") {
			up = up.parent;
		}
		if (up) {
			this.refreshHost(up);
		} else {
			this.refreshRoot();
		}
	}

	private renderComponent(fiber: Fiber): { value: unknown; failed: boolean } {
		const previous = ui.current;
		const previousIndex = ui.hookIndex;
		ui.current = fiber;
		ui.hookIndex = 0;
		try {
			return { value: (fiber.type as (props: unknown) => unknown)(fiber.props), failed: false };
		} catch (error) {
			this.report(error, `rendering ${(fiber.type as { name?: string }).name || "a component"}`);
			return { value: null, failed: true };
		} finally {
			ui.current = previous;
			ui.hookIndex = previousIndex;
		}
	}

	private childrenOf(fiber: Fiber, element: UiElement, props: Record<string, unknown>): Entry[] {
		const entries: Entry[] = [];
		const texts: string[] = [];
		flatten(element.props.children, entries, texts, "");
		if (texts.length > 0) {
			props.text = texts.join("");
		}
		return entries;
	}

	private diffHost(fiber: Fiber, props: Record<string, unknown>): void {
		const changed: Record<string, unknown> = {};
		let any = false;
		for (const [name, value] of Object.entries(props)) {
			if (!(name in fiber.sent) || !deepEqual(fiber.sent[name], value)) {
				changed[name] = value;
				any = true;
			}
		}
		for (const name of Object.keys(fiber.sent)) {
			if (!(name in props)) {
				changed[name] = null;
				any = true;
			}
		}
		if (any) {
			this.ops.push({ op: "set_props", id: fiber.nodeId, props: changed });
		}
		fiber.sent = props;
		const ids = childIds(fiber);
		if (!deepEqual(ids, fiber.sentChildren)) {
			this.ops.push({ op: "set_children", id: fiber.nodeId, children: ids });
			fiber.sentChildren = ids;
		}
	}

	/** A component under this host changed what it renders: bring the host's children and slot
	 *  references up to date without re-rendering anything. */
	private refreshHost(host: Fiber): void {
		const props = this.encodeProps(host, { props: host.props } as UiElement, false);
		if (host.text !== undefined) {
			props.text = host.text;
		}
		this.diffHost(host, props);
	}

	private reconcileChildren(parent: Fiber, old: Fiber[], entries: Entry[]): Fiber[] {
		const byKey = new Map(old.map((fiber) => [fiber.key, fiber]));
		const used = new Set<Fiber>();
		const next: Fiber[] = [];
		for (const { key, element } of entries) {
			const previous = byKey.get(key);
			if (previous && !used.has(previous) && previous.type === element.type) {
				used.add(previous);
				this.updateFiber(previous, element);
				next.push(previous);
				continue;
			}
			const made = this.mountFiber(parent, key, element);
			if (made) {
				next.push(made);
			}
		}
		for (const fiber of old) {
			if (!used.has(fiber)) {
				this.unmountFiber(fiber, true);
			}
		}
		return next;
	}

	/** `emit` says whether this fiber's own node must be removed on the wire, or goes with a parent. */
	private unmountFiber(fiber: Fiber, emit: boolean): void {
		fiber.unmounted = true;
		this.dirty.delete(fiber);
		if (fiber.tag === "component") {
			for (const hook of fiber.hooks) {
				const cell = hook as EffectCell;
				if (cell && cell.isEffect === true && typeof cell.cleanup === "function") {
					const cleanup = cell.cleanup;
					cell.cleanup = undefined;
					this.guard(() => cleanup(), "an effect cleanup");
				}
			}
			for (const child of fiber.children) {
				this.unmountFiber(child, emit);
			}
			return;
		}
		if (emit) {
			this.removals.push(fiber.nodeId);
		}
		for (const child of fiber.children) {
			this.unmountFiber(child, false);
		}
		for (const slotFiber of fiber.slots.values()) {
			this.unmountFiber(slotFiber, true);
		}
		for (const id of fiber.cbs.values()) {
			this.callbacks.delete(id);
		}
	}

	private noteTitle(fiber: Fiber, props: Record<string, unknown>): void {
		if (fiber.type === "Surface" || fiber.type === "PageHeader") {
			if (typeof props.title === "string") {
				this.title = props.title;
			}
			if (typeof props.badge === "string" || typeof props.badge === "number") {
				this.badge = String(props.badge);
			}
		}
	}

	// ---- props ----

	/** The props of a host element as they go on the wire. With `reconcile` false, slots and
	 *  callbacks already known are referenced as they are and nothing is re-rendered. */
	private encodeProps(fiber: Fiber, element: UiElement, reconcile: boolean): Record<string, unknown> {
		const kind = fiber.type as string;
		const out: Record<string, unknown> = {};
		const usedSlots = new Set<string>();
		const usedCallbacks = new Set<string>();

		const encode = (value: unknown, path: string): unknown => {
			if (value === null || typeof value === "string" || typeof value === "boolean") {
				return value;
			}
			if (typeof value === "number") {
				return value;
			}
			if (isElement(value)) {
				return this.encodeSlot(fiber, path, value, reconcile, usedSlots);
			}
			if (typeof value === "function") {
				usedCallbacks.add(path);
				let id = fiber.cbs.get(path);
				if (id === undefined) {
					id = this.nextCallback++;
					fiber.cbs.set(path, id);
				}
				if (reconcile) {
					this.callbacks.set(id, value as (...args: any[]) => unknown);
				}
				return { $cb: id };
			}
			if (Array.isArray(value)) {
				return value.map((item, index) => {
					const encoded = encode(item, `${path}.${index}`);
					return encoded === undefined ? null : encoded;
				});
			}
			const result: Record<string, unknown> = {};
			for (const [name, inner] of Object.entries(value as Record<string, unknown>)) {
				const encoded = encode(inner, `${path}.${name}`);
				if (encoded !== undefined) {
					result[name] = encoded;
				}
			}
			return result;
		};

		for (const [name, value] of Object.entries(element.props)) {
			if (value === undefined || (SKIPPED.has(name) && typeof value !== "function")) {
				continue;
			}
			if (name === "key" || name === "ref") {
				continue;
			}
			const problem = checkProp(kind, name, value) ?? checkSerializable(value, `${kind}.${name}`, isElement);
			if (problem) {
				this.report(new Error(problem));
				continue;
			}
			out[name] = encode(value, name);
		}

		if (reconcile) {
			for (const [path, slotFiber] of [...fiber.slots]) {
				if (!usedSlots.has(path)) {
					fiber.slots.delete(path);
					this.unmountFiber(slotFiber, true);
				}
			}
			for (const [path, id] of [...fiber.cbs]) {
				if (!usedCallbacks.has(path)) {
					fiber.cbs.delete(path);
					this.callbacks.delete(id);
				}
			}
		}
		return out;
	}

	private encodeSlot(fiber: Fiber, path: string, element: UiElement, reconcile: boolean, used: Set<string>): unknown {
		used.add(path);
		let slotFiber = fiber.slots.get(path);
		if (reconcile) {
			if (slotFiber && slotFiber.type === element.type) {
				this.updateFiber(slotFiber, element);
			} else {
				if (slotFiber) {
					this.unmountFiber(slotFiber, true);
					fiber.slots.delete(path);
				}
				slotFiber = this.mountFiber(fiber, `slot:${path}`, element) ?? undefined;
				if (slotFiber) {
					fiber.slots.set(path, slotFiber);
				}
			}
		}
		if (!slotFiber) {
			return null;
		}
		const ids = hostIds(slotFiber);
		if (ids.length !== 1) {
			if (ids.length > 1) {
				this.report(new Error(`the "${path}" slot of <${fiber.type as string}> must be a single element (got ${ids.length})`));
			}
			return null;
		}
		return { $node: ids[0] };
	}
}

function entriesOf(output: unknown): Entry[] {
	const entries: Entry[] = [];
	flatten(output, entries, null, "");
	return entries;
}

function hostIds(fiber: Fiber): number[] {
	return fiber.tag === "host" ? [fiber.nodeId] : fiber.children.flatMap(hostIds);
}

function childIds(fiber: Fiber): number[] {
	return fiber.children.flatMap(hostIds);
}
