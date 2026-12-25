# Core cleanup design

## Intent

micro is one harness that runs any model with the same tools, sessions and UI. Its next feature is role-based delegation: a main agent on one model hands exploration, review or design checks to helpers on other models. That work needs a smaller codebase. This cleanup removes four features that are not part of that core, so the delegation work starts from a clean base.

The owner uses micro personally and finds the command sandbox and its prompts an obstacle, not a benefit.

## Goals

- Remove the command sandbox, the compare view, extensions and plugins (including all pi compatibility), and local models.
- Leave every remaining feature working: the workspace builds, and the checks in `CONTRIBUTING.md` pass after each stage.
- Leave no dead code, unused dependencies, config keys, CLI flags, commands or documentation for the removed features.

## Non-goals

- Role-based delegation. It gets its own design.
- A replacement permission system. After this cleanup every tool call is allowed. A small shared allow/ask/deny rule list may come with the delegation design.
- Removing anything not listed under "What is removed". The TUI, CLI, desktop app, MCP, codemode, skills, prompt templates, device panels, browser panel, phone remote, automations, sessions, ledger, `bill` and `why-miss` all stay.
- Renaming or restructuring the crates that remain.

## Anti-goals

- A cleanup that removes a kept feature because it shared code with a removed one. Shared code is kept and simplified.
- Stubs, feature flags or compatibility shims left where a feature was.
- Session logs written before the cleanup that fail to open after it.

## What is removed

### Command sandbox

The `micro-sandbox` crate, Seatbelt and Landlock wrapping, sandbox policies, the `--sandbox` flag, the `sandbox` config key and project setting, `micro sandbox try`, the `request_sandbox_access` tool, and the approval prompts that exist only to answer it in the TUI and the desktop app.

After removal, `bash` and RPC `bash` run commands directly with the user's own access, including the network. The built-in file tools no longer treat `.git` and `.micro` as read-only.

### Compare view

Parallel attempts in the desktop app: sending one prompt to several threads in separate worktrees and the page that compares them. Worktrees themselves stay.

### Extensions, plugins and pi compatibility

The `micro-extensions` and `micro-plugin` crates, the Bun host process and its TypeScript runtime, the capability broker, plugin manifests, storage, fetch and auth, the `extensions` config key, extension and plugin commands, the plugin settings page and plugin surfaces in the desktop app, extension UI in the TUI, `examples/`, and the extension compatibility test suites.

These depend on extensions and go with them: virtual models, providers and tools registered by extensions, MCP servers supplied by extensions, and the harness SDK methods that only plugins call.

pi compatibility is removed entirely: `pi.extensions` package entries, the `@earendil-works/pi-*` and `@mariozechner/*` import shims, and pi-named events. Behavior that merely resembles pi, such as `/fork` or prompt recall with the arrow keys, is ordinary micro behavior and stays.

Bun is no longer needed to build, test or run micro.

### Local models

The llama.cpp router, `micro llama`, the `llama_cpp` provider module, its catalog entries and its settings UI.

## Decisions

These were made by the owner:

- Remove the sandbox outright, with no replacement in this cleanup.
- Remove extensions, plugins and pi compatibility altogether.
- Remove local models and the compare view.
- Keep the TUI.
- Remove the desktop app's Access setting (`ReadOnly`, `AskForApproval`, `Full`) from the composer, thread defaults and automations. Every thread and automation runs with full access, and stored values are ignored.
- Remove `micro install`, `remove` and `list` and package discovery. Skills and prompts load only from the user and project directories, and themes from the user directory.

These are the designer's calls and may be overridden:

