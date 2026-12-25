# Extensions

Extensions add tools, slash commands, key bindings, event handlers, providers, and terminal UI components. They are TypeScript modules loaded by a separate Bun process.

Bun is required only when extensions are enabled. The Rust agent continues to work without it.

## Write a single-file extension

Create `.micro/extensions/hello.ts` in a project:

```ts
export const capabilities = ["commands", "ui"];

export default (micro) => {
  micro.registerCommand("hello", {
    description: "say hello",
    handler: async (args, ctx) => {
      ctx.ui.notify(`hello ${args || "world"}`);
      return "done";
    },
  });
};
```

Trust the project and start micro. `/hello Ramon` runs the command.

A single file needs no build or installation step. User extensions placed in micro's own `extensions/` directory load for every project.

Load another file for one run with:

```bash
micro --extension ./path/to/extension.ts
```

## Capabilities

An extension declares which parts of the host API it needs:

```ts
export const capabilities = ["tools", "commands", "exec", "ui"];
```

Packages may declare the same list in `package.json`:

```json
{
  "name": "@scope/name",
  "micro": {
    "extensions": ["./src/index.ts"],
    "capabilities": ["tools", "exec"]
  }
}
```

Available capability names are:

```text
tools              commands           events
exec               builtin_tools      provider_stream
send_user_message  send_message       session_write
session_control    context            ui
providers          flags              mcp_servers
```

Read-only getters do not require a capability. Host operations outside the declared set return a named error. The session continues and the request is recorded as an `extension_crossing` event.

Extensions without a manifest use a compatibility path. micro determines the capabilities they request and may ask for a one-time decision. The answer is saved in `capabilities.json`.

Capabilities control access to micro's host API. Bun runs in a separate process sandbox with no inherited environment, no network access, and read-only access to the active workspace and loaded packages. See [Security model](security.md).

## Register a tool

```ts
import { Type } from "@earendil-works/pi-ai";

export const capabilities = ["tools"];

export default (micro) => {
  micro.registerTool({
    name: "greet",
    label: "Greeting",
    description: "Generate a greeting",
    parameters: Type.Object({
      name: Type.String({ description: "Name to greet" }),
    }),
    async execute(_callId, params) {
      return {
        content: [{ type: "text", text: `Hello, ${params.name}` }],
        details: {},
      };
    },
  });
};
```

Registered tools are offered to the model unless the active tool allowlist excludes them.

### Tool exposure

`exposure` controls how the model reaches a tool. "Callable" means callable from other tools through `ctx.executeTool()`, as [`codemode`](codemode.md) scripts call them. `direct`, the default, is declared to the model and callable. `model-only` is declared but never callable, for tools that orchestrate other tools or ask the user. `codemode` is callable and listed in the `codemode` description, but not declared. `deferred` is callable and found by `tool_search` or a script's `searchTools()`, but never listed. `hidden` is registered but unreachable.

`namespace: { name, description, instructions }` groups related tools under one heading in the `codemode` description; scripts read `instructions` with `describeNamespace(name)`. `annotations` carry the MCP hints `readOnlyHint`, `destructiveHint`, `idempotentHint`, and `openWorldHint`; they are not verified, and `getAllTools()` reports them with each tool's exposure and namespace.

A tool that declares `outputSchema` returns its answer as data in `structuredContent`, which scripts receive instead of the text. A result with `isError: true` reaches the model as an error while the call itself succeeded.

```ts
micro.registerTool({
  name: "issue_count",
  description: "Count open issues",
  parameters: Type.Object({ label: Type.String() }),
  exposure: "codemode",
  namespace: { name: "tracker", description: "The issue tracker" },
  outputSchema: { type: "object", properties: { open: { type: "number" } }, required: ["open"] },
  async execute(_callId, params) {
    const open = await countIssues(params.label);
    return { content: [{ type: "text", text: `${open} open` }], structuredContent: { open } };
  },
});
```

### Call other tools

A tool's `ctx.tools` lists the tools it may call, and `ctx.executeTool(name, args)` calls one through the same checks as a call the model makes: `tool_call` and `tool_result` handlers, the sandbox, and approval. It resolves to `{ toolCall, result, isError }` and does not throw when the tool fails. Each nested call emits `tool_execution_start` and `tool_execution_end` with `parentToolCallId`, and the calling tool's result records the calls as `nestedCalls`, bounded to 256 calls and 32 KiB of arguments. Tokens a nested call reports in `usage` are added to the calling tool's result.

```ts
async execute(_callId, params, _signal, _onUpdate, ctx) {
  const { result, isError } = await ctx.executeTool("read", { path: params.path });
  return { content: isError ? [{ type: "text", text: "unreadable" }] : result.content };
}
```

## Add MCP servers

`micro.registerMcpServer(name, config)` adds an [MCP server](mcp.md) for the current session, with `config` in the shape of an `mcpServers` entry. Unlike a project `mcp.json`, it may use `"auth": { "provider": "<name>" }`. The extension needs the `mcp_servers` capability, since these servers run, or are reached, outside the command sandbox.

```ts
micro.registerMcpServer("jira", { url: "https://mcp.example.com/jira", exposure: "deferred" });
micro.unregisterMcpServer("jira");
```

Servers registered while the extension loads connect with the `mcp.json` servers. Servers registered later connect right away, and their tools are reached through `tool_search` or `codemode` when the session offers them; `unregisterMcpServer()` makes a server's tools unreachable. Registrations are not saved, so register again on every load. An `mcp.json` entry of the same name takes precedence, a name another extension registered throws, and `micro.getMcpServers()` lists every registration with the extension that made it.

## Run commands

`micro.exec` runs a command through micro's command sandbox:

```ts
const result = await micro.exec("git", ["status", "--short"]);
```

