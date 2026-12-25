// `@micro/sdk`: types for plugin authors. Nothing here exists at runtime; import it with
// `import type`.

export type RuntimeMode = "gui" | "tui" | "print" | "rpc";
export type ThinkingLevel = "off" | "minimal" | "low" | "medium" | "high" | "xhigh";

export interface ProjectSummary {
	root: string;
	name: string;
	remotes?: string[];
	branch?: string;
	[key: string]: unknown;
}

export interface ThreadSummary {
	sessionId: string;
	projectRoot: string;
	title?: string;
	status?: string;
	[key: string]: unknown;
}

export interface EntityLinkInput {
	kind: string;
	key: string;
	displayKey: string;
	title: string;
	url?: string;
	state?: string;
	metadata?: Record<string, unknown>;
}

export interface EntityLink extends EntityLinkInput {
	sessionId?: string;
}

export interface SessionContext {
	readonly mode: RuntimeMode;
	readonly hasUI: boolean;
	readonly sessionId?: string;
	readonly projectRoot?: string;
	readonly cwd: string;
	readonly thinkingLevel?: ThinkingLevel;
	executeTool?(name: string, args: Record<string, unknown>): Promise<unknown>;
	readonly ui: {
		notify(message: string, type?: "info" | "warning" | "error"): void;
		select(title: string, options: string[]): Promise<string | undefined>;
		confirm(title: string, message: string): Promise<boolean>;
		input(title: string, placeholder?: string): Promise<string | undefined>;
		setStatus(key: string, text?: string): void;
	};
	[key: string]: unknown;
}

export interface ToolDefinition<TParams = any> {
	name: string;
	label?: string;
	description?: string;
	parameters?: unknown;
	execute(toolCallId: string, params: TParams, signal?: AbortSignal, onUpdate?: (partial: unknown) => void, ctx?: SessionContext): unknown;
	[key: string]: unknown;
}

export interface PluginAuthApi {
	status(provider: string): Promise<{ connected: boolean; accountLabel?: string; method?: string }>;
	promptSignIn(provider: string): Promise<boolean>;
	onChange(provider: string, cb: (connected: boolean) => void): () => void;
}

export interface PluginSettingsApi {
	get<T = unknown>(key: string): T | undefined;
	set(key: string, value: unknown): void | Promise<void>;
	[key: string]: unknown;
}

export type StorageScope = "global" | { projectRoot: string } | { sessionId: string };

export interface PluginStorageApi {
	readonly kv: {
		get<T = unknown>(key: string, scope?: StorageScope): Promise<T | undefined>;
		set(key: string, value: unknown, scope?: StorageScope): Promise<void>;
		delete(key: string, scope?: StorageScope): Promise<void>;
		list<T = unknown>(prefix?: string, scope?: StorageScope): Promise<Array<{ key: string; value: T }>>;
	};
	[key: string]: unknown;
}

export interface MentionCandidate {
	id: string;
	label: string;
	[key: string]: unknown;
}

export interface MentionProvider {
	search(query: string, ctx: { sessionId?: string; projectRoot?: string }): Promise<MentionCandidate[]>;
	resolve(item: MentionCandidate): Promise<{ label: string; promptContext: string; link?: EntityLinkInput }>;
}

export interface PageViewProps<P = Record<string, unknown>> {
	params: P;
}

export interface SurfaceViewProps<P = Record<string, unknown>> {
	props: P;
	instanceKey?: string;
}

export interface ToolRendererProps<TArgs = unknown, TDetails = unknown> {
	status: string;
	args: TArgs;
	details?: TDetails;
	output?: unknown;
}

export type ComponentType<P> = (props: P) => unknown;

export interface GuiRegistrationApi {
	registerPage<P = Record<string, unknown>>(pageId: string, component: ComponentType<PageViewProps<P>>): void;
	registerSurface<P = Record<string, unknown>>(surfaceId: string, component: ComponentType<SurfaceViewProps<P>>): void;
	registerThreadDetails(blockId: string, component: ComponentType<{ sessionId: string; projectRoot: string }>): void;
	registerToolRenderer<TArgs = unknown, TDetails = unknown>(
		toolName: string,
		component: ComponentType<ToolRendererProps<TArgs, TDetails>>,
	): void;
	registerMentionProvider(mentionId: string, provider: MentionProvider): void;
}

export interface MicroPluginApi {
	readonly events: { emit(channel: string, data: unknown): void; on(channel: string, handler: (data: unknown) => void): () => void };
	on(event: string, handler: (event: any, ctx: SessionContext) => unknown): void;
	registerTool<TParams = any>(tool: ToolDefinition<TParams>): void;
	registerCommand(name: string, command: { description?: string; handler: (args: string, ctx: SessionContext) => unknown }): void;
	registerShortcut(key: string, shortcut: { description?: string; handler: (ctx: SessionContext) => unknown }): void;
	exec(cmd: string, args?: string[], options?: Record<string, unknown>): Promise<{ stdout: string; stderr: string; code: number }>;
	readonly settings?: PluginSettingsApi;
	readonly storage?: PluginStorageApi;
	readonly auth?: PluginAuthApi;
	readonly harness?: unknown;
	/** Only defined when the mode is "gui". */
	readonly gui?: GuiRegistrationApi;
	fetch?(url: string | URL, init?: RequestInit & { auth?: string }): Promise<Response>;
	[key: string]: unknown;
}

export type Plugin = (micro: MicroPluginApi) => void | Promise<void>;
