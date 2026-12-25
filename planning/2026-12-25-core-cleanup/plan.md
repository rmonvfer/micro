# Core Cleanup Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove the compare view, local models, the extension and plugin system, and the command sandbox from micro, leaving every other feature working.

**Architecture:** One feature per stage, in the order compare view, local models, extensions, sandbox. Each task removes code leaf-first, lets the compiler name what is left, and ends with the full checks passing and one commit. Kept features that lean on removed code are moved or made tolerant before the removal that would break them.

**Tech Stack:** Rust workspace (30 crates), GPUI desktop app, ratatui TUI, clap CLI.

**Spec:** `planning/2026-12-25-core-cleanup/design.md`

**Maps:** `planning/2026-12-25-core-cleanup/maps/` holds one file inventory per feature, with files, symbols and line numbers. Each task names the map sections it uses. The maps were made by reading, not compiling, and line numbers shift as tasks land: treat a map as the list of what to look for, and the compiler and the grep gates as the truth.

## Global Constraints

- Work on the branch created in Task 0. Never commit to `main`. Never push.
- Never use `git checkout`, `git restore` or `git reset` to undo file contents. Fix a mistake with an edit.
- The checks, called **CHECKS** below, are all of:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `cargo doc --workspace --no-deps`
  - `cargo check -p micro-app --all-targets --features dev-control`
  - `cargo clippy -p micro-app --all-targets --features dev-control -- -D warnings`
  - `cargo test -p micro-app --features dev-control`
- A task passes CHECKS when every failure is listed in `planning/2026-12-25-core-cleanup/baseline.md` from Task 0. A new failure is the task's to fix.
- Never apply `cargo fix`, `cargo clippy --fix` or any other automatic fix. `cargo fmt` on files the task touched is allowed.
- No stubs, feature flags or compatibility shims where a feature was. No dead code, unused dependency, config key, CLI flag or command left behind.
- Code and comments describe the code as it is. No comment mentions a removed feature, the removal, or "pi".
- Never remove a comment unless it is false after the change. Imports stay at the top of the file.
- Remove only what the spec lists. The TUI, CLI, desktop app, MCP, codemode, skills, prompt templates, device panels, browser panel, phone remote, automations, sessions, ledger, `bill`, `why-miss`, worktrees and project trust stay and must keep working.
- Documentation changes land in the same task as the code. Pages for removed features are deleted and removed from `docs/SUMMARY.md`. Earlier `CHANGELOG.md` entries stay as written; each stage adds one entry under the unreleased heading.
- `crates/micro-tools/src/docs.rs` embeds some `docs/*.md` pages with `include_str!`. Deleting such a page without editing `docs.rs` breaks the build.
- Do not run or restart any development server or the desktop app.

## Review Focus

- **Old desktop state.** A `state.json` holding a plugin tab, an `attempt` field or an `access` field loads with every thread and tab that is still valid. Pinned by tests in Tasks 1, 3 and 7.
- **Old session logs.** A log holding `sandbox_decision` and `extension_crossing` lines, and events whose source is `sandbox`, `extension` or `extension:name`, opens and shows its conversation. Pinned by tests in Tasks 5 and 8.
- **A session saved on a removed model.** It opens on the default model with `Could not restore model <id>. Using <default>.` at launch and in the desktop app. Pinned by a test in Task 3.
- **Paths outside the workspace.** `~/x`, an absolute path outside the root and a symlink that leaves the root all work in `read`, `write`, `edit`, `multi_edit`, `ls`, `grep` and `find`; an empty path is still an error. Pinned by tests in Task 6.
- **Old user files.** A `config.json` with `sandbox` and `extensions` keys loads; a user keymap that names a removed action loads with its other bindings intact. Pinned by tests in Tasks 5, 7 and 8.

---

### Task 0: Baseline

**Model:** the session itself, not a subagent.

**Files:**
- Create: `planning/2026-12-25-core-cleanup/baseline.md`

- [ ] **Step 1: Create the branch.** Ask the app for a branch name with its branch tool and switch to it with `git switch -c <name>`. The working tree comes along unchanged.
- [ ] **Step 2: Look before committing.** Run `git status --short` and read the list of untracked paths. Anything that looks like a secret, a build output or a temporary directory (`.tmp/`, `target/`, `book/`) is not staged; add it to `.gitignore` only if it is not already ignored.
- [ ] **Step 3: Commit the tree as it is.** `git add -A` then `git commit -m "chore: record the working tree before the core cleanup"`. If a hook fails, fix what it reports; never bypass it.
- [ ] **Step 4: Run CHECKS** and write every failing command and failing test name to `baseline.md`, with one line each on the cause when it is known. Known before starting: three `remote::tests` pairing tests call a live relay, and `a_long_conversation_redraws_only_what_changed` in `micro-tui` is flaky under load.
- [ ] **Step 5: Stop if the workspace does not build.** A tree that fails `cargo check --workspace` is reported to the owner before any removal starts.
- [ ] **Step 6: Commit** `baseline.md` and this `planning/` directory: `git commit -m "docs: plan the core cleanup"`.

---

### Task 1: Remove the compare view

**Model:** sonnet. **Map:** `maps/compare-view-and-local-models.md`, sections A1 to A6.

**Files:**
- Delete: `crates/micro-app/src/compare_view.rs`
- Modify, all under `crates/micro-app/src/`: `lib.rs`, `store.rs`, `workspace.rs`, `workspace/worktrees.rs`, `workspace/render.rs`, `workspace/delegated_threads.rs`, `workspace/plugins.rs`, `workspace/surface_panel.rs`, `workspace/surface_panel/render.rs`, `workspace/surface_panel/side_chat.rs`, `workspace/thread_details_layout.rs`, `workspace/workspace_header.rs`, `sidebar/menus.rs`, `sidebar/rows.rs`, `thread_view.rs`, `thread_view/palettes.rs`, `thread_view/render.rs`, `thread_view/composer_controls.rs`, `thread_view/effort.rs`, `thread_details.rs`, `thread_details/lineage.rs`, `composer_menus.rs`
- Modify: `CHANGELOG.md`

