# Architecture

micro is a 30-crate Rust workspace organized as a 6-layer acyclic DAG. Leaf vocabulary, core configuration and models, protocol subsystems, the agent loop, the shared headless runtime, and the terminal, CLI, and desktop frontends are separated into distinct layers.

## Main request path

```text
micro-cli / micro-app
  -> micro-runtime
    -> micro-agent
      -> micro-provider
        -> model API
```

`micro-runtime` resolves the workspace, model, credential, settings, trust decision, sandbox policy, tools, extensions, MCP servers, and session for both `micro-cli` (interactive TUI, print, and RPC modes) and `micro-app` (the native macOS desktop app).

`micro-agent` owns the model/tool loop. It builds a provider-neutral `Context`, records request metadata, streams a response, executes requested tools, appends tool results, and repeats until the model returns a response with no more tool calls.

`micro-provider` translates the shared context into the selected provider protocol and translates the streamed response back into `StreamEvent` values.

## Layered workspace crates

The workspace is structured into six acyclic layers. Lower-level crates never depend on higher layers, `micro-runtime` has zero `clap`, `ratatui`, or `gpui` dependencies, and the Layer 5 frontends (`micro-tui`, `micro-cli`, and `micro-app`) are sibling leaves—`micro-app` has zero dependency on `micro-cli` or `micro-tui`.

### Layer 0 — Leaf primitives and vocabulary

| Crate           | Responsibility                                                                               |
| --------------- | -------------------------------------------------------------------------------------------- |
| `micro-types`   | Messages, content blocks, `Usage` (`u64`), `ThinkingLevel`, `ModelPricing`, compaction budgets, frontmatter, and stream/agent/ledger events. |
| `micro-dirs`    | Configuration, data-path, and project-directory (`.micro`) resolution.                       |
| `micro-sandbox` | Command wrapping (Seatbelt on macOS, Landlock + seccomp on Linux) and file-policy checks.    |
| `micro-skills`  | Skill discovery and loading.                                                                 |
| `micro-mermaid` | Mermaid diagram parsing, layout, and rendering.                                              |
| `micro-remote`  | Phone pairing, encryption, relay protocol, and session mirroring.                            |
| `micro-theme`   | Pure RGB/Oklab palette, theme token names, and JSON theme parsing (zero TUI/GPUI deps).      |
| `micro-text`    | Presentation-neutral Myers diff, fuzzy matching, text formatting, and fence normalization.   |

### Layer 1 — Core foundation and UI-neutral contracts

| Crate           | Responsibility                                                                               |
| --------------- | -------------------------------------------------------------------------------------------- |
| `micro-ui-core` | UI-neutral interaction contracts (`UiAsker`, questionnaires, `MenuItem`, browser/task types). |
| `micro-config`  | Settings, project trust, and persisted configuration.                                        |
| `micro-auth`    | Stored credentials, OAuth state, and environment fallback.                                   |
| `micro-prompts` | Prompt-template discovery and argument expansion.                                            |
| `micro-models`  | Bundled, user, and live model catalogs.                                                      |
| `micro-context` | System prompt, project instructions, skills, and compaction.                                 |
| `micro-tools`   | Model-callable built-in tools and presentation descriptors (`describe_call`).                |

### Layer 2 — Domain and protocol subsystems

| Crate              | Responsibility                                                                            |
| ------------------ | ----------------------------------------------------------------------------------------- |
| `micro-session`    | Append-only conversations, ledger events, `.meta.json` sidecars, and blobs.               |
| `micro-provider`   | Provider request formats, SSE/stream parsers, and retry handling.                         |
| `micro-mcp`        | MCP servers over stdio and streamable HTTP, OAuth sign-in, and their tools.               |
| `micro-codemode`   | The `codemode` tool's QuickJS sandbox, script globals, and tool bridge.                   |
| `micro-extensions` | Unified Bun extension host, capability broker, and plugin manifest/storage/fetch/auth platform. |
| `micro-plugin`     | Thin compatibility re-export facade over `micro-extensions::plugin`.                      |
| `micro-device`     | iOS simulator and Android device discovery, streaming, pointer control, and `device` tool. |

### Layer 3 — Headless orchestration, commands, and testkit

| Crate            | Responsibility                                                                             |
| ---------------- | ------------------------------------------------------------------------------------------ |
| `micro-agent`    | Provider-neutral agent loop, child-agent delegation, and nested tool scopes.               |
| `micro-commands` | Slash-command parsing, outcomes, billing, and inspection views.                            |
| `micro-rpc`      | JSON-line control protocol.                                                                |
| `micro-testkit`  | Scripted providers, fake tools, and session fixtures.                                      |

### Layer 4 — Shared headless application runtime

