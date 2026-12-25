

import { AsyncLocalStorage } from "node:async_hooks";

export type Json = Record<string, unknown>;

/**
 * Which session the code now running is working for. One host serves many sessions at once, each
 * message from micro names the session it belongs to, and everything the handler does in answer is
 * tagged with it on the way out, so micro can send it back to the right place.
 */
const sessions = new AsyncLocalStorage<string>();

/** The session the running code belongs to, if micro named one. */
export function currentSession(): string | undefined {
	return sessions.getStore();
}

/** Run something as part of a session. With no session it just runs. */
export function inSession<T>(session: string | undefined, run: () => T): T {
	return session === undefined || session === "" ? run() : sessions.run(session, run);
}

/** Requests to micro that are waiting for an answer, by id. */
const waiting = new Map<string, (value: Json) => void>();
let nextRequestId = 0;

/** Messages about views are the app's, not any one session's, so they carry no session. */
const APP_LEVEL = new Set(["gui_patch", "gui_error", "gui_title"]);

export function send(message: Json): void {
	const session = currentSession();
	const tagged =
		session !== undefined && message.session === undefined && !APP_LEVEL.has(String(message.type))
			? { ...message, session }
			: message;
	process.stdout.write(`${JSON.stringify(tagged)}\n`);
}

/** Ask micro for something and wait for the answer. */
export function ask(request: Json): Promise<Json> {
	const id = `host-${nextRequestId++}`;
	return new Promise((resolve) => {
		waiting.set(id, resolve);
		send({ ...request, id });
	});
}

/** The same two calls, tagging everything they send with the extension that made it. */
export function wireFor(extension: string): { ask: typeof ask; send: typeof send } {
	return {
		ask: (request: Json) => ask({ ...request, extension }),
		send: (message: Json) => send({ ...message, extension }),
	};
}

/** Hand micro's answer to whoever asked for it. */
export function answered(id: string, value: Json): boolean {
	const resolve = waiting.get(id);
	if (!resolve) {
		return false;
	}
	waiting.delete(id);
	resolve(value);
	return true;
}


declare global {
	// eslint-disable-next-line no-var
	var __MICRO_WIRE__: { ask: typeof ask; send: typeof send } | undefined;
}
globalThis.__MICRO_WIRE__ = { ask, send };