**Interfaces:**
- Produces: `ThreadState` without an `attempt` field; `Workspace` without a `compare` field. Worktree functions `merge_worktree`, `offer_worktree_removal`, `leave_worktree`, `open_pull_request`, `discard_worktree` and `inform` keep their signatures.

- [ ] **Step 1: Write the failing test** in `store.rs`:

```rust
#[test]
fn a_thread_saved_as_an_attempt_loads_as_a_worktree_thread() {
    let saved = serde_json::json!({ /* one ThreadState as round_trips_through_json builds it,
        with a worktree, plus "attempt": {"run": "r1", "index": 1} */ });
    let thread: ThreadState = serde_json::from_value(saved).unwrap();
    assert!(thread.worktree.is_some());
}
```

Build the JSON from the fields `round_trips_through_json` already uses, so the test tracks the real shape.

- [ ] **Step 2: Run it.** `cargo test -p micro-app --features dev-control a_thread_saved_as_an_attempt` passes already if unknown fields are ignored; it must still pass after Step 3. If it fails now, the fix belongs to Step 3.
- [ ] **Step 3: Remove the feature.** Delete `compare_view.rs` and `mod compare_view`, then `Attempt` and `ThreadState.attempt`, then follow the compiler through the files above. Conditions of the form `compare.is_none()` become their true branch and `compare.is_some()` their false branch. The "related threads" list in `thread_details.rs` and `thread_details/lineage.rs` is filled only from attempts and goes entirely. A parameter that becomes constant, such as `main` in `render_model_menu` and the first argument of `available_surfaces`, is removed, not left constant.
- [ ] **Step 4: Remove its tests.** The four tests inside `compare_view.rs` go with the file; delete `threads_saved_without_an_attempt_load_as_single_threads` and the attempt lines of `round_trips_through_json`.
- [ ] **Step 5: Gate.** `rg -n -i 'compare_view|CompareView|MAX_ATTEMPTS|attempt_models|RunAttempts|"Compare attempts"|Parallel attempts' crates` prints nothing. The word "attempt" for retries stays; the map lists those places.
- [ ] **Step 6: Add the changelog entry** under the unreleased heading: `- Remove parallel attempts and the compare page from the desktop app. Threads created as attempts stay as worktree threads.`
- [ ] **Step 7: Run CHECKS.**
- [ ] **Step 8: Commit.** `git add -A && git commit -m "refactor(app): remove parallel attempts and the compare view"`

---

### Task 2: Remove local models

**Model:** sonnet. **Map:** `maps/compare-view-and-local-models.md`, sections B1 to B6.

**Files:**
- Delete: `crates/micro-provider/src/llama_cpp/`, `crates/micro-cli/src/llama.rs`, `docs/llama-cpp.md`
- Modify: `crates/micro-cli/src/lib.rs`, `crates/micro-cli/src/main.rs`, `crates/micro-cli/src/subcommands.rs`, `crates/micro-runtime/src/runtime.rs`, `crates/micro-runtime/src/runtime/context.rs`, `crates/micro-runtime/src/codemode_models.rs`, `crates/micro-runtime/src/model_registry.rs`, `crates/micro-provider/src/lib.rs`, `crates/micro-provider/src/runtime.rs`, `crates/micro-provider/src/registry.rs`, `crates/micro-provider/src/classify.rs`, `crates/micro-provider/tests/typed_models.rs`, `crates/micro-models/src/catalog.rs`, `crates/micro-models/src/wire_json.rs`, `crates/micro-commands/src/model.rs`
- Modify docs: `README.md`, `docs/README.md`, `docs/SUMMARY.md`, `docs/providers.md`, `docs/models.md`, `docs/cli-reference.md`, `docs/configuration.md`, `CHANGELOG.md`

**Interfaces:**
- Produces: `WireApi` without `LlamaCppClassify`; `classify(...)` and `ModelRuntime::classify(...)` without a `ClassifyOptions` parameter; no `Catalog::remove_provider`.

- [ ] **Step 1: Remove the CLI.** Delete `llama.rs`, `pub mod llama`, `Command::Llama`, `LlamaAction` and its dispatch arm, and the `merge_llama_cpp` call in `models()`.
- [ ] **Step 2: Remove the runtime merge.** Delete `merge_llama_cpp`, `LLAMA_CPP_LISTING_TIMEOUT`, the startup call and the re-export.
- [ ] **Step 3: Remove the provider.** Delete `llama_cpp/`, `pub mod llama_cpp`, the keyless branches in `has_credential` and `credential`, `WireApi::LlamaCppClassify` in every match, and `mod llama` inside `classify.rs` with the imports only it used.
- [ ] **Step 4: Remove `ClassifyOptions`.** Its only field read is `temperature`, and only llama.cpp reads it. Delete the type and the parameter at every caller, and the `temperature` line in `docs/models.md`.
- [ ] **Step 5: Remove `is_keyless` from `reachable`** in `micro-commands/src/model.rs` and correct its doc comment. The virtual-model clause beside it stays until Task 5.
- [ ] **Step 6: Remove its tests.** In `crates/micro-provider/tests/typed_models.rs` delete `a_llama_cpp_model_classifies_from_label_probabilities` and `the_llama_cpp_router_lists_and_loads_models`; keep the image, System One and availability tests. Keep `a_bool_question_is_sent_as_a_noul` and the Cloudflare test in `classify.rs`.
- [ ] **Step 7: Update the docs** listed in map section B4. Keep the "Add a local or compatible endpoint" section of `docs/providers.md`: custom `base_url` providers such as Ollama are a kept feature.
- [ ] **Step 8: Gate.** `rg -n -i 'llama' crates docs README.md scripts .github` prints only the `ollama`, `huggingface` and `meta-llama` icon names in `micro-app` and model ids in generated catalogs.
- [ ] **Step 9: Add the changelog entry:** `- Remove the llama.cpp router, \`micro llama\` and local model listings. Providers with a custom \`base_url\` are unchanged.`
- [ ] **Step 10: Run CHECKS.**
- [ ] **Step 11: Commit.** `git commit -m "refactor: remove llama.cpp local models"`