| Crate           | Responsibility                                                                               |
| --------------- | -------------------------------------------------------------------------------------------- |
| `micro-runtime` | Headless session/runtime assembly, `SessionController`, `HostPool`, dependency-injected `SurfaceCapabilities`, `GuiSink`/`HarnessBackend` bridges, sandbox/MCP/attachment wiring. |

### Layer 5 — Frontends and binary assemblers

| Crate       | Responsibility                                                                                   |
| ----------- | ------------------------------------------------------------------------------------------------ |
| `micro-tui` | Terminal rendering and input (`ratatui`/`crossterm`).                                            |
| `micro-cli` | CLI binary, `clap` argument parsing, subcommands, print/RPC/TUI entrypoints.                     |
| `micro-app` | Native macOS GPUI desktop application (depends on `micro-runtime`/`micro-device`/`micro-theme`/`micro-text`/`micro-ui-core`, with zero dependency on `micro-cli` or `micro-tui`). |

## Provider boundary

Providers receive a `Model`, a `Context`, and a credential. `Context` contains the system prompt, conversation messages, and JSON-schema tool definitions. It describes tools but cannot execute them.

That boundary keeps provider differences out of the agent loop. Anthropic Messages, OpenAI-compatible completions, OpenAI Responses, Google APIs, Vertex, and Bedrock each implement request assembly and stream parsing. The agent consumes one event vocabulary.

The provider prepares one serialized request value. The agent hashes and enqueues that body for persistence before network I/O, then passes the same value to the provider transport. Request inspection reads the retained body and verifies its hash. A process crash can lose queued records that have not reached disk; reconstruction is the fallback for sessions that did not retain the body.

## Agent loop

For each turn, the agent:

1. builds the current context;
2. applies context and extension hooks;
3. records `turn_request` data;
4. asks the provider to stream a response;
5. emits `AgentEvent` values for the caller;
6. records usage and the completed assistant message;
7. executes valid tool calls;
8. appends tool results and starts another provider turn when needed.

A response cut off by the output-token limit does not execute incomplete tool calls. Tool errors are returned to the model as error results so the turn can recover.

Transient provider failures may be retried before any output is shown. Once content has streamed to the user, micro does not issue the same request again automatically.

A transient failure is a 408, 409, 425, 429, 500, 502, 503, or 504 response, retried up to five attempts. micro waits as long as the provider asks through `retry-after-ms` or `Retry-After` (seconds or an HTTP date); when the header is absent or unreadable it backs off exponentially from one second up to thirty. A provider that asks for more than sixty seconds is not waited out, and the failure is reported with the wait it asked for.

### Delegation and nested scopes

`micro-agent` also supports child-agent delegation (`delegation.rs`) and nested tool scopes (`nested.rs`):

- **Delegation (`subagent`)**: when enabled for persistent sessions, the parent agent can delegate a bounded task to a child `Agent` instance with its own conversation history while sharing the parent's cost budget, cancellation signal, and progress reporting.
- **Nested scopes**: tools such as `codemode` can invoke other session tools inside a nested execution scope that applies the same tool hooks and progress forwarding before returning results to the outer turn.

## Streaming

`StreamEvent` carries deltas rather than rebuilt partial messages. Consumers that need the response-so-far use `PartialResponse` to accumulate them.

Each provider stream ends with one `Done` or `Error` event. The agent layer similarly ends with `AgentEnd`.

This lets the TUI, print renderer, RPC server, and tests consume the same loop.

## Persistence

The agent sends messages, compaction records, and ledger events through one recorder channel. A separate task appends them to the session file in receive order.

Session observability lives behind the shared session reader. The CLI and TUI use the same billing, request-inspection, prefix-diff, sandbox-event, and extension-event records. The TUI may cache totals for rendering, but it does not keep a second accounting source.

Writing during the run limits data loss if the process exits unexpectedly. The agent does not wait for individual filesystem writes, but shutdown waits for the recorder channel to drain.

Compaction adds a summary and moves the active conversation head. Original messages remain in the log.

See [Ledger format](ledger.md).

## Project startup

`micro-runtime` decides project trust before loading `.micro/` resources. It then resolves the sandbox and builds tools around that policy for whichever frontend (`micro-cli`, `micro-tui`, RPC, or `micro-app`) launched the session.

This keeps untrusted extensions, settings, prompts, and skills out of the runtime rather than adding checks at each later use.

Extension capabilities are enforced separately at the host boundary. The Bun host has an empty inherited environment, no network access, and read-only access to the active workspace and loaded packages. State changes use brokered APIs. Commands requested through the broker still pass through the session sandbox policy.

## Tests

`micro-testkit` provides a scripted provider and deterministic tools for agent-loop tests. CLI tests run the built binary against scratch configuration and workspaces. Terminal behavior is tested under a pseudo-terminal and, when necessary, by replaying escape sequences into a screen grid.

See [Testing extensions](extension-testing.md) for the extension-specific harnesses.
