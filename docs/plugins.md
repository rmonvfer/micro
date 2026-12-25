# Unified TUI & GUI Plugins

Plugins in `micro` run on a shared TypeScript/TSX runtime powered by Bun and expose a single capability-gated API (`micro`) across both the terminal (`tui`) and the native desktop app (`gui`).

## Package Manifest (`package.json`)

A plugin package declares its entrypoints, capabilities, auth providers, settings, skills, and GUI contributions under the `"micro"` key in `package.json`:

```json
{
  "name": "github-issues",
  "version": "0.1.0",
  "micro": {
    "capabilities": ["network:api.github.com", "auth:github", "storage", "harness_read", "harness_control", "gui"],
    "tui": "./src/agent.ts",
    "gui": ["./src/agent.ts", "./src/gui.tsx"],
    "skills": ["./skills"],
    "authProviders": {
      "github": {
        "name": "GitHub",
        "methods": [
          { "type": "api_key", "label": "Personal Access Token", "env": ["GITHUB_TOKEN", "GH_TOKEN"] }
        ]
      }
    },
    "settings": [{ "key": "defaultRepo", "label": "Default repository", "type": "string", "default": "" }],
    "contributes": {
      "pages": [{ "id": "issues", "title": "GitHub Issues", "icon": "circle-dot", "footer": true }],
      "surfaces": [{ "id": "issue-context", "title": "Linked Issue", "icon": "circle-dot", "launcher": true }]
    }
  }
}
```

Single-file extensions can also export `export const surfaces = ["tui", "gui"]` (or `"tui"` / `"gui"`) to opt into or out of a mode.

## Host Topology

- **Global Bun Host**: runs globally installed plugins once across all open workspaces and threads.
- **Per-Project Bun Host**: runs trusted project-local plugins (`.micro/`) inside the project's sandbox.
- Rust routes session-scoped tool calls and events by `sessionId` while keeping app-level GUI views responsive even when no thread is active.

## Capabilities & Sandboxing

- `harness_read`: inspect projects, threads, transcripts, git metadata, and entity links.
- `harness_control`: create threads, send prompts, stop runs, and navigate pages/surfaces/threads.
- `storage`: per-plugin KV and SQLite persistence via `micro.storage.kv` and `micro.storage.sql`.
- `gui`: register native GPUI views (`micro.gui.registerPage`, `registerSurface`, `registerThreadDetails`, `registerToolRenderer`, `registerMentionProvider`).
- `network:<domain>`: host-brokered HTTP via `micro.fetch(url, init)` with SSRF/redirect validation and automatic credential safety.
- `auth:<provider>`: declarative OAuth Device Code, OAuth PKCE, and API key flows managed by `micro auth` and Settings -> Integrations (`micro.auth`).

## Native GUI (`@micro/ui` & `@micro/sdk`)

GUI views are written in zero-build TSX using `@micro/ui` components (`Page`, `PageHeader`, `Split`, `SearchInput`, `FilterMenu`, `VirtualList`, `ListRow`, `Markdown`, `MarkdownComposer`, `Button`, `Badge`, `Alert`, `EmptyState`, `Skeleton`, `Spinner`, etc.). The `@micro/ui` reconciler sends retained-tree JSON patches over IPC to `micro-app`, which renders native GPUI elements without HTML or WebViews.

See [`examples/plugins/github-issues/`](https://github.com/rmonvfer/micro/tree/main/examples/plugins/github-issues) for a complete working example.