---

### Task 3: Move what kept features borrow from extensions

**Model:** opus. **Map:** `maps/extensions.md`, section 0 items 1 to 4, 7 and 9.

This task removes nothing a user can see. It makes the phone remote, saved desktop state, model restore and the command menu independent of `micro-extensions`, so Tasks 4 and 5 are pure removal.

**Files:**
- Create: `crates/micro-runtime/src/remote/events.rs` (or `remote_events.rs` beside `remote.rs`, matching how `remote` is laid out)
- Modify: `crates/micro-runtime/src/remote.rs`, `crates/micro-runtime/src/runtime/context.rs`, `crates/micro-runtime/src/runtime.rs`, `crates/micro-runtime/src/lib.rs`, `crates/micro-runtime/src/extensions/mod.rs`, `crates/micro-cli/src/main.rs`, `crates/micro-app/src/engine.rs`, `crates/micro-app/src/store.rs`, `crates/micro-app/src/theme.rs`, `crates/micro-app/src/theme/palettes.rs`, `crates/micro-tui/src/runtime.rs`, `crates/micro-tui/src/app/mod.rs`, `crates/micro-tui/src/menu.rs`

**Interfaces:**
- Produces, in micro-runtime's remote events module: `name_of`, `Translator`, `message_json`, `content_json`, `nested_calls_json`, `tool_result_json`, `usage_json`, `stop_reason_json`, with the signatures they have in `crates/micro-extensions/src/events.rs`.
- Produces: `remote::follow_selection(...)`, holding the half of `extensions::follow_selection` that keeps the phone `Snapshot`'s model and thinking level current.
- Produces: `command_menu` / `replace_command_menu` in place of `extension_commands` / `replace_extension_commands`; they carry skills and prompt templates.
- Produces: `theme::parse_terminal_theme` in place of `parse_pi_theme`, same signature.

- [ ] **Step 1: Write the golden test for the phone event JSON.** Before moving anything, add a test in `crates/micro-extensions/src/events.rs` that serializes one of each: an assistant message with text, thinking and a tool call; a tool result with nested calls; a usage record; each stop reason. Assert the exact JSON strings the current code produces. Run it and see it pass.
- [ ] **Step 2: Move the functions and that test** into micro-runtime's remote events module. Rename tests that say "pi" or "extension". Do not merge with `message_json` in `crates/micro-rpc/src/protocol.rs`, which has a different shape. Point `forward_events` and `remote.rs` at the new module.
- [ ] **Step 3: Run the golden test in its new home.** `cargo test -p micro-runtime remote` passes with the same strings.
- [ ] **Step 4: Split `follow_selection`.** Move the snapshot half to `remote.rs` and call it from `crates/micro-cli/src/main.rs` and `crates/micro-app/src/engine.rs`. The extension half stays where it is until Task 5.
- [ ] **Step 5: Write the failing test for saved tabs** in `crates/micro-app/src/store.rs`:

```rust
#[test]
fn a_saved_tab_of_an_unknown_kind_is_skipped_and_the_rest_load() {
    // AppState JSON with tabs [ {"kind":"terminal"...}, {"kind":"no_such_surface","id":7} ]
    // and selected_surface naming the unknown one.
    let state = load_from_str(json).expect("state loads");
    assert_eq!(state.projects[0].threads[0].panel_tabs.len(), 1);
    assert!(state.projects[0].threads[0].selected_surface.is_none());
}
```

Use the field names `store.rs` has at lines 46-47 and 118-119. Run it: it fails because one unknown entry rejects the whole file.

- [ ] **Step 6: Make tab loading tolerant.** Deserialize `panel_tabs` and `tabs` entry by entry and skip the ones that fail; a `selected_surface` or `selected` that fails becomes `None`. Run the test: it passes.
- [ ] **Step 7: Write the failing test for model restore** in `crates/micro-runtime/src/runtime.rs` tests (or the existing test module that covers `pick_model`): opening a session whose saved model is `router/auto`, a provider the catalog does not know, returns a runtime on the default model and the notice `Could not restore model router/auto. Using <default>.` Run it: it fails with the catalog lookup error.
- [ ] **Step 8: Apply the fallback at launch.** `pick_model` / `assumed_model` fall back to the default model with that notice when the saved model cannot be resolved or belongs to a provider without a usable client. The notice reaches the TUI and the desktop app through the channel `/resume` uses for the same sentence. Run the test: it passes.
- [ ] **Step 9: Rename the command menu carriers** (`extension_commands`, `command_menu`, `replace_extension_commands`) to the names in Interfaces, at every caller.
- [ ] **Step 10: Rename `parse_pi_theme` to `parse_terminal_theme`** and reword its comments and its test: it reads the theme schema of `micro_theme::Theme::from_json`, which the TUI uses.
- [ ] **Step 11: Run CHECKS.**
- [ ] **Step 12: Commit.** `git commit -m "refactor: give the remote, saved tabs and model restore their own code"`

