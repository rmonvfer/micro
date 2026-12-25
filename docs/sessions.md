# Sessions

micro saves each conversation as it runs. A session can be resumed, branched, exported, inspected, or deleted without a server-side account.

## List and resume sessions

List sessions for the current workspace:

```bash
micro sessions list
```

Include sessions from other workspaces:

```bash
micro sessions list --all
```

Resume a session:

```bash
micro --resume <SESSION_ID>
micro -r
micro --continue
```

`--continue` selects the latest session for the current workspace, and `-r` without an id opens the session selector.

When the saved model belongs to a provider micro can no longer reach, the session opens on the default model and says `Could not restore model <id>. Using <default>.` A model named for the run with `--model`, `-c model=` or `MICRO_MODEL` is an error instead.

A session file is written when the first message is sent, so leaving micro before saying anything leaves nothing behind.

Scripts can pin a session to an id of their choosing. `--session-id` resumes this workspace's session with that exact id, or starts one under it when none exists; an id that belongs to another workspace is refused.

```bash
micro -p --session-id nightly-review "Summarize today's changes"
```

Inside the interface, use `/resume`, `/tree`, `/fork`, and `/clone` to navigate or branch a conversation.

## The session selector

`/resume` lists the sessions started in this folder, most recently active first, with each fork threaded under the session it came from and its message count and age on the right. Typing searches the list: words match loosely, `"a phrase"` must appear as written, and `re:<pattern>` is a regular expression. Tab switches between this folder and every folder, ctrl+s cycles the order between threaded, recent, and best match, ctrl+n shows only named sessions, ctrl+p shows each session's id, ctrl+r renames the highlighted session, and ctrl+d deletes it once confirmed. The open session cannot be deleted.

Resuming a session brings back the model it was held with, when that model can still be used.

## Forking and cloning

`/fork` lists the prompts of the conversation. Choosing one starts a new session holding everything before that prompt and puts the prompt back in the editor, so it can be changed and sent again. The new session keeps the summary of any compacted stretch, and the session selector shows it under the one it came from. `/clone` copies the whole conversation into a new session instead.

## Naming sessions

`--name` (or `-n`) gives the session its display name from the start, in the interface, `--print`, and `--rpc` alike. `/name` renames it later.

```bash
micro -n "Release prep"
```

## Inspect a session

```bash
micro sessions show <SESSION_ID>
micro sessions show <SESSION_ID> --turn 4
```

To see the provider request for one turn:

```bash
micro sessions show <SESSION_ID> --turn 4 --raw
```

Sessions enqueue the exact serialized provider body for storage in a content-addressed blob. Before `--raw` prints a retained body, micro checks it against the request hash recorded when the request was sent. A process crash can lose records that were still queued for disk.

For a session without a retained body, micro rebuilds the request from the recorded context. It prints that reconstruction only when its hash matches. A mismatch is an error.

Export the underlying JSONL file with:

```bash
micro sessions export <SESSION_ID>
```

See [Ledger format](ledger.md) for the event schema.

## Export, import, and share

Inside an interactive session, `/export [path]` writes a readable Markdown transcript. `/import <path>` imports a session JSONL file and switches to it.

`/share` uploads a transcript as a secret GitHub gist. It reads `GITHUB_TOKEN`, then `GH_TOKEN`; the token needs the `gist` scope. A secret gist is unlisted, not access-controlled, so anyone with the URL can read it.

These commands are explicit. micro does not upload sessions automatically.

## Report a bug

`/bug [description]` writes a bug report to `micro-bug-report-<id>.zip` in the workspace and prints its path. It first asks whether to include the session transcript; the choice is also available directly as `/bug --transcript` or `/bug --no-transcript`, followed by the description.

The report holds micro's version, the platform and terminal, the model and thinking level, the tools offered, loaded extensions and the ones that failed to load, and the failed replies and request attempts this session recorded, without conversation content. Global and project settings are included with secret-looking values replaced by `<redacted>` (keys such as `api_key`, `token`, `secret`, `password` or `authorization`, plus credentials in URLs) and the installation's `device_id` removed. Paths under the home directory are written with `~`. A transcript, when included, is the raw session log, so review it before sharing.

micro uploads nothing. Attach the archive to an issue at `https://github.com/rmonvfer/micro/issues/new`; `/bug --open-issue` opens that page in the browser.

## Billing

Select a session or one turn explicitly:

```bash
micro bill <SESSION_ID>
micro bill <SESSION_ID> --diff 4
```

The turn total is calculated from provider-reported token usage and the pricing snapshot recorded with the request. Older sessions without a snapshot use the current model catalog. The split between prompt sources is an estimate based on the number of bytes each source contributed. The estimated lines are adjusted to add up to the turn total.

Billing counts provider turns and compaction usage recorded under the session ID. The session total includes all branches; the current-branch subtotal includes only requests and compactions whose recorded path is an ancestor of the current head.

Output cost is attributed to the model. Compaction requests appear separately.

If the catalog sets a model price to zero, the report identifies it as a zero-priced model. If the catalog has no price, the report says the cost is unknown rather than calling it free.

The interactive `/bill` command reads the same records for the active session. Select a turn and press Enter to open its prompt-source and provider-usage breakdown. The terminal footer shows the running total.

## Budgets

Set a session budget in US dollars:

```bash
micro --budget 5
```

The budget applies to the complete session, including earlier runs resumed under the same ID. The provider reports usage after a request finishes, so micro enforces the limit at turn boundaries. A turn may take the total past the limit; no further turn starts after that.

Set a default with the `budget` key in `config.json`. A value of `0` disables the limit.

## Prompt-cache misses

Inspect local evidence for why a turn did not reuse its parent turn's cached prompt:

```bash
micro why-miss <SESSION_ID> 4
```

If the recorded prefix hash changed, micro identifies the changed prompt span and shows a line diff when the source content is available. It also reports a nearby local event, such as a reload, tool-list update, or extension hook.

If the prefix did not change, the report checks conversation-side changes such as compaction or branching. It cannot observe provider eviction, cache lifetime, eligibility, or the provider's cache-read decision, so its output is diagnostic rather than proof of the provider-side cause.

`/why-miss 4` runs the same analysis inside an interactive session. Without a turn, `/why-miss` selects the latest completed turn on the current branch whose prefix differs from its parent.

## Delete a session

```bash
micro sessions delete <SESSION_ID>
```

This removes the content-addressed blob directory and metadata before removing the log. Cleanup errors are reported, and the log remains available so deletion can be retried.

Run with `--no-session` to keep the transcript and ledger in memory. Use `--session-dir <directory>` to store and find sessions in a specific directory. Both options also work with `micro app`. Use `/export conversation.html` or `/export conversation.jsonl` in the terminal or desktop interface to export the current conversation.

## Storage

Sessions are stored below micro's data directory:

```text
sessions/<id>.jsonl
sessions/<id>.meta.json
sessions/<id>.blobs/
```

The exact base path depends on `MICRO_DIR`, an existing `~/.micro`, or the XDG data directory. See [Configuration](configuration.md).

Session logs, metadata, and retained provider bodies are plaintext. On Unix, session directories use mode `0700` and files use mode `0600`.
