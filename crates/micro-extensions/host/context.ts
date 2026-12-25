

import { modelRegistryFor } from "./host-models.ts";
import { ask, currentSession, type Json, wireFor } from "./host-wire.ts";

/** What one session is doing, kept apart from every other session this host serves. */
interface SessionState {
	/** Whether a run is in flight, and the controller whose signal is handed out for its duration. */
	turn: { idle: boolean; controller: AbortController | undefined; waiters: Array<() => void> };
	/** Resolvers waiting for the next `session_start` with a given `reason`. */
	sessionStarted: Map<string, Array<() => void>>;
	/** Every tool that exists, as the last snapshot described them. */
	tools: Json[];
	/** Every command that can be typed, as the last snapshot described them. */
	slashCommands: Json[];
	/** What the last snapshot said the thinking level was. */
	thinking: string;
	/** What the last snapshot said the session was called, if anything. */
	named: string | undefined;
	/** The tools the model is being offered, as of the last snapshot. */
	active: string[];
	/** The real session id, once micro has said which session this attachment is. */
	sessionId: string | undefined;
	/** Where this session works. Falls back to where the host was told it runs. */
	cwd: string | undefined;
	trusted: boolean | undefined;
	hasUI: boolean | undefined;
	worktree: string | undefined;
}

const states = new Map<string, SessionState>();

function freshState(): SessionState {
	return {
		turn: { idle: true, controller: undefined, waiters: [] },
		sessionStarted: new Map(),
		tools: [],
		slashCommands: [],
		thinking: "off",
		named: undefined,
		active: [],
		sessionId: undefined,
		cwd: undefined,
		trusted: undefined,
		hasUI: undefined,
		worktree: undefined,
	};
}

/** The state of the session the running code is working for. */
function state(): SessionState {
	const key = currentSession() ?? "";
	let found = states.get(key);
	if (!found) {
		found = freshState();
		states.set(key, found);
	}
	return found;
}

/** Start keeping state for a session, with where it works. */
export function openSession(session: string, message: Json): void {
	const opened = states.get(session) ?? freshState();
	opened.cwd = (message.cwd as string | undefined) ?? opened.cwd;
	opened.trusted = message.trusted === undefined ? opened.trusted : message.trusted === true;
	opened.hasUI = message.has_ui === undefined ? opened.hasUI : message.has_ui === true;
	opened.worktree = (message.worktree as string | undefined) ?? opened.worktree;
	opened.sessionId = (message.session_id as string | undefined) ?? opened.sessionId;
	states.set(session, opened);
}

/** Say which real session an attachment is, once micro has made it. */
export function bindSession(session: string, sessionId: string): void {
	openSession(session, { session_id: sessionId });
}

/** Forget a session. */
export function closeSession(session: string): void {
	const closed = states.get(session);
	if (closed) {
		closed.turn.controller?.abort();
		for (const resolve of closed.turn.waiters.splice(0)) {
			resolve();
		}
	}
	states.delete(session);
}

/** The sessions this host is serving, by the name micro attached them under. */
export function openSessions(): string[] {
	return [...states.keys()].filter((key) => key !== "");
}

/** The real session id of the running code's session, when micro has said. */
export function sessionIdOf(): string | undefined {
	return state().sessionId ?? currentSession();
}

/** Track the run's own state from the lifecycle events micro forwards. */
export function noted(event: string, payload: Json): void {
	const mine = state();
	if (event === "agent_start") {
		mine.turn.idle = false;
		mine.turn.controller = new AbortController();
	} else if (event === "agent_settled") {
		mine.turn.idle = true;
		mine.turn.controller?.abort();
		mine.turn.controller = undefined;
		for (const resolve of mine.turn.waiters.splice(0)) {
			resolve();
		}
	} else if (event === "session_start") {
		const reason = payload.reason as string | undefined;
		if (reason) {
			const waiting = mine.sessionStarted.get(reason) ?? [];
			mine.sessionStarted.delete(reason);
			for (const resolve of waiting) {
				resolve();
			}
		}
	}
}

/**
 * How long a session replacement is given to actually happen before giving up on it and answering
 * `{ cancelled: true }`.
 */
const SESSION_REPLACEMENT_TIMEOUT_MS = 10_000;

/** Wait for the next `session_start` with this reason, or give up. */
function waitForSessionStart(reason: string): Promise<boolean> {
	const mine = state();
	return new Promise((resolve) => {
		const waiting = mine.sessionStarted.get(reason) ?? [];
		waiting.push(() => resolve(true));
		mine.sessionStarted.set(reason, waiting);
		setTimeout(() => resolve(false), SESSION_REPLACEMENT_TIMEOUT_MS);
	});
}