---

### Task 4: Remove extensions and plugins from the frontends

**Model:** opus. **Map:** `maps/extensions.md`, section 2 (micro-cli, micro-tui, micro-app, micro-ui-core), sections 7 and 8.

**Files:**
- Delete: `crates/micro-app/src/plugin/`, `crates/micro-app/src/workspace/plugins.rs`, `crates/micro-app/src/settings_page/plugins.rs`, `crates/micro-app/src/services/config_io.rs`, `crates/micro-cli/tests/extension_capabilities.rs`, `crates/micro-cli/tests/extension_compatibility.rs`, `crates/micro-cli/tests/interactive_extension_compatibility.rs`, `crates/micro-cli/tests/host_pool.rs`, `examples/`
- Modify: the files the map lists for `micro-cli`, `micro-tui`, `micro-app` and `micro-ui-core`; `crates/micro-cli/tests/cli.rs`, `crates/micro-cli/tests/cache.rs`, `crates/micro-cli/tests/sandbox.rs`
- Modify: `crates/micro-app/Cargo.toml`, `crates/micro-cli/Cargo.toml`

**Interfaces:**
- Consumes: Task 3's `remote::follow_selection`, `command_menu`, tolerant tab loading.
- Produces: `SurfaceTab` and `SavedSurface` without a `Plugin` variant; `CommandSource` without `Extension`; `EngineEvent` without `ExtensionDrawing`, `PackageThemes`, `ExtensionPrompt`; `TuiOptions` without `terminal_input`, `host_asker`, `self_framed_tools`; `UiRequest` without `extension`; no `micro install`, `remove`, `list`, `-e`, `--no-extensions`.

- [ ] **Step 1: Desktop app.** Remove plugin surfaces, the Plugins settings section, the package and plugin-auth sections of Integrations (MCP servers and `errors` stay), extension drawings, and the host pool part of `shutdown_all` (draining sessions stays). In `forward_question` keep `select`, `sandbox_access`, `confirm`, `ask_user` and `notify`. Keep and rename `select_package_theme`, which `palettes::import` uses; remove `add_package_themes` and the package loop in `load_all_themes`.
- [ ] **Step 2: TUI.** Remove the extension-only state, overlays, widgets, autocomplete asks, terminal-input offers and component input listed in the map. In `app/ui_requests.rs` keep the arms for `notify`, `cache_warmed` and `sandbox_access`. Remove `load_package_themes` and the `PACKAGE_THEMES` fallback.
- [ ] **Step 3: CLI.** Remove `-e`, `--no-extensions`, `install`, `remove`, `list`, plugin providers in `micro auth`, `own_flags` and `split_unknown`, the extension `State` literal and `serve`, and `shut_down_extensions`. An unknown flag is now rejected by clap.
- [ ] **Step 4: micro-ui-core.** Remove `TerminalInput*`, `HostAsk*`, `HOST_ASK_TIMEOUT`, both channels, `UiRequest.extension`, `ask_from`, `for_test_from`, `MenuItem.raw` and `from_extension_item`.
- [ ] **Step 5: Tests.** In `crates/micro-cli/tests/cli.rs` delete every test that calls `which_bun()` (40, listed by name in map section 7) and `a_package_prompt_runs_in_json_mode_without_an_extension_entry`; delete by function, because kept tests sit between them. In `cache.rs` the test at lines 132-193 provokes `prefix_changed` with an extension: provoke it with `/reload` after editing a project instruction file instead, and keep its assertions. Delete the one Bun test in `sandbox.rs`. Rework or delete the TUI and app tests the map lists; a test whose subject is gone is deleted, a test that used an extension as a fixture gets another fixture.
- [ ] **Step 6: Drop the `micro-extensions` and `micro-plugin` dependencies** from `micro-app` and `micro-cli`, and delete `examples/`.
- [ ] **Step 7: Gate.** `rg -n 'micro_extensions|micro_plugin|which_bun|PluginSurface|SurfaceTab::Plugin' crates/micro-app crates/micro-cli crates/micro-tui crates/micro-ui-core` prints nothing.
- [ ] **Step 8: Run CHECKS.**
- [ ] **Step 9: Commit.** `git commit -m "refactor: remove extensions and plugins from the app, TUI and CLI"`

---

### Task 5: Remove the extension system

**Model:** opus. **Map:** `maps/extensions.md`, sections 1, 2 (micro-runtime and the smaller crates), 5, 6, 8 and 9.

**Files:**
- Delete: `crates/micro-extensions/`, `crates/micro-plugin/`; in `crates/micro-runtime/src/`: `extensions/`, `extension_broker.rs`, `capabilities.rs`, `plugin_platform.rs`, `gui_bridge.rs`, `harness.rs`, `host_pool.rs`, `virtual_models.rs`, `model_registry.rs`; `crates/micro-config/src/capabilities.rs`; `crates/micro-provider/src/observe.rs`; `docs/extensions.md`, `docs/plugins.md`, `docs/virtual-models.md`, `docs/extension-testing.md`
- Modify: root `Cargo.toml`; `crates/micro-runtime` (`lib.rs`, `runtime.rs`, `runtime/context.rs`, `commands/mod.rs`, `commands/host_impl.rs`, `bug_report.rs`, `mcp.rs`, `Cargo.toml`); `crates/micro-agent` (`lib.rs`, `tools.rs`, `nested.rs`, `delegation.rs`, `warming.rs`, `warming_display.rs`); `crates/micro-commands` (`host.rs`, `model.rs`, `bug.rs`, bill comments); `crates/micro-config` (`lib.rs`, `project.rs`, `settings.rs`, `trust.rs`); `crates/micro-provider` (`lib.rs`, `runtime.rs`, `registry.rs`, `gemini.rs`, `bedrock.rs`, `anthropic.rs`, `openai.rs`, `codex.rs`); `crates/micro-models` (`catalog.rs`, `wire_json.rs`); `crates/micro-mcp` (`config.rs`, `servers.rs`, `lib.rs`); `crates/micro-types` (`ledger.rs`, `tool.rs`); `crates/micro-sandbox` (`lib.rs`, `seatbelt.rs`, `linux_plan.rs`); `crates/micro-tools/src/docs.rs`; `crates/micro-testkit/tests/`; `crates/micro-app/src/engine.rs`
- Modify: `.github/workflows/rust.yml`, `.github/workflows/release.yml`, `.gitignore`, the docs in map section 8, `README.md`, `CONTRIBUTING.md`, `CHANGELOG.md`

