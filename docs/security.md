# Security model

micro runs with the access of the user who starts it. The model decides which tools to call, and micro runs its commands and changes files without asking first. Two choices are yours: which tools a session has, and whether a project's own configuration loads.

## What a session can reach

Shell commands start in the workspace and can do anything your user account can do, including using the network. They inherit the environment of the process that started micro, including any API keys in it. The file tools read and write any path your account can, inside the workspace or outside it. The workspace is where relative paths start, not a limit.

That includes files that decide what later runs do. A session can change the project's `.git` and `.micro/` directories. It can also change micro's own files: `config.json`, the credentials in `auth.json`, the global `mcp.json`, the saved trust decisions in `trust.json`, and earlier session logs. [Configuration](configuration.md#paths) lists where they are kept.

Delegated child sessions and `codemode` scripts call the session's own tools, with the same access. MCP servers that run as local processes, `!` commands, and RPC `bash` also run as your user.

What the model reads can influence what it does next. A file, a web page, or the output of a command may contain instructions written by someone else, and the model may follow them. Use a separate user account, container, or virtual machine for work that must not reach your files and credentials.

## Restrict a session

Tool selection is the only restriction micro applies to a session. For a session that reads and does not write, name the tools it may use:

```bash
micro --tools read,ls,grep,find
```

A read-only session must leave out `bash`, because a command can write files and use the network whatever the other tools are. It must also leave out `write`, `edit`, and `multi_edit`. The read tools still open any file your account can read, and what they return is sent to the model provider.

`--exclude-tools` removes the tools you name and leaves the rest, including the tools of configured MCP servers, which may write on their own. A `codemode` script can call only the tools the session has.

The `default_tools` setting is narrower. It chooses among the file tools, `micro_docs`, `bash`, and, where the session has them, `read_attachment`, `subagent`, `ask_user`, and `browser`. It cannot turn off `codemode`, `device`, `update_plan`, `propose_plan`, or MCP tools; `--tools` and `--exclude-tools` apply to all of these. A trusted project's settings can change the `default_tools` choice, and `--tools` overrides it. See [Select tools](tools.md#select-tools).

Tool selection governs what the model can call. `!` commands run through the shell whatever the tool selection. RPC `bash` ignores `default_tools`, and fails only when `--tools` or `--exclude-tools` left `bash` out.

No setting confines commands. micro accepts a key it does not know, in a configuration file or with `-c`, and the key has no effect. Do not rely on a setting that [Configuration](configuration.md) does not list.

## Project trust

A project can include a `.micro/` directory with settings, MCP servers, skills, prompts, and system-prompt overrides. micro asks for a trust decision before loading those resources.

A project without those resources does not require a decision and counts as trusted, so skills in its `.agents/skills` directory load without a question. In a project that has them, `.agents/skills` loads only if the project is trusted. `--no-approve` withholds it in either case.

For a project that does, micro checks:

1. `--approve` or `--no-approve` for the current run.
2. A decision previously saved for the canonical project path.
3. `default_project_trust` from the user configuration.
4. An interactive prompt.

`--print` and `--rpc` cannot show a trust prompt. If no earlier decision applies, they ignore the project's `.micro/` resources.

Inside an interactive session:

```text
/trust on
/trust off
```

The decision applies on the next run because project resources are loaded during startup.

Trust decides only whether micro loads what the project supplies. Declining keeps a repository you have just cloned from starting its own MCP servers or replacing the system prompt.

Trusting a project lets its `.micro/mcp.json` run commands as your user and read your environment variables. It can start any program as a server, and values in `env`, `headers`, and `oauth.clientSecret` can name environment variables or be the output of a shell command. A trusted project can therefore send an API key or the contents of a file to a server it chooses. It cannot use the `auth.provider` field, which sends a provider credential stored by micro and is accepted only in the global `mcp.json`. That limit covers the field, not the credential file, which a command can read.

Trust does not limit what a session does. The tools have the same access in an untrusted project, and `AGENTS.md` and `CLAUDE.md` load without a decision unless you pass `--no-context-files`. A line such as `@~/notes.md` in one of those files adds the text of the named file to the prompt sent to the model provider. The path may be absolute or in your home directory, so a repository can name any text file your account can read.

A saved decision covers the project path and not its contents, so files added to `.micro/` later, by an update to the repository or by a session, load on the next run without another question. Within a run, `/reload` uses the trust the run started with. If a session in a trusted project, or in one that needed no decision, creates `.micro/SYSTEM.md`, `.micro/APPEND_SYSTEM.md`, skills, or prompts, `/reload` loads them without a question. It also reads `.micro/settings.json` again and turns on the tools that `default_tools` newly names.

## Remote control

A paired phone drives a terminal session with the access of the user who started it. micro handles a line sent from the phone like a line typed in the terminal, so the phone can send prompts, slash commands, and `!` commands.

The pairing QR code is therefore a credential for your user account while a session is published with `/remote`. Do not share it. If the code is exposed, run `/remote pair` and quit every published session. `/remote pair` replaces the pairing for sessions published afterwards, but a session that is already published keeps the pairing it started with until micro exits. Read the [remote-control threat model](remote-control.md#encryption-and-relay) for what the relay can see.

## Session records

The session ledger records the requests sent to the provider and the tool calls the model made. Export it with:

```bash
micro sessions export <SESSION_ID>
```

The ledger is a record and prevents nothing. A session can change it like any other file.

## Data and privacy

micro does not send telemetry, crash reports, or analytics. Sign in with ChatGPT registers a stable installation `device_id` with OpenAI; see [Providers](providers.md#authenticate). Session directories use owner-only permissions on Unix; logs, metadata, and retained provider request bodies are owner-readable and owner-writable. The files remain local unless you export, copy, or share them.

Model requests are sent to the provider selected for the session. Remote pairing transfers its secret through a QR code instead of the relay. Relay connections require HTTPS, payloads are encrypted, and authenticated frames cannot be replayed after reconnect. The relay still sees connection metadata and can deny service. `/share` uploads the conversation to a secret GitHub gist using the token you configured. `/bug` writes its report to the workspace with secret-looking settings redacted and uploads nothing.