The result includes stdout, stderr, exit status, and sandbox-denial fields. The extension needs the `exec` capability.

The Bun host has its own process sandbox and cannot write files directly. Use brokered APIs such as `micro.exec` or session methods when an extension needs to change state. `micro.exec` requires the `exec` capability, and the requested command runs under the session's command policy. Under `workspace-write`, it cannot write outside the workspace or use the network.

On a platform where micro cannot enforce the Bun-host sandbox, extensions do not run.

## Events

Register a handler with `micro.on(name, handler)`.

Common lifecycle events include:

- `session_start` and `shutdown`;
- `agent_start`, `agent_end`, and `agent_settled`;
- `turn_start` and `turn_end`;
- `message_start`, `message_update`, and `message_end`;
- `tool_execution_start`, `tool_execution_update`, and `tool_execution_end`.

An exception in one handler is reported without preventing other handlers from running.

`thinking_level_select` fires with `level` and `previousLevel` whenever the reasoning level in force changes, and `model_select` fires with `model`, `previousModel` and `source` (`set` or `cycle`) whenever a different model is chosen. Both fire for every way of changing them: `/model`, `/thinking`, `shift+tab`, `ctrl+p`, `micro.setModel`, `micro.setThinkingLevel`, and RPC. When a switch moves the level to the nearest one the new model supports, `thinking_level_select` fires first. Handlers, and anything an extension reads afterwards through `ctx.model`, `ctx.thinkingLevel`, `micro.getModel()` or `micro.getThinkingLevel()`, see the new values.

```ts
micro.on("model_select", (event) => {
  console.log(`${event.previousModel.id} -> ${event.model.id} (${event.source})`);
});
```

A `tool_call` handler runs before a tool does. Returning `{ block: true, reason }` stops the call, and the model reads the reason in place of the tool's output. Adding `terminate: true` also ends the run when every call in that batch was blocked this way, so micro does not ask the model again; a batch where any call ran or was blocked without it continues as usual.

```ts
micro.on("tool_call", (event) => {
  if (event.toolName === "bash") {
    return { block: true, reason: "Shell access is off for this task", terminate: true };
  }
});
```

`provider_stream_event` fires for each provider stream event as micro parsed it, before micro reads it into its own events: an SSE frame's JSON, or a Bedrock event keyed by its type. The event names the `provider`, `api` and `model`, and `event.data` holds the parsed value, which can carry fields micro does not read, such as a gateway's per-request cost. It is not the original bytes. The event is notification-only, arrives in stream order, and is not persisted; micro forwards them only when an extension listens.

A `cache_warming_decision` handler runs before each [prompt-cache refresh](configuration.md#cache_warming) with micro's decision in `action` and its inputs `warmCost`, `missCost`, and `continuationProbability`. Returning `{ action: "warm" }` or `{ action: "stop" }` overrides it; `stop` ends warming until the next request, and the last handler that returns an action wins. The extension needs the `events` capability.

```ts
micro.on("cache_warming_decision", (event) => (event.missCost > 1 ? { action: "warm" } : undefined));
```

## Models

`ctx.modelRegistry` looks up models of every type and runs image generation and classification with the session's credentials, billing what they use to the session. See [Image and classifier models](models.md). `micro.registerVirtualModel()` lists a model whose router picks a physical model for each request; see [Virtual models](virtual-models.md).

## Terminal UI

`ctx.ui` provides notifications, prompts, selectors, editors, status text, widgets, headers, footers, overlays, autocomplete, and custom editor components.

A component implements `render(width)` and may implement `handleInput(data)`. The component remains in the extension process; micro requests rendered lines over the host pipe.

UI calls require the `ui` capability. Headless modes cannot satisfy interactive prompts.

## Install packages

Use a package when the extension has several files or its own dependencies:

```bash
micro install npm:@scope/name
micro install git:github.com/user/repo
micro install ./some/directory
micro install --local ./some/directory
```

Global packages load in every project. `--local` installs for the current project.

List and remove packages with:

```bash
micro list
micro remove npm:@scope/name
micro remove --local ./some/directory
```

Dependencies are fetched during installation, not during an agent session.

## Deactivation

An extension may export a cleanup function:

```ts
export const deactivate = () => watcher.close();
```

micro calls it when the package is removed. Registered tools, commands, and UI components are withdrawn whenever the extension host stops, including an unexpected host exit.

Installed packages may declare `skills`, `prompts`, and `themes` alongside `extensions` in `package.json`. Paths and globs resolve within the package root. Prefix a glob with `!` to exclude it and use an empty array to disable a resource type.

## pi compatibility

micro accepts `micro.extensions` and `pi.extensions` entries in `package.json`. Extensions may import the `@earendil-works/pi-*` and older `@mariozechner/*` package names supplied by the host compatibility layer.

The compatibility suite checks how the examples under `examples/extensions` load against the real micro binary and fails if any example cannot complete a plain turn. APIs tied to pi's own agent loop, session runtime, interactive mode, or terminal image protocols do not have micro equivalents and return named runtime errors.

See the [extension examples on GitHub](https://github.com/rmonvfer/micro/tree/main/examples/extensions) and [Testing extensions](extension-testing.md).

## Load failures

A failed extension does not stop the session. micro prints:

```text
note: <path> was not loaded: <reason>
```

In `--print` mode, an invoked command whose extension handler throws causes a non-zero process exit and writes the error to stderr.

## Unified TUI & GUI plugins

For plugins that ship native GUI views (`@micro/ui`), brokered HTTP (`micro.fetch`), declarative auth (`micro.auth`), SQLite/KV storage (`micro.storage`), or harness/session links (`micro.harness`), see [Unified TUI & GUI Plugins](plugins.md).