**Interfaces:**
- Consumes: Task 3's remote events module; Task 4's frontends that no longer call extension code.
- Produces: `runtime::build(...)` without `hosts`; no `build_with_capabilities`, `SurfaceCapabilities`, `HarnessBackend`, `GuiSink`, `HostPool`; `micro_agent` without the `Hooks` trait, `ToolDecision`, `Agent::remove_tools` and `PrefixControl::{override_run, take_override}`; `WireApi` without `Virtual`; `LedgerEvent` without `ExtensionCrossing`; `EventSource::Extension` kept; `Resources` without `package_skill_paths`, `package_prompt_paths`, `extensions`, `no_extensions`.

- [ ] **Step 1: Write the failing ledger test** in `crates/micro-types/src/ledger.rs`:

```rust
#[test]
fn a_log_line_for_a_removed_feature_still_parses() {
    let crossing = r#"{"type":"extension_crossing", ...the fields the variant has today... }"#;
    assert!(matches!(serde_json::from_str::<LedgerEvent>(crossing).unwrap(), LedgerEvent::Unknown));
    for source in ["extension", "extension:router"] {
        let line = format!(r#"{{ ...a prefix_changed event with "source":"{source}"... }}"#);
        serde_json::from_str::<LedgerEvent>(&line).expect("an old source name still parses");
    }
}
```

Copy the field names from the existing round-trip test. The first assertion fails until the variant is deleted in Step 5.

- [ ] **Step 2: Write the config test** in `crates/micro-config/src/tests.rs`: a `config.json` with `"extensions": ["./x.ts"]` loads without error, and saving it keeps the other keys unchanged.
- [ ] **Step 3: Remove the runtime modules** listed under Delete and everything in `runtime.rs`, `runtime/context.rs`, `commands/mod.rs` and `commands/host_impl.rs` that the map marks extension-only. Kept: `forward_events` without the host argument, `load_skills` and `load_prompts` without the package paths, `discover_file_commands` without the package scan, the slash commands themselves without their `announce` and `cancelled` calls. `BASE_PROMPT` no longer mentions extensions.
- [ ] **Step 4: Remove `Hooks` from micro-agent.** Delete the trait, `ToolDecision`, every call site the map lists in section 6, `extension_override` in `warming.rs`, and `Agent::remove_tools`. Keep `PrefixControl::change`, `with_selection_watch`, `with_observer`, `with_offered_tools`, `with_arrivals` and `ModelSource`. In `micro-testkit/tests/`, delete tests whose subject is a hook; keep and adapt tests that used a hook only to observe the loop.
- [ ] **Step 5: Remove the leaf pieces.** `WireApi::Virtual` and the virtual arm in `registry.rs` and `micro-commands/src/model.rs`; `catalog_json`; `observe.rs` and its five call sites; `Scope::Extension`, `add_registered`, `registered`, `kept_by_project`, `register` and `unregister` in micro-mcp; the `extensions` config key, the capabilities module and the `"extensions"` entry of `trust.rs`; `LedgerEvent::ExtensionCrossing`; `ConstrainedSampling::from_wire` and `ToolExecutionMode::from_wire` if nothing else calls them; `Sandbox::extension_host` and its profile lines.
- [ ] **Step 6: Delete the two crates** and their entries in the root `Cargo.toml` (members and workspace dependencies). Remove `globset` and `rusqlite` from the workspace if nothing else uses them, and `url` from micro-runtime. Check `sha2` and `futures` in micro-runtime with `rg 'sha2::|futures::' crates/micro-runtime/src` before dropping them.
- [ ] **Step 7: Run the tests from Steps 1 and 2:** both pass.
- [ ] **Step 8: Docs and CI.** Delete the four pages; remove their `include_str!` entry, tool description lines and test in `crates/micro-tools/src/docs.rs`; edit the pages in map section 8. Correct `docs/security.md` and `docs/configuration.md` where they say project themes are loaded. In `rust.yml` and `release.yml` remove `setup-bun`, the reconciler test and the extension compatibility test. Remove the Bun requirement from `CONTRIBUTING.md` except for `scripts/generate-models.ts`. Remove `/pi/`, `/.pi/` and `/.micro/node_modules/` from `.gitignore`.
- [ ] **Step 9: Reword what only names pi.** The comments and test names in map section 9 under "Comments and test names only". Leave `ORIGINATOR = "pi"`, `REFERRER = "pi"` and the literal `"pi-messages"`.
- [ ] **Step 10: Gate.** Each prints nothing:
  - `rg -n 'micro_extensions|micro_plugin|micro-extensions|micro-plugin' . -g '!planning' -g '!CHANGELOG.md' -g '!target' -g '!book'`
  - `rg -n -i 'virtual.?model|HarnessBackend|GuiSink|HostPool|earendil|mariozechner' crates docs README.md`
  - `rg -n -w -i 'extension|extensions|plugin|plugins' crates docs README.md CONTRIBUTING.md .github -g '!*.svg'` prints only `EventSource::Extension` with its parsing, the `why_miss` reader of old logs, file-name extensions (as in "file extension"), and browser or editor plugins unrelated to micro. Read each remaining line.