/** Where this host is running, and whether the project it is running in is trusted. */
export const where = { cwd: process.cwd(), hasUI: false, mode: "tui" as string, trusted: false };

/** Fill in what micro says about this run. */
export function located(message: Json): void {
	where.cwd = (message.cwd as string) ?? process.cwd();
	where.hasUI = message.has_ui === true;
	// The desktop app was once called "harness"; extensions see one name for it.
	const mode = (message.mode as string | undefined) ?? "tui";
	where.mode = mode === "harness" ? "gui" : mode;
	where.trusted = message.trusted === true;
}

/** Where the running code's session works. */
export function cwd(): string {
	return state().cwd ?? where.cwd;
}

export function trusted(): boolean {
	return state().trusted ?? where.trusted;
}

export function hasUI(): boolean {
	return state().hasUI ?? where.hasUI;
}

/** How long `snapshot` waits for micro before giving a call the empty answer instead. */
const SNAPSHOT_TIMEOUT_MS = 2_000;


export async function snapshot(commandContext: boolean): Promise<Json> {
	const mine = state();
	const asked = ask({ type: "request", request: "get_context", commandContext });
	const gaveUp = new Promise<Json>((resolve) => {
		setTimeout(() => resolve({}), SNAPSHOT_TIMEOUT_MS);
	});
	const answer = await Promise.race([asked, gaveUp]);
	if (Array.isArray(answer.activeTools)) {
		mine.active = answer.activeTools as string[];
	}
	if (typeof answer.thinkingLevel === "string") {
		mine.thinking = answer.thinkingLevel;
	}

	if ("sessionName" in answer) {
		mine.named = typeof answer.sessionName === "string" ? answer.sessionName : undefined;
	}
	if (Array.isArray(answer.allTools)) {
		mine.tools = answer.allTools as Json[];
	}
	if (Array.isArray(answer.commands)) {
		mine.slashCommands = answer.commands as Json[];
	}
	return answer;
}

export function allTools(): Json[] {
	return state().tools;
}

export function commands(): Json[] {
	return state().slashCommands;
}

export function thinkingLevel(): string {
	return state().thinking;
}

export function sessionName(): string | undefined {
	return state().named;
}

/** The tool names the last snapshot reported. */
export function activeTools(): string[] {
	return state().active;
}


export function noteActiveTools(names: string[]): void {
	state().active = [...names];
}


function branchFrom(byId: Map<string, Json>, fromId: string | undefined): Json[] {
	const path: Json[] = [];
	let current = fromId ? byId.get(fromId) : undefined;
	while (current) {
		path.push(current);
		const parentId = current.parentId as string | null;
		current = parentId ? byId.get(parentId) : undefined;
	}
	path.reverse();
	return path;
}

/** pi's `ReadonlySessionManager`, built from the one snapshot `get_context` already took. */
function sessionManagerFor(session: Json | undefined): Json {
	const entries = (session?.entries as Json[] | undefined) ?? [];
	const labels = (session?.labels as Record<string, string> | undefined) ?? {};
	const byId = new Map<string, Json>();
	for (const entry of entries) {
		byId.set(entry.id as string, entry);
	}
	const leafId = (session?.leafId as string | null | undefined) ?? null;

	return {
		getCwd: (): string => (session?.cwd as string) ?? "",
		getSessionDir: (): string => (session?.dir as string) ?? "",
		getSessionId: (): string => (session?.id as string) ?? "",
		getSessionFile: (): string | undefined => (session?.file as string | undefined) ?? undefined,
		getLeafId: (): string | null => leafId,
		getLeafEntry: (): Json | undefined => (leafId ? byId.get(leafId) : undefined),
		getEntry: (id: string): Json | undefined => byId.get(id),
		getLabel: (id: string): string | undefined => labels[id],
		getBranch: (fromId?: string): Json[] => branchFrom(byId, fromId ?? leafId ?? undefined),
		
		buildContextEntries: (): Json[] => branchFrom(byId, leafId ?? undefined),
		getHeader: (): Json | null => (session?.header as Json | undefined) ?? null,
		getEntries: (): Json[] => entries,
		getTree: (): Json[] => {
			const children = new Map<string | null, Json[]>();
			for (const entry of entries) {
				const parentId = (entry.parentId as string | null) ?? null;
				const siblings = children.get(parentId) ?? [];
				siblings.push(entry);
				children.set(parentId, siblings);
			}
			const node = (entry: Json): Json => ({
				entry,
				children: (children.get(entry.id as string) ?? []).map(node),
				label: labels[entry.id as string],
			});
			return (children.get(null) ?? []).map(node);
		},
		getSessionName: (): string | undefined => (session?.name as string | undefined) ?? undefined,
	};
}


