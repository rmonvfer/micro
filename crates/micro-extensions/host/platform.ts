// The parts of the extension API that micro answers on its own side of the pipe: settings,
// storage, brokered HTTP, sign-ins, and the harness. Capabilities are enforced there; here a
// refusal arrives as `{ error }` and becomes a thrown Error.

import type { Json } from "./host-wire.ts";

type Wire = { ask: (request: Json) => Promise<Json>; send: (message: Json) => void };

export type StorageScope = "global" | { projectRoot: string } | { sessionId: string };

function scopeName(scope: StorageScope | undefined): string {
	if (scope === undefined || scope === "global") {
		return "global";
	}
	if ("projectRoot" in scope) {
		return `project:${scope.projectRoot}`;
	}
	return `session:${scope.sessionId}`;
}

/** Ask micro something; throw what it refused with. */
export function requester(wire: Wire) {
	return async (request: string, payload: Json = {}): Promise<Json> => {
		const answer = await wire.ask({ type: "request", request, ...payload });
		if (typeof answer.error === "string") {
			throw new Error(answer.error);
		}
		return answer;
	};
}

/** What a plugin is listening to, by the id it gave micro, and what to do with each thing heard. */
const subscriptions = new Map<string, (data: Json) => void>();
let nextSubscription = 0;

/** Hand a harness announcement to whoever subscribed to it. */
export function handleHarnessMessage(message: Json): boolean {
	if (message.type !== "harness_event") {
		return false;
	}
	const listener = subscriptions.get(String(message.subscription));
	try {
		listener?.(message.data as Json);
	} catch (error) {
		console.error(`a harness listener failed: ${error}`);
	}
	return true;
}

/** Statuses a Response may not carry a body for. */
const NO_BODY = new Set([101, 204, 205, 304]);

function toResponse(reply: Json): Response {
	const status = Number(reply.status);
	let body: BodyInit | null = null;
	if (!NO_BODY.has(status)) {
		if (typeof reply.body === "string") {
			body = reply.body;
		} else if (typeof reply.bodyBase64 === "string") {
			body = Buffer.from(reply.bodyBase64, "base64");
		}
	}
	const response = new Response(body, {
		status,
		statusText: String(reply.statusText ?? ""),
		headers: reply.headers as Record<string, string>,
	});
	Object.defineProperty(response, "url", { value: String(reply.url ?? "") });
	return response;
}

function headerRecord(headers: HeadersInit | undefined): Record<string, string> {
	const record: Record<string, string> = {};
	new Headers(headers).forEach((value, name) => {
		record[name] = value;
	});
	return record;
}

export interface BrokeredFetchInit extends RequestInit {
	/** The provider whose credential micro adds. The credential never enters this process. */
	auth?: string;
	timeoutMs?: number;
}