- [ ] **Step 11: Add the changelog entry:** `- Remove TypeScript extensions, plugins, package installs, virtual models and pi compatibility. Skills and prompt templates load from the user and project directories. Bun is no longer needed to build, test or run micro.`
- [ ] **Step 12: Run CHECKS.**
- [ ] **Step 13: Commit.** `git commit -m "refactor: remove the extension and plugin system"`

---

### Task 6: Free the file tools from the workspace

**Model:** opus. **Map:** `maps/sandbox.md`, sections 3 and 4.

**Files:**
- Create: `crates/micro-tools/src/paths.rs` (moved from `crates/micro-sandbox/src/paths.rs`)
- Modify: `crates/micro-tools/src/lib.rs`, `files.rs`, `search.rs`, `mutations.rs`; `crates/micro-cli/tests/cli.rs`; `docs/tools.md`

**Interfaces:**
- Produces: `pub(crate) fn resolve(root: &Path, path: &str) -> Result<PathBuf, String>` in `crates/micro-tools/src/lib.rs`, the one resolver for `read`, `write`, `edit`, `multi_edit`, `ls`, `grep` and `find`. It replaces `resolve_path` and `resolve_write_path`.
- Produces: `paths::canonicalize_deepest_existing`, same signature as in micro-sandbox.

The rule: an empty or whitespace-only path is the error `path must not be empty`. `~` alone and a leading `~/` expand from `HOME`; `~user` is taken literally. An absolute path is used as given. Anything else joins the root. The result is canonicalized at its deepest existing ancestor, with missing names kept. Nothing is rejected for where it points.

- [ ] **Step 1: Write the failing tests** in `crates/micro-tools/src/lib.rs`:

```rust
#[test] fn a_relative_path_joins_the_root() { /* resolve(root, "a/b.txt") == root.join("a/b.txt") */ }
#[test] fn a_parent_path_leaves_the_root() { /* resolve(root, "../x") == root.parent().join("x") */ }
#[test] fn an_absolute_path_is_used_as_given() { /* resolve(root, other.join("f")) == other.join("f") */ }
#[test] fn a_tilde_expands_from_home() { /* with HOME=tmp: resolve(root, "~/n.md") == tmp/n.md; "~" == tmp */ }
#[test] fn a_named_tilde_is_literal() { /* resolve(root, "~bob/x") == root.join("~bob/x") */ }
#[test] fn a_symlink_out_of_the_root_is_followed() { /* link -> outside; resolve(root, "link/f") == outside/f */ }
#[test] fn an_empty_path_is_refused() { /* resolve(root, "  ") == Err("path must not be empty") */ }
```

and in `files.rs`: `write_then_read_round_trips_outside_the_root`, which writes `outside/note.txt` by absolute path and reads it back. Run them: they fail, the first group because `resolve` does not exist.

- [ ] **Step 2: Move `paths.rs`** into micro-tools with its four tests, and point `mutations.rs::canonical_key` at it so symlink aliases still share one lock.
- [ ] **Step 3: Implement `resolve`** and use it in all seven tools. The tools still call `guard.read` and `guard.write` until Task 8; to keep this task green, widen the test guards to the full policy where a test now reaches outside the root.
- [ ] **Step 4: Replace the old-rule tests.** Delete `traversal_out_of_the_root_is_rejected`, `a_symlink_out_of_the_root_is_rejected` and the `resolve_write_path_*` tests; keep `write_creates_a_file_below_an_internal_symlink`. Invert `the_workspace_root_confines_the_tools` in `crates/micro-cli/tests/cli.rs` into `the_tools_reach_outside_the_workspace_root`. Update `files.rs:676,687` and `search.rs:587,598`.
- [ ] **Step 5: Reword the tool descriptions** that say "from the workspace", and the path rules in `docs/tools.md`.
- [ ] **Step 6: Run the tests:** `cargo test -p micro-tools` passes.
- [ ] **Step 7: Run CHECKS.**
- [ ] **Step 8: Commit.** `git commit -m "feat(tools): accept any path the user can access"`

---

### Task 7: Remove the access setting and approval UI from the desktop app

**Model:** opus. **Map:** `maps/sandbox.md`, section 5 and the app entries of section 8.

**Files:**
- Delete: `crates/micro-app/src/engine/approval.rs`, `crates/micro-app/src/thread_view/approval.rs`
- Modify, under `crates/micro-app/src/`: `store.rs`, `automations.rs`, `micro_settings.rs`, `engine.rs`, `engine/history.rs`, `transcript.rs`, `thread.rs`, `thread/follow_ups.rs`, `thread_view.rs`, `thread_view/composer_controls.rs`, `thread_view/render.rs`, `thread_view/rows.rs`, `thread_view/effort.rs`, `thread_view/palettes.rs`, `thread_view/context_indicator.rs`, `lib.rs`, `keymap.rs`, `assets.rs`, `composer_menus.rs`, `tool_label.rs`, `settings_page.rs`, `settings_page/keybindings.rs`, `settings_page/thread_defaults.rs`, `settings_page/automations_section.rs`, `settings_page/agent_terminal.rs`, `settings_page/navigation.rs`, `settings_page/preferences.rs`, `workspace/surface_panel/side_chat.rs`