async function replacedSessionContext(ui: Json, extension: string): Promise<Json> {
	const { send } = wireFor(extension);
	const ctx = await contextFor(ui, extension, true);
	ctx.sendMessage = async (message: Json, options?: Json): Promise<void> => {
		send({ type: "action", action: "send_message", message, options: options ?? {} });
	};
	ctx.sendUserMessage = async (content: unknown, options?: Json): Promise<void> => {
		send({ type: "action", action: "send_user_message", content, options: options ?? {} });
	};
	return ctx;
}


async function replaceSession(
	ui: Json,
	extension: string,
	reason: string,
	request: Json,
	withSession: ((ctx: Json) => Promise<void>) | undefined,
): Promise<Json> {
	const arrived = waitForSessionStart(reason);
	const queued = await wireFor(extension).ask(request);
	if (queued.cancelled === true) {
		return queued;
	}
	if (!(await arrived)) {
		return { cancelled: true };
	}
	if (withSession) {
		await withSession(await replacedSessionContext(ui, extension));
	}
	return { cancelled: false };
}

/** The context every tool, command and handler is called with. */
export async function contextFor(ui: Json, extension: string, commandContext = false): Promise<Json> {
	return contextFrom(await snapshot(commandContext), ui, extension, commandContext);
}

/** The same context, built from a snapshot already taken. */
export function contextFrom(now: Json, ui: Json, extension: string, commandContext = false): Json {
	const { ask, send } = wireFor(extension);
	const model = now.model as Json | undefined;
	const mine = state();

	const context: Json = {
		ui,
		mode: where.mode,
		hasUI: hasUI(),
		cwd: cwd(),
		// Which session this is, since one host serves many, and where it works.
		sessionId: sessionIdOf(),
		projectRoot: cwd(),
		worktreePath: mine.worktree,
		model,
		thinkingLevel: now.thinkingLevel,
		modelRegistry: modelRegistryFor(extension),

		scopedModels: (now.scopedModels as Json[] | undefined) ?? [],
		sessionManager: sessionManagerFor(now.session as Json | undefined),
		isProjectTrusted: (): boolean => trusted(),
		isIdle: (): boolean => mine.turn.idle,
		signal: mine.turn.controller?.signal,
		
		abort: (): void => {
			send({ type: "action", action: "abort" });
		},
		shutdown: (): void => {
			send({ type: "action", action: "shutdown" });
		},
		
		getContextUsage: (): Json | undefined =>
			model ? { tokens: null, contextWindow: model.contextWindow, percent: null } : undefined,
		
		compact: (options?: Json): void => {
			send({ type: "action", action: "compact", customInstructions: options?.customInstructions });
		},
		getSystemPrompt: (): string => (now.systemPrompt as string) ?? "",
	};

	
	if (commandContext) {
		context.waitForIdle = (): Promise<void> => {
			if (mine.turn.idle) {
				return Promise.resolve();
			}
			return new Promise((resolve) => {
				mine.turn.waiters.push(resolve);
			});
		};
		
		const systemPromptOptions = (now.systemPromptOptions as Json | undefined) ?? {};
		context.getSystemPromptOptions = (): Json => ({ cwd: cwd(), ...systemPromptOptions });
		context.newSession = async (options?: Json): Promise<Json> => {
			return replaceSession(
				ui,
				extension,
				"new",
				{ type: "request", request: "new_session" },
				options?.withSession as ((ctx: Json) => Promise<void>) | undefined,
			);
		};
		context.fork = async (entryId: string, options?: Json): Promise<Json> => {
			return replaceSession(
				ui,
				extension,
				"fork",
				{
					type: "request",
					request: "fork",
					entryId,
					position: options?.position,
				},
				options?.withSession as ((ctx: Json) => Promise<void>) | undefined,
			);
		};
		context.navigateTree = async (targetId: string, options?: Json): Promise<Json> => {
			void options;
			return ask({ type: "request", request: "navigate_tree", targetId });
		};
		context.switchSession = async (sessionPath: string, options?: Json): Promise<Json> => {
			return replaceSession(
				ui,
				extension,
				"resume",
				{ type: "request", request: "switch_session", sessionPath },
				options?.withSession as ((ctx: Json) => Promise<void>) | undefined,
			);
		};
		context.reload = async (): Promise<void> => {
			await ask({ type: "request", request: "reload" });
		};
	}

	return context;
}