- **Project trust stays.** It still decides whether a project's `.micro/` settings, MCP servers, skills and prompts load. Its extension-related parts go.
- **Old session logs stay readable.** Ledger records for removed features, such as `sandbox_decision` and `extension_crossing`, are still accepted when reading a log and are shown or skipped without error. New sessions never write them.
- **Sessions that selected a removed model** (a virtual model or a local model) open on the default model with the notice `/resume` already gives: `Could not restore model <id>. Using <default>.` This applies at launch and in the desktop app, not only in `/resume`.
- **Config files that still contain removed keys** load without error; the keys are ignored. A `models.json` entry that names a removed `api` value (`llama-cpp-classify`, `virtual`) is a user-written value, not a key, and fails with the existing unknown-value error.
- **The agent loop's `Hooks` trait goes.** Extensions are its only implementor. A later permission design adds the seam it needs.
- **Themes load from the user directory, as they do today.** Project themes are not loaded by the code; documentation that says otherwise is corrected.
- **`ClassifyOptions.temperature` goes.** Only llama.cpp reads it.
- **Documentation is updated in the same stage as the code.** Pages for removed features are deleted and removed from `docs/SUMMARY.md`; mentions elsewhere are rewritten. `book.toml`, `README.md`, `CONTRIBUTING.md`, `SECURITY.md` and `docs/security.md` describe micro without a sandbox.
- **`CHANGELOG.md` gets one entry per removed feature.** Earlier entries are history and stay as written.
- **File tools follow the same rule as `bash`.** The in-process checks that keep `read`, `write` and `edit` inside the workspace are part of the sandbox and go with it, including the symlink checks. The tools accept any path the user can access.
- **pi compatibility covers the extension system only.** The theme schema that the TUI reads through `micro_theme::Theme::from_json` is micro's own format, so the desktop app keeps reading it; only the names that call it a pi format change. JSON that merely has the same shape as pi's, such as model listings, image or classifier results and the event JSON sent to a paired phone, is micro's own format and stays byte for byte. Sign-in originator strings stay, because changing them risks breaking sign-in.
- **Threads created as parallel attempts** become ordinary worktree threads.
- **Local models means llama.cpp only.** Classifier models and providers with a custom `base_url`, such as Ollama, stay.

These follow from the code as it is:

- `LedgerEvent` has an `Unknown` catch-all, so the variants for removed features are deleted. The `extension` and `sandbox` event-source names stay parseable, because an unknown source is a hard error when reading a log.
- Unknown config keys already load into `extra` without error.
- The QuickJS sandbox inside codemode is unrelated to the command sandbox and stays.

## Approaches

**Staged removal, one feature per stage (chosen).** Each stage removes one feature across every crate, its tests and its docs, and ends with the full checks passing. Order: compare view, local models, extensions and plugins, sandbox. The small ones come first to prove the routine. The sandbox comes last because extensions use it, so removing extensions first shrinks the sandbox work. A failure points at one feature, and the work can stop after any stage with a working tree.

**Single pass.** Delete all four at once and fix the build once. It touches each file only once, but the four features overlap in about twenty crates, so a broken test could come from any of them, and nothing is usable until everything is done.

**Fresh workspace.** Start a new workspace and copy in only the core crates. It gives the cleanest result, but the kept crates reference the removed ones in dozens of places, so the same edits are needed anyway, and the history of every file is lost.

## Constraints

- Follow `CONTRIBUTING.md`: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo doc --workspace --no-deps`, and the `micro-app` checks with `--features dev-control`.
- Three `remote::tests` pairing tests call a live relay and may fail for reasons unrelated to this work. Two tests are known to be flaky under load: `a_long_conversation_redraws_only_what_changed` in `micro-tui` and `an_extension_can_keep_state_the_model_never_sees` in `micro-cli`; the second is removed with extensions.
- Record which tests fail before the first stage, so later failures can be told apart from existing ones.
- Code and comments describe the code as it is. No comment mentions a removed feature or the removal.
- `micro-sandbox` is the only Apache-2.0 code in the workspace. Once it is gone, the license notes in `README.md` that mention it go too.

## Left to the builder

- The order of edits inside a stage.
- Whether a type that served both a kept and a removed feature is simplified in place or replaced by a smaller one.
- How the desktop app and the TUI fill the space where removed settings, menus and surfaces were.
- Which now-unused dependencies, assets, scripts and CI steps to delete; anything used only by a removed feature goes.