**Interfaces:**
- Produces: no `Access` type; `ThreadState`, `Automation`, `SessionConfig`, `DraftMetadata` without an access or sandbox field; no `EngineEvent::SandboxApproval`, `TimelineMarker::SandboxApproval`, `Entry::SandboxApproval`, `chat::ChoosePermissions`. The app passes the full policy to `runtime::build` until Task 8 removes the parameter.
- Keeps: `draft_trust`, `defer_unwritten_session`, `ThreadEvent::NeedsAnswer`, `needs_answer()`, `EngineEvent::Activity`.

- [ ] **Step 1: Write the failing tests.**
  - `store.rs`: `a_thread_saved_with_an_access_level_loads`, from a `ThreadState` JSON with `"access": "read_only"`.
  - `automations.rs`: `an_automation_saved_with_an_access_level_loads`, from an `Automation` JSON with `"access": "read-only"`; assert its prompt and schedule are intact.
  - `engine/history.rs` or `transcript.rs`: `a_stored_approval_marker_is_skipped`, from a history holding `{"type":"sandbox_approval",...}` between two messages; assert both messages load and no entry is made for the marker.
  - `keymap.rs`: `a_keymap_naming_a_removed_action_keeps_its_other_bindings`, from a user keymap binding `cmd-shift-a` to `chat::ChoosePermissions` and one other key to an existing action; assert the other binding is present and loading does not fail.

  Run them. The first three pass only after the fields and variant are gone; the keymap test shows today's behavior for an unknown action, and if it fails, Step 3 fixes keymap loading to skip unknown actions.

- [ ] **Step 2: Remove `Access`** and follow the compiler: the composer chip and menu, the model-picker footer, `Menu::Access`, the shortcut, thread defaults, the automations field, the "Sharing & access" settings section with its "Network access" control and "Permissions" search entry, and `MicroChange::{SandboxMode, AllowNetwork}`. `restart` and `restart_pending` in `thread.rs` exist only for access changes and go too.
- [ ] **Step 3: Remove the approval UI:** the two files, the event, the timeline marker, the transcript entry and `"sandbox_access"` in `forward_question`.
- [ ] **Step 4: Remove the icons** `shield-off`, `shield` and `lock` if `rg` finds no other user, and edit the asset test at `assets.rs:62-64` to match. `shield-check` stays.
- [ ] **Step 5: Rework the app tests** in map section 8 under "Adapt".
- [ ] **Step 6: Gate.** `rg -n 'Access::|enum Access|SandboxApproval|ChoosePermissions|access_icon|ApprovalActivity' crates/micro-app` prints nothing.
- [ ] **Step 7: Run CHECKS.**
- [ ] **Step 8: Commit.** `git commit -m "refactor(app): remove the access setting and approval prompts"`

---

### Task 8: Remove the command sandbox

**Model:** opus. **Map:** `maps/sandbox.md`, sections 1, 2, 3, 6, 7, 8, 9.

**Files:**
- Delete: `crates/micro-sandbox/`, `crates/micro-tools/src/guard.rs`, `crates/micro-tools/src/access.rs`, `crates/micro-runtime/src/sandbox.rs`, `crates/micro-runtime/src/access.rs`, `crates/micro-cli/tests/sandbox.rs`, `docs/sandbox.md`
- Modify: root `Cargo.toml`; `crates/micro-tools` (`lib.rs`, `files.rs`, `search.rs`, `bash.rs`, `docs.rs`, `Cargo.toml`); `crates/micro-runtime` (`lib.rs`, `runtime.rs`, `commands/mod.rs`, `commands/host_impl.rs`, `commands/tests.rs`, `runtime/delegated.rs`, `Cargo.toml`); `crates/micro-tui` (`runtime.rs`, `app/ui_requests.rs`, `app/overlays.rs`, `app/mod.rs`, `render/mod.rs`, `Cargo.toml`); `crates/micro-cli` (`src/main.rs`, `tests/cli.rs`, `Cargo.toml`); `crates/micro-config` (`lib.rs`, `settings.rs`, `project.rs`, `tests.rs`); `crates/micro-commands` (`lib.rs`, `outcome.rs`, `settings.rs`, `host.rs`); `crates/micro-rpc` (`lib.rs`, `Cargo.toml`); `crates/micro-types/src/ledger.rs`; `crates/micro-provider/src/gemini.rs`; `crates/micro-app` (`engine.rs`, `Cargo.toml`)
- Modify: `.github/workflows/rust.yml`, `scripts/stage-dist.sh`, `book.toml`, `README.md`, `CHANGELOG.md`, and the docs in map section 9

**Interfaces:**
- Consumes: Task 6's `resolve`; Task 7's app without `Access`.
- Produces: `builtin_tools(root: &Path) -> ...` without a guard; `runtime::build(...)` without `sandbox`, `access_approver` and `sandbox_overridden`; `LedgerEvent` without `SandboxDecision`; `EventSource::Sandbox` kept; no `--sandbox`, `micro sandbox`, `/sandbox`, `sandbox` config key or setting, `request_sandbox_access`, `Applied::RunGrantedCommand`, `MICRO_SANDBOX`.

- [ ] **Step 1: Write the failing tests.**
  - `crates/micro-types/src/ledger.rs`, extending Task 5's test: a `sandbox_decision` line parses as `LedgerEvent::Unknown`, and an event with `"source":"sandbox"` parses.
  - `crates/micro-config/src/tests.rs`: a `config.json` with `"sandbox": "full"` and one with the object form `{"mode":"workspace-write","allow_network":true}` both load, and a project `settings.json` with a `sandbox` key loads.
  - `crates/micro-tools/src/bash.rs`: `a_command_writes_outside_the_workspace`, which runs `touch <outside>/made` and asserts the file exists; and `a_failing_command_reports_its_exit_code`, which runs `exit 3` and asserts the error starts with `exit code 3`.
  - `crates/micro-cli/tests/cli.rs`: `the_workspace_is_writable_by_commands`, moved from `tests/sandbox.rs` before that file is deleted.

  Run them: the ledger and bash-outside tests fail.