/** The API surface for one registration. */
export function platformApi(wire: Wire) {
	const call = requester(wire);
	const harnessCall = async (method: string, args: Json = {}): Promise<any> =>
		(await call("harness_call", { method, args })).value;
	const links = async (request: string, payload: Json): Promise<Json[]> =>
		(await call(request, payload)).links as Json[];

	/** Listen to what the harness announces; call the returned function to stop. */
	const subscribe = (topic: string, filter: Json, listener: (data: any) => void): (() => void) => {
		const subscription = `sub-${nextSubscription++}`;
		subscriptions.set(subscription, listener);
		call("harness_subscribe", { topic, filter, subscription }).catch((error) => {
			subscriptions.delete(subscription);
			console.error(`cannot subscribe to ${topic}: ${error}`);
		});
		return () => {
			if (subscriptions.delete(subscription)) {
				call("harness_unsubscribe", { subscription }).catch(() => {});
			}
		};
	};

	return {
		settings: {
			async get<T = unknown>(key: string): Promise<T> {
				return (await call("settings_get", { key })).value as T;
			},
			async set(key: string, value: unknown): Promise<void> {
				await call("settings_set", { key, value });
			},
			async list(): Promise<Json[]> {
				return (await call("settings_list")).settings as Json[];
			},
		},

		storage: {
			kv: {
				async get<T = unknown>(key: string, scope?: StorageScope): Promise<T | undefined> {
					const value = (await call("storage_kv_get", { key, scope: scopeName(scope) })).value;
					return value === null ? undefined : (value as T);
				},
				async set(key: string, value: unknown, scope?: StorageScope): Promise<void> {
					await call("storage_kv_set", { key, value, scope: scopeName(scope) });
				},
				async delete(key: string, scope?: StorageScope): Promise<void> {
					await call("storage_kv_delete", { key, scope: scopeName(scope) });
				},
				async list<T = unknown>(
					prefix = "",
					scope?: StorageScope,
				): Promise<Array<{ key: string; value: T }>> {
					const answer = await call("storage_kv_list", { prefix, scope: scopeName(scope) });
					return answer.entries as Array<{ key: string; value: T }>;
				},
			},
			sql: {
				async exec(sql: string, params: unknown[] = []): Promise<{ changes: number; lastInsertRowid: number }> {
					const answer = await call("storage_sql_exec", { sql, params });
					return { changes: Number(answer.changes), lastInsertRowid: Number(answer.lastInsertRowid) };
				},
				async query<T = Record<string, unknown>>(sql: string, params: unknown[] = []): Promise<T[]> {
					return (await call("storage_sql_query", { sql, params })).rows as T[];
				},
			},
		},

		auth: {
			async status(
				provider: string,
			): Promise<{ connected: boolean; method?: string; source?: string; expires?: number }> {
				const answer = await call("auth_status", { provider });
				return {
					connected: answer.connected === true,
					method: (answer.method as string | null) ?? undefined,
					source: answer.source as string | undefined,
					expires: (answer.expires as number | null) ?? undefined,
				};
			},
			/** Run the provider's sign-in; the person is told where to go through the interface. */
			async promptSignIn(provider: string, method?: string): Promise<boolean> {
				try {
					const answer = await call("auth_sign_in", { provider, method });
					return answer.connected === true;
				} catch {
					return false;
				}
			},
			async signOut(provider: string): Promise<void> {
				await call("auth_sign_out", { provider });
			},
			/** Keep an API key the person typed. micro stores it; the plugin never reads it back. */
			async setApiKey(provider: string, key: string): Promise<void> {
				await call("auth_set_key", { provider, key });
			},
		},

		/** HTTP through micro, limited to the hosts the manifest names as `network:<host>`. */
		async fetch(url: string | URL, init: BrokeredFetchInit = {}): Promise<Response> {
			let body: string | undefined;
			let bodyBase64: string | undefined;
			const given = init.body as unknown;
			if (typeof given === "string") {
				body = given;
			} else if (given instanceof URLSearchParams) {
				body = given.toString();
			} else if (given instanceof ArrayBuffer || ArrayBuffer.isView(given)) {
				bodyBase64 = Buffer.from(given as ArrayBuffer).toString("base64");
			} else if (given !== undefined && given !== null) {
				throw new Error("a brokered fetch body must be a string, URLSearchParams or bytes");
			}
			const reply = await call("fetch", {
				url: String(url),
				method: init.method,
				headers: headerRecord(init.headers),
				body,
				bodyBase64,
				auth: init.auth,
				timeoutMs: init.timeoutMs,
			});
			return toResponse(reply);
		},

		/** What the harness knows and can do. Reading needs `harness_read`, acting `harness_control`. */
		harness: {
			projects: {
				list: (): Promise<Json[]> => harnessCall("projects.list"),
				getScope: (): Promise<string[]> => harnessCall("projects.get_scope"),
				onScopeChange: (listener: (projectRoots: string[]) => void): (() => void) =>
					subscribe("scope", {}, (data) => listener((data.projectRoots as string[]) ?? [])),
				gitInfo: (projectRoot: string): Promise<Json | null> => harnessCall("projects.git_info", { projectRoot }),
			},

			threads: {
				list: (filter: Json = {}): Promise<Json[]> => harnessCall("threads.list", filter),
				get: (sessionId: string): Promise<Json | null> => harnessCall("threads.get", { sessionId }),
				getEntries: (sessionId: string, options: { sinceEntryId?: string } = {}): Promise<Json[]> =>
					harnessCall("threads.get_entries", { sessionId, ...options }),
				getUsage: (sessionId: string): Promise<Json> => harnessCall("threads.get_usage", { sessionId }),
				/** Every agent event, from every thread or the ones the filter names. */
				subscribeEvents: (
					filter: { sessionId?: string; projectRoot?: string },
					listener: (envelope: { sessionId: string; projectRoot: string; event: Json }) => void,
				): (() => void) => subscribe("threads", filter, listener),
				create: (options: Json): Promise<{ sessionId: string; tabId?: number }> =>
					harnessCall("threads.create", options),
				prompt: (sessionId: string, prompt: Json | string): Promise<{ disposition: string }> =>
					harnessCall("threads.prompt", { sessionId, prompt: typeof prompt === "string" ? { text: prompt } : prompt }),
				steer: (sessionId: string, message: Json | string): Promise<void> =>
					harnessCall("threads.steer", { sessionId, message: typeof message === "string" ? { text: message } : message }),
				abort: (sessionId: string): Promise<void> => harnessCall("threads.abort", { sessionId }),
				focus: (sessionId: string): Promise<void> => harnessCall("threads.focus", { sessionId }),
			},

			/** Which threads work on which things, shared by every interface. */
			links: {
				link: async (sessionId: string, entity: Json): Promise<Json> =>
					(await call("harness_links_link", { sessionId, entity })).link as Json,
				unlink: async (sessionId: string, ref: { kind: string; key: string }): Promise<boolean> =>
					(await call("harness_links_unlink", { sessionId, ...ref })).removed === true,
				forSession: (sessionId: string): Promise<Json[]> => links("harness_links_for_session", { sessionId }),
				forEntity: (kind: string, key: string): Promise<Json[]> => links("harness_links_for_entity", { kind, key }),
				listByKind: (kind: string, filter: { projectRoot?: string } = {}): Promise<Json[]> =>
					links("harness_links_list_by_kind", { kind, ...filter }),
				subscribe: (listener: (change: Json) => void): (() => void) => subscribe("links", {}, listener),
			},

			/** Move around the desktop app. Rejected in an interface that has no views. */
			navigation: {
				openPage: (pageId: string, params: Json = {}): Promise<void> =>
					harnessCall("navigation.open_page", { pageId, params }),
				openSurface: (
					surfaceId: string,
					props: Json = {},
					options: { instanceKey?: string; focus?: boolean } = {},
				): Promise<{ instanceId: string }> =>
					harnessCall("navigation.open_surface", { surfaceId, props, ...options }),
				closeSurface: (instanceId: string): Promise<void> =>
					harnessCall("navigation.close_surface", { instanceId }),
				openBuiltInSurface: (
					kind: "diff" | "files" | "terminal" | "browser",
					args: { path?: string; url?: string; sessionId?: string } = {},
				): Promise<void> => harnessCall("navigation.open_builtin", { kind, ...args }),
			},
		},
	};
}
