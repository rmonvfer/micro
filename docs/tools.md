# Tools and integrations

micro gives the model a small built-in tool set. Extensions and MCP servers may add more tools to the same session.

## Built-in tools

| Tool                     | Purpose                                               |
| ------------------------ | ----------------------------------------------------- |
| `read`                   | Read a file or range of lines.                        |
| `write`                  | Create or replace a file.                             |
| `edit`                   | Replace one exact text region.                        |
| `multi_edit`             | Apply several edits to one file.                      |
| `ls`                     | List a directory.                                     |
| `grep`                   | Search file contents.                                 |
| `find`                   | Find paths by name or pattern.                        |
| `micro_docs`             | Read or search documentation embedded in the binary. |
| `bash`                   | Run a shell command.                                  |
| `codemode`               | Run JavaScript that calls the other tools. Offered unless the tool selection narrows or withholds it; see [Codemode](codemode.md). |

The file tools resolve paths against the workspace selected by `-C` or the current directory. They reject absolute paths, lexical `..` traversal, and paths whose existing components resolve outside the workspace.

Reading a PNG, JPEG, GIF, WebP, or BMP hands the picture to the model rather than the bytes, and draws it in the transcript on the terminals that can show one. That is how the agent puts an image in front of you: it reads it.

`bash` runs under the selected [command sandbox](sandbox.md). Under the default policy, commands may read outside the workspace but may only write inside it. Protected paths remain read-only for built-in file tools and macOS shell commands; Linux shell commands enforce the workspace boundary but not protected descendants.

Interactive sessions may also expose `request_sandbox_access`. After a denial, the model can ask for network access or temporary-directory writes for one exact command or the rest of the session. Noninteractive modes do not provide this tool because they cannot show its approval dialog.

## Host and mode-specific tools

Depending on the active frontend and session configuration, the runtime may also wire these built-in host tools:

| Tool              | Purpose                                                               | Precondition |
| ----------------- | --------------------------------------------------------------------- | ------------ |
| `subagent`        | Delegate a bounded task to a child agent session.                     | Enabled when child agents are allowed and the session is persistent (not `--no-session`). |
| `browser`         | Inspect and interact with an embedded or attached browser session.    | Enabled when the active frontend supplies a browser channel (such as `micro app`). |
| `device`          | Inspect and drive connected iOS simulators or Android devices.        | Enabled when the active frontend provides device access alongside task checklists. |
| `ask_user`        | Ask the user structured questions and return their selections.        | Enabled in interactive frontends that provide a questionnaire UI. |
| `update_plan`     | Maintain a structured step-by-step task checklist for the session.    | Enabled when the active frontend supports task checklists. |
| `propose_plan`    | Present an implementation plan for user review before execution.      | Enabled when the active frontend supports task checklists. |
| `read_attachment` | Read files or images attached to a desktop session.                   | Enabled on macOS in `gui` and `harness` modes. |

Tool output longer than 30,000 characters is truncated in the middle before it is returned to the model. When `bash` output is truncated, its full output is saved to a private `micro-bash-*.log` file in the temporary directory and the result ends with `[Output truncated. Full output: <path>]`, so the model can read or search the omitted part.

## Select tools

Use an allowlist:

```bash
micro --tools read,grep,find
```

Or remove tools from the normal set:

```bash
micro --exclude-tools write,edit,multi_edit,bash
```

Names are matched exactly. The allowlist is applied first; the denylist then removes names from the result.

The `default_tools` setting chooses the built-in tools a session starts with, in `config.json` or in a trusted project's `.micro/settings.json`. Plain names replace the full built-in set; `+name` adds a tool and `-name` removes one. A project list made only of `+name` and `-name` entries applies on top of the user's list, while a project list with plain names replaces it. An empty list turns every built-in tool off. Extension and MCP tools are not affected.

```json
{ "default_tools": ["-bash", "-write"] }
```

`/reload` turns on tools newly added to `default_tools`. Tools removed from it stay on, and a tool turned off during the session stays off unless it is newly added. `--tools` overrides the setting, also on reload, and tools removed with `--exclude-tools` cannot be turned on.

Inside an interactive session, `/tools` may be provided by an extension, but the built-in command-line flags remain the startup control.

## Tool failures

A failed tool call is returned to the model as an error result. It does not end the agent loop by itself.

Sandbox refusals include the active policy and are also written to the session ledger. Unknown tool names and malformed arguments use the same error-result path, so the model can correct the call on a later turn.

Tool calls from a response cut off by the provider's output-token limit are not executed.

## MCP servers

Configured MCP servers add tools named:

```text
mcp__<server>__<tool>
```

Servers are configured in `mcp.json`:

```json
{
  "mcpServers": {
    "notes": { "command": "/usr/local/bin/notes-mcp", "args": ["--stdio"] },
    "docs": { "url": "https://example.com/mcp" }
  }
}
```

A server that fails to connect is reported and skipped. Other tools remain available. Server processes are configured programs and do not run inside the command sandbox.

See [MCP servers](mcp.md) for HTTP servers, OAuth sign-in, exposure, and `micro mcp`.

## Deferred tool search

Large tool sets increase every provider request because their schemas are included in the prompt.

When the number of extension tools exceeds `tool_search_threshold`, micro leaves their definitions out and adds `tool_search`. The model searches by name or description, receives matching definitions, and then calls the selected tool normally.

The default threshold is `15`. Set it to `0` to declare every extension tool on every request.

Built-in tools are never deferred. MCP tools follow their server's `exposure` rather than the threshold: `direct` tools are always declared, and the tools of servers with `codemode` (the default) or `deferred` exposure never are. Those servers connect in the background, and `tool_search` waits for them before answering.

## Extension tools

Extensions register tools through the host API. They are filtered by the same `--tools` and `--exclude-tools` options as built-ins and MCP tools, and an extension tool's `exposure` decides whether it is declared, searched for, or only called from other tools.

An extension needs the `tools` capability to register one. See [Extensions](extensions.md).

A call to a tool without its own renderer, MCP tools included, is titled by its arguments. Collapsed, they follow the tool name as `key=value` pairs cut to 100 characters; expanded with `ctrl+o`, each argument gets its own `key: value` line, with strings written as they are.

## Mermaid diagrams

The terminal recognizes Mermaid code blocks in model responses and renders supported diagrams as Unicode art. Unsupported or invalid diagrams fall back to a framed source view.

The renderer supports flowcharts, state, class, entity-relationship, sequence, pie, mind map, timeline, journey, architecture, block, git graph, Kanban, packet, radar, Sankey, treemap, XY, Gantt, quadrant, and requirement diagrams.
