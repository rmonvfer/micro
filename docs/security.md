# Security model

micro has separate controls for project-provided configuration and for commands. They apply at different points in startup and execution.

## Project trust

A project can include a `.micro/` directory with settings, MCP servers, skills, prompts, and system-prompt overrides. micro asks for a trust decision before loading those resources.

A project without `.micro/` does not require a decision.

For a project that does, micro checks:

1. `--approve` or `--no-approve` for the current run.
2. A decision previously saved for the canonical project path.
3. `default_project_trust` from the user configuration.
4. An interactive prompt.

`--print` and `--rpc` cannot show an approval prompt. If no earlier decision applies, they ignore the project's `.micro/` resources.

Inside an interactive session:

```text
/trust on
/trust off
```

The decision applies on the next run because project resources are loaded during startup.

Trust does not disable the command sandbox. It only decides whether micro loads resources supplied by the project.

## Command confinement

The default command policy is `workspace-write`:

- shell commands may read outside the workspace but may write only inside it;
- built-in file tools keep `.git`, `.micro`, and micro's own data directories read-only; macOS shell commands inherit the same protection, while Linux shell commands are confined to the workspace boundary;
- network access is blocked;
- built-in file tools reject absolute paths, lexical traversal, and symlinks that resolve outside the workspace;

Configured MCP servers remain outside the command sandbox.

Select another policy for one run:

```bash
micro --sandbox read-only
micro --sandbox full
```

`full` removes command confinement. [Command sandbox](sandbox.md) documents platform support, custom writable roots, diagnostics, and known gaps.

## What the sandbox does not cover

The command sandbox does not wrap:

- MCP server processes configured in `mcp.json`;
- commands entered manually with `!` in the terminal;
- micro's own provider network requests.

Those processes and actions run with the permissions of the user who started micro.

A project's `.micro/mcp.json` cannot send a provider credential to a server with `auth.provider`; only the global `mcp.json` can.

## Recorded decisions

Sandbox refusals are recorded in the session ledger. Export it with:

```bash
micro sessions export <SESSION_ID>
```

The ledger is an audit record, not a prevention mechanism. The sandbox makes the decision; the ledger preserves what it decided.

## Data and privacy

micro does not send telemetry, crash reports, or analytics. Sign in with ChatGPT registers a stable installation `device_id` with OpenAI; see [Providers](providers.md#authenticate). Session directories use owner-only permissions on Unix; logs, metadata, and retained provider request bodies are owner-readable and owner-writable. The files remain local unless you export, copy, or share them.

Model requests are sent to the provider selected for the session. Remote pairing transfers its secret through a QR code instead of the relay. Relay connections require HTTPS, payloads are encrypted, and authenticated frames cannot be replayed after reconnect. The relay still sees connection metadata and can deny service. Read the [remote-control threat model](remote-control.md#encryption-and-relay). `/share` uploads the conversation to a secret GitHub gist using the token you configured. `/bug` writes its report to the workspace with secret-looking settings redacted and uploads nothing.