- [ ] **Step 2: micro-tools.** Delete `guard.rs` and `access.rs`. Drop the guard field and argument from every tool. In `bash.rs` run `tokio::process::Command::new(shell()).arg("-c").arg(&command).current_dir(&self.root)` with the existing stdio and `kill_on_drop` chain; drop `Ran.confined`, `Ran.command` and the denied-by-policy branch.
- [ ] **Step 3: micro-runtime.** Delete `sandbox.rs` and `access.rs`; remove the three `build` parameters, the guard and `decisions` channel, `record_decisions`, the approver tool, the "sandbox is off" warning, `activity_recorder`, `/sandbox` and `sandbox_command`. `before_bash` runs `sh -c` in the session directory. `BASE_PROMPT` no longer mentions the sandbox. Remove the `clippy::too_many_arguments` allows that no longer apply.
- [ ] **Step 4: Frontends.** TUI: the fallback `!` runner uses plain `sh -c` in `app.workspace`; remove the `sandbox_access` arms and the `micro-dirs` dependency if unused. CLI: remove `--sandbox`, `Command::Sandbox`, `SandboxAction`, the Linux helper dispatch at the top of `entry()`, and policy resolution. App: remove the remaining sandbox plumbing in `engine.rs` (`SessionConfig.sandbox`, `SessionInfo.sandbox`, `Live.sandbox`) and the approver wiring.
- [ ] **Step 5: Config, commands, RPC, ledger.** Remove the `sandbox` key and setting spec, `policy_name`, `CommandOutcome::Sandbox`, `Applied::RunGrantedCommand` with its three match arms, the dead `": exit code "` fallback in `BashResult::failed`, and `LedgerEvent::SandboxDecision`.
- [ ] **Step 6: Delete the crate** and its entries in the root `Cargo.toml`; remove `landlock` and `seccompiler`.
- [ ] **Step 7: Rework tests** in map section 8. `runtime/delegated.rs:604` expects a child's write to fail under a read-only policy: make the write fail by targeting a path under a file (`<file>/x`), and keep its assertions about how the failure is reported. Delete `mod sandboxed` in `bash.rs` and `mod policy` in `files.rs`.
- [ ] **Step 8: Run the tests from Step 1:** all pass.
- [ ] **Step 9: Docs, CI and release.** Delete `docs/sandbox.md` and its links; remove its `include_str!` entry and repoint the tests in `crates/micro-tools/src/docs.rs` at a page that stays. Rewrite `docs/security.md`: commands and tools run with the user's own access including the network; tools can write micro's own configuration, credentials and trust file and a project's `.micro/` directory; the only way to restrict a session is tool selection with `--tools`, `--exclude-tools` or `default_tools`, and a read-only session must leave out `bash`; a paired phone drives a session with that same access. Edit the other pages in map section 9, `book.toml` line 3 and `README.md` (including the Apache-2.0 note in the License section). Remove the `sandbox` job from `rust.yml` and the sandbox licence lines from `scripts/stage-dist.sh`. Keep every Zig step: it builds the terminal library for the desktop app.
- [ ] **Step 10: Gate.** `rg -n -i 'sandbox|seatbelt|landlock|seccomp' . -g '!planning' -g '!CHANGELOG.md' -g '!target' -g '!book' -g '!Cargo.lock'` prints only `EventSource::Sandbox` with its parsing and tests, the QuickJS sandbox of codemode, and sample text in `micro-session` and `micro-mermaid` tests. `rg -n 'Guard\b|micro_sandbox' crates` prints nothing.
- [ ] **Step 11: Add the changelog entry:** `- Remove the command sandbox, \`--sandbox\`, \`micro sandbox\`, \`/sandbox\`, access approvals and the desktop app's access setting. Commands and file tools run with the user's own access and are no longer limited to the workspace.`
- [ ] **Step 12: Run CHECKS.**
- [ ] **Step 13: Commit.** `git commit -m "refactor: remove the command sandbox"`

---

### Task 9: Final sweep

**Model:** sonnet for the sweep, then one opus reviewer over the whole branch.

**Files:**
- Modify: whatever the sweep finds; `docs/architecture.md`; `planning/2026-12-25-core-cleanup/baseline.md`

- [ ] **Step 1: Unused dependencies.** For each crate, for each dependency in its `Cargo.toml`, `rg -q '<crate_name_with_underscores>' crates/<crate>/src crates/<crate>/tests` must find a use; remove the ones with none and rebuild. Then remove workspace dependencies no member names.
- [ ] **Step 2: Unused assets and scripts.** Icons, `.sbpl` profiles, TypeScript runtime files and scripts that nothing references are deleted.
- [ ] **Step 3: Architecture page.** `docs/architecture.md` states the real crate count and layers after the removals; read `Cargo.toml` members and correct the page.
- [ ] **Step 4: Docs build check.** Run the "Validate SUMMARY and internal links" script from `.github/workflows/docs.yml` locally: no unlisted page and no dangling link under `docs/`.
- [ ] **Step 5: Run CHECKS** and compare against `baseline.md`. Record at the end of `baseline.md` which baseline failures are gone and that no new one exists.
- [ ] **Step 6: Commit.** `git commit -m "chore: remove what the core cleanup left unused"`
- [ ] **Step 7: Whole-branch review.** An opus reviewer reads `design.md`, this plan and `git diff <baseline commit>..HEAD --stat`, then checks the Review Focus list and the spec's goals, non-goals and anti-goals against the code. Findings are fixed in follow-up commits and CHECKS run again.
