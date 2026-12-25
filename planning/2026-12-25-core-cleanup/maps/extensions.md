# Extension / plugin / pi removal map

Root: `/Users/ramon/code/biz/micro`. All paths below are relative to it, and `mr/` = `crates/micro-runtime/src/`, `app/` = `crates/micro-app/src/`, `tui/` = `crates/micro-tui/src/`, `cli/` = `crates/micro-cli/`. This comes from reading and grep only: nothing was built or tested, and nothing was changed. Line numbers are from the current tree. "Unverified" marks what I did not confirm.

## 0. Things that will bite (section 10 of your request, first because they change the plan)

1. **The phone remote depends on micro-extensions.** `forward_events` (`mr/runtime/context.rs` ~685-730) uses `micro_extensions::{Translator, name_of}` to build the event JSON sent to the `Mirror`, and `mr/remote.rs:206` uses `micro_extensions::message_json` for transcript entries. Before deleting the crate, move these from `crates/micro-extensions/src/events.rs` into micro-runtime (next to `remote.rs`):
   - `name_of`, `Translator`, `message_json`, `content_json`, `nested_calls_json`, `tool_result_json`, `usage_json`, `stop_reason_json`, and their tests.
   - Keep the wire format byte for byte (pi-shaped, camelCase), since the phone app reads it. Rename the tests that say "pi" or "extension".
   - `message_from_json`, `content_from_json`, `usage_from_json` and `stop_reason_from_json` can go.
   - `micro-rpc/src/protocol.rs:345` has its own `message_json` (plain serde, a different shape). Do not merge the two.
2. **`SavedSurface::Plugin { id }` (`app/store.rs:189`) is persisted in the desktop `state.json`.** `store::load` (~441) discards the *whole* `AppState` on any serde error and returns `None`, and the next save overwrites the file. Removing the variant without tolerance loses all desktop state for anyone with a plugin tab open. Make `panel_tabs`/`tabs` skip unknown entries and `selected_surface`/`selected` fall to `None` (lines 46-47, 118-119), with a test.
3. **`extensions::follow_selection` (`mr/extensions/mod.rs` ~689) does two jobs.** It also keeps the phone `Snapshot`'s model and thinking level current. Callers: `cli/src/main.rs:1153`, `app/engine.rs:1982`. Keep the snapshot half (move it to `remote.rs`); drop `State::select`.
4. **`extension_commands` / `command_menu` / `replace_extension_commands` carry skills and prompt templates** to the TUI menu. Rename, do not delete.
5. **`crates/micro-tools/src/docs.rs:49-50` has `include_str!("../../../docs/extensions.md")`**, so deleting the page breaks the build. Lines 102 and 108 name it to the model; the test at ~218 asserts it is listed. `plugins.md`, `virtual-models.md` and `extension-testing.md` are not embedded.
6. **`EventSource::Extension` must stay parseable.** An unknown source is a hard deserialize error (`micro-types/src/ledger.rs` ~290). `LedgerEvent` has `#[serde(other)] Unknown`, so `ExtensionCrossing` can be deleted.
7. **Sessions pinned to a virtual model.** At launch and in the desktop, selection goes `pick_model` then `assumed_model` (`mr/runtime.rs:332`, 473-500).
   - Provider unknown to the catalog: `Catalog::assume` returns `None` and the run **fails to open** with the lookup error.
   - Virtual model listed under a known provider: it is "taken at its word" and the first request fails.
   - `/resume` already falls back ("Could not restore model"). The spec's "opens normally and asks for a model" needs new code on the launch/desktop path.
8. **Unknown CLI flags change behavior.** `own_flags` + `split_unknown` (`cli/src/main.rs` 552-592, 669) turn unknown flags into a note. Without them clap rejects the flag. That is probably right, but it is user-visible.
9. **The desktop's pi theme parser reads the TUI's own theme format.** `parse_pi_theme` (`app/theme.rs:564`) calls `micro_theme::Theme::from_json`, the same schema `tui/theme/mod.rs::from_user_file` uses. Remove only the desktop conversion; **keep the micro-theme parser**. Afterwards the desktop cannot load a TUI-format theme. The two already read different directories: desktop `~/.config/harness/themes`, TUI `micro_dirs::config_dir()/themes`.
10. **Project themes are not loaded today** by either the TUI or the desktop in the code I read; only user themes (plus packages) are. `docs/security.md` and `docs/configuration.md` claim project themes, and the spec says themes load from "user and project directories". Implement that or correct the text.
11. **`mr/runtime.rs` `decisions`/`record_decisions` is shared with the sandbox.** Remove only the `crossings` sender (602, 734-737). `before_bash` still runs `!` through the sandbox until the sandbox stage.
12. **`micro_agent::Hooks` loses its only production implementor** (section 6). That needs a decision.
13. **Trust.** `micro-config/src/trust.rs:16` lists `"extensions"` among the `.micro/` entries that need a decision. Drop it. The prompt text at `app/engine.rs:915` mentions running extensions.
14. **`cli/tests/pty/drive.py` must stay**: `inline_mode.rs:14` and `cache.rs:216` use it. Only its line 27 comment mentions Bun.
15. **The docs CI probably already fails**: `docs.yml` rejects any `docs/**/*.md` missing from `SUMMARY.md`, and `docs/superpowers/specs/2026-12-25-core-cleanup-design.md` is not listed. I have not seen a CI run.

## 1. Delete entirely

- `crates/micro-extensions/` (after moving the pieces in 0.1), `crates/micro-plugin/` (re-export facade only)
- `mr/`: `extensions/`, `extension_broker.rs`, `capabilities.rs`, `plugin_platform.rs`, `gui_bridge.rs`, `harness.rs`, `host_pool.rs`, `virtual_models.rs`, `model_registry.rs` (`ctx.modelRegistry` only; codemode's `models` global in `codemode_models.rs` does not use it)
- `app/`: `plugin/`, `workspace/plugins.rs`, `settings_page/plugins.rs`, `services/config_io.rs` (keep `services/diagnostics.rs` and `mod.rs`)
- `crates/micro-config/src/capabilities.rs`
- `crates/micro-provider/src/observe.rs`
- `cli/tests/`: `extension_capabilities.rs`, `extension_compatibility.rs`, `interactive_extension_compatibility.rs`, `host_pool.rs`
- `examples/` (all)
- `docs/extensions.md`, `docs/plugins.md`, `docs/virtual-models.md`, `docs/extension-testing.md`

Root `Cargo.toml`: members (12-13) and workspace deps (55-56).

## 2. Per crate

### micro-runtime
**`lib.rs`**: the deleted mods, the `SurfaceCapabilities` re-export (34), the header comment.

**`runtime.rs`**
- Extension-only:
  - `Opening.hosts` (73); `SurfaceCapabilities` (76-109); `build_with_capabilities` (369-400, no callers)
  - `Resources.{package_skill_paths, package_prompt_paths, extensions, no_extensions}` and `scan_packages` (148-177)
  - host and package loading (423-441); `apply_declared_providers` and `declared` (443, 509, 537, 550-554)
  - virtual catalog and `Router` (467, 482, 510-525, 571, 843-845); `bind_session` (595-597)
  - extension tools and `self_framed` (635-647); `Broker`/`crossings` (602, 734-737); `capability_notices` (739)
  - `ExtensionHooks` (814-822); `forward_provider_events` (846-851); `HostParts.extensions` (885)
- `Runtime` fields to drop: `extensions`, `broker`, `self_framed_tools`, `theme_paths`. Also `tool_definitions`, `custom_prompt`, `appended_prompt`, `context_files`, `system_prompt`, `offered_tools`: outside the deleted code their only readers are the `extensions::State` literals at `cli/src/main.rs:1106-1126` and `app/engine.rs:1949-1966`. `commands/mod.rs:250,1070` gets `offered_tools` from `HostParts`, not from this field.
- Keep `selections` (phone), `skills` (`engine.rs:1997` menu), `mcp`. `models`: check for other readers.
- Keep `Resources.{skills, no_skills, prompt_templates, no_prompt_templates, no_context_files}` (CLI options).
- `BASE_PROMPT` (~30) mentions extensions.

**`runtime/context.rs`**
- Remove: `extra_prompt_paths`; the "Extensions" part of `resources()` and `extension_name`; the `resources_discover` event (and `load_context`'s `reason`); `prompt_section` and its span (~228-242, and `active_tools`); the registered loop in `mcp_servers` (~359-372); `configured_extension_paths`, `extension_paths`, `start_extension_host`, `load_extensions`, `apply_declared_providers`, `forward_provider_events`.
- Shared: `forward_events` (keep for the phone; drop the host argument and `publish_thread_event`), `load_skills`/`load_prompts` (drop `extra`/`package_*`), `discover_file_commands` (keep: desktop draft menu; drop the package scan).

**`commands/mod.rs`**: the commands are kept; only the announcements go.
- Remove: `extensions` field and `extensions()` (61, 144, 173, 233); host menu entries (185-190); `virtual_client` (550, 614-632); `branch_entries` (~664-682); `extension_command` (1123-1141).
- Remove `cancelled`/`announce` calls: tree (688, 722), new/resume (742, 762, 811, 828), trust (1150), rename (1173), fork (1199, 1219).
- Edit: bug report (1009-1012), `reload` (1057-1084).

**`commands/host_impl.rs`**: `submitted` (80-101), `shortcut` (104-122), `compacting` (131-141), `compacted` (144-158), the `user_bash` consult in `before_bash` (163-191), the extension-command call (309). Keep the comment at 430.

**Others**: `bug_report.rs` 251-270, 416, 464, tests 561, 614; `mcp.rs:501` comment. Unrelated, keep: the `"harness-attachments"` folder and the `"gui" || "harness"` mode check (`runtime.rs:606`).

### micro-cli
**`src/main.rs`**
- Remove: `-e`/`--no-extensions` (130-136); install/remove/list (207-~228); help (~512); `own_flags`; resources (969-970); `terminal_input_channel`/`host_ask_channel` (949-962); `hosts: None` (1007); `share_models`/`session_start` (1056-1066); State, serve and flags (1068-1152); `submitted` (1214); `load_package_themes` (1247); `TuiOptions.{terminal_input, host_asker, self_framed_tools}`; `shut_down_extensions` (1178, 1190, 1201, 1211, 1312, 1393-1399); flag tests (~1470-1559).
- Keep: the snapshot half of `follow_selection` (1153), `finish_forwarder`, `extension_commands` (rename), the `cache_warmed` notice (1051).

**`src/subcommands.rs`**: remove plugin providers in `micro auth` (48-70, 439-550: `discover_plugin_providers`, `find_plugin_provider`, `plugin_auth_login`) and install/remove/list (893-1160). Built-in `micro auth` and `micro mcp` stay.

### micro-tui (no direct dependency on micro-extensions)
- `runtime.rs`: `terminal_input`/`host_asker` (91-94, 483-486), autocomplete asks (381-466, 1172-1178), `remove_tools` (118), "An extension stopped the compaction" (774), terminal-input offer (1250-1266), component input (1276-1345). Keep `replace_extension_commands` (846, rename), `UiRequests` receive (1224), `Theme::from_user_file` (808).
- `app/mod.rs`:
  - Extension-only: `extension_status`, `widgets`, `header_override`, `footer_override`, `drawn`, `component_slots`, `component_overlay`, `editor_component`, `extension_editor`, `working_*`, `hidden_thinking_label`, `title_change`, `wants_terminal_input`, `autocomplete_triggers`, `retired_tools`, `self_framed_tools`, `strip_cursor_marker` (538).
  - Virtual models: the routed physical model (269, 732), also `render/status.rs:104`.
- `app/ui_requests.rs`: outside extensions, the only methods sent to the TUI are `notify` (`mr/mcp.rs:494`), `cache_warmed` and `sandbox_access` (sandbox stage). All other arms are extension-only.
- `app/actions.rs` 38, 285, 330, 437-520; `app/overlays.rs` 275-323; `menu.rs` (`Offering::Extension`, `extension_for`, `set_extension_items`); `transcript.rs` (`self_framed` 204, 461, 718, 829; render slots); `render/transcript.rs` 436, 825-841; `render/overlay.rs` 799; `render/tool.rs` 86; `render/status.rs` 74, 119-141; `render/mod.rs` 240, 395, 843-860; `lib.rs` 52-59; `theme/mod.rs` `load_package_themes` (312) and the `PACKAGE_THEMES` fallback in `from_user_file`.

### micro-app
- `lib.rs` 43, 105.
- `engine.rs`: `HOSTS`/`hosts()` (60-66), pool part of `shutdown_all` (70-94; keep draining sessions), `CommandSource::Extension` (278), `ExtensionDrawing` (382), `EngineEvent::{ExtensionDrawing, PackageThemes, ExtensionPrompt}` (403-409), `Booted.extensions` (992, 1845, 2026), shutdown (1158), slash commands (1384-1432, 1682), 1469, boot (1902, 1924-1998).
  - `forward_question` (1747-1800): keep `select`, `sandbox_access`, `confirm` (project trust), `ask_user`, `notify`; drop the drawing arms.
- `thread.rs`: `ExtensionDrawings` (66-125, 146, 201), 959-973. Consumers: `thread_view/render.rs:1290-1303` and `workspace.rs:539` (title).
- Plugin surfaces:
  - `thread_details.rs` 268-270, 448-505, 758; `thread_view.rs` 137-139; `thread_view/tool_details.rs` 262-310; `thread_view/palettes.rs` 165, 205; `composer_menus.rs` 126
  - `sidebar.rs` 623; `sidebar/chrome.rs` 200-330
  - `workspace.rs` 2, 174-175, 332-365, 760, 999-1018; `workspace/render.rs` 349-351 (match also covers the compare view)
  - `workspace/surface_panel.rs` 86-188, 254-262, 319, 428-435, 1029-1129, 1312-1474; `surface_panel/render.rs` 445, 468; `surface_panel/tabs_ui.rs` 196
- Settings:
  - `settings_page.rs` 21-22, 184-185, 266, 335-341, 442, 579-581, 630-633, 1172
  - `settings_page/navigation.rs`: `Section::Plugins` (26, 71, 104, 136, 180-184, 228) and "Installed extensions" under `Section::Tools`
  - `settings_page/integrations.rs` is **shared**: keep MCP servers and `errors`; drop `packages`, `plugin_auths`, `plugin_settings` and their three sections
  - `settings_page/oauth_flow.rs` is **shared** with `providers/sign_in.rs`: drop only `inline_device_flow_banner`
  - `agent_terminal.rs:101` text
- `theme.rs`: `add_package_themes` (381), the package loop in `load_all_themes` (456-474), the pi fallback in `load_theme_dir`, `parse_pi_theme` (564-604), test 904. `theme/palettes.rs:437`: pi fallback in `import`. **Keep and rename `select_package_theme`** (401): `palettes::import` uses it.
- Unrelated Bun uses, keep: `agents.rs:52` and the file-icon resolver.

### Smaller crates
| Crate | Extension-only | Shared / keep |
|---|---|---|
| micro-ui-core | `ui.rs`: `TerminalInput*`, `HostAsk*`, `HOST_ASK_TIMEOUT`, both channels, `UiRequest.extension`, `ask_from`, `for_test_from`; `menu.rs`: `from_extension_item`, `MenuItem.raw` | `UiAsker`, `UiRequest(s)`, `ui_channel`, `Question*`: trust, `ask_user`, MCP notices, cache notice |
| micro-commands | `host.rs` trait: `submitted`, `shortcut`, `compacting`, `compacted`, `before_bash`/`BashRun`; `model.rs` 31-41 virtual check; `bug.rs:17` text | `bill` `ModelCall` rows (codemode); reword comments in `bill/model.rs` 325, 485, 665 and `session.rs:388`; `why_miss.rs` 269-270 reads old logs |
| micro-config | `lib.rs` 249-251, 487, 570; `project.rs:21`; `settings.rs` 91, 165; `trust.rs:16` | Removed key falls into `extra`, so old configs load |
| micro-agent | `tools.rs` 87, 98 (`EventSource::Extension("")` on refusal/rewrite); `warming.rs` `extension_override` (199-308, 502-550); `warming_display.rs` 65-98; `Agent::remove_tools` (`lib.rs:447`) | see section 6 |
| micro-provider | `observe.rs` with calls in `gemini.rs:304`, `bedrock.rs:547`, `anthropic.rs:281`, `openai.rs:268` (test ~1192), `codex.rs:610`; exports `lib.rs` 14, 32-33; `runtime.rs` `keys`/`with_keys`; `registry.rs` 101-102 virtual arm | `NotForChat` (image/classifier models), `ModelRuntime`, `typed.rs`, `model_call_event` (codemode) |
| micro-models | `WireApi::Virtual` (`catalog.rs` 41-42, `wire_json.rs` 23); `catalog_json` (only callers are extension code) | `model_json`, `wire_api_name` |
| micro-mcp | `config.rs`: `Scope::Extension`, `add_registered`, `registered`, `kept_by_project` (252-357); `servers.rs`: `register`/`unregister` (478-~530) | global and project scopes |
| micro-types | `ExtensionCrossing`; in `tool.rs`, `ConstrainedSampling::from_wire`, `ToolExecutionMode::from_wire` (only extension callers found for the first; second unverified) | `ConstrainedSampling` itself (providers use it), `ToolExposure`, `ToolAnnotations::from_wire` (MCP) |
| micro-sandbox | `Sandbox::extension_host` (`lib.rs:147`), tests 577-612; `seatbelt.rs` 61, 89, 236-243; `linux_plan.rs` 206 | whole crate goes next stage |
| micro-testkit | Hooks tests only | see section 7 |
| micro-session, micro-skills, micro-prompts, micro-rpc | none | `append_custom`/`customs` used by codemode, delegated threads, bug report |

## 3. Discovery of skills, prompts, themes
Nothing in `packages.rs` or `discover.rs` needs to move. User and project discovery is already independent.
- **Skills**: `micro_skills::discover(root, config_dir, user_agents_dir(), trusted)` plus `--skill`. Drop package paths and `resources_discover` answers.
- **Prompts**: `micro_prompts::discover(root, config_dir, trusted)` plus `--prompt-template`. Drop the same two.
- **Themes**: TUI `Theme::from_user_file`; desktop `load_theme_dir(user_theme_dir())` for Zed JSON, micro `ThemeDocument` and Ghostty files. Drop packages and the pi fallback.

Branches to edit: `mr/runtime.rs`, `mr/runtime/context.rs`, `mr/commands/mod.rs` (`reload`), `app/theme.rs`, `cli/src/main.rs:1247`.

## 4. Harness types: all plugin-only
- `HarnessBackend`: implemented by `DiskBackend` (`mr/harness.rs`) and `AppBackend` (`app/plugin/hub.rs:143`); called only from `plugin_platform.rs` and `host_pool.rs`. Its thread-event bus is published in `context.rs` ~700 and consumed only in `host_pool.rs`.
- `GuiSink`: implemented only by `Bridge` (`app/plugin/hub.rs:109`).
- `SurfaceCapabilities`: no callers; TUI, print, RPC and desktop use `runtime::build` (`main.rs:1027`, `engine.rs:1907`).
- `HostPool`: desktop only; the CLI passes `hosts: None`. The `MICRO_SHARED_EXTENSION_HOST` env var goes with it.

## 5. Ledger (`crates/micro-types/src/ledger.rs`)
- `LedgerEvent::ExtensionCrossing`: written by `mr/extension_broker.rs:55`; read only by `cli/tests/extension_capabilities.rs:35`. Delete it, with its round-trip test entry (~453).
- `LedgerEvent::ModelCall`: **keep**. Codemode writes it; `micro-commands/src/bill` and `app/usage.rs:272` read it. Reword the doc comment.
- `EventSource::Extension(String)` ("extension", "extension:name"): keep for parsing. Current writers: `context.rs:238`, `extensions/hooks.rs:192`, `micro-agent/src/tools.rs` 87 and 98.
- `why_miss.rs:269` matches prefix-change reasons starting with "extension" in old logs.

## 6. Agent-loop hooks
`micro_agent::Hooks`: `before_tool` (`ToolDecision`), `after_tool`, `before_agent_start`, `before_request`, `after_response`, `cache_warming_decision`. The only production implementor is `ExtensionHooks`, installed at `mr/runtime.rs:815`. Call sites: `micro-agent/src/` `tools.rs` 27-130, `nested.rs:181`, `delegation.rs:153`, `lib.rs` 121, 189, 489, 881, 961, 1182, 1367, `warming.rs` 359, 502.

**Decision for you:** delete the trait, or keep `before_tool` as the seam for the future minimal permission system. If kept, new refusals need another `EventSource`.

Other seams:
- `PrefixControl::change`: keep (`/reload`). `override_run`/`take_override`: extension-only.
- `with_selection_watch`/`SelectionChange`: keep (phone, `micro-rpc/src/lib.rs:1155`). `with_observer`: keep (phone).
- `with_offered_tools`: keep (`default_tools`). `with_arrivals`: keep (MCP). `ModelSource`: keep the enum; its `as_str` serves only the `model_select` event.

## 7. Tests
**Delete**: the four CLI files in section 1, `mr/extensions/tests.rs`, in-module tests of deleted files.

**`cli/tests/cli.rs`**: delete every test calling `which_bun()`, 40 in all, lines 1105-3437, from `an_extension_tool_is_offered_to_the_model_and_runs` to `a_components_keybindings_argument_answers_for_real_rather_than_being_empty`. The range also holds kept tests, so delete by function. These Bun-gated names do not say "extension": 1172 `an_installed_package_is_loaded_on_the_next_run`, 1439 `a_virtual_model_routes_...`, 1696 `a_listener_that_answers_nothing_...`, 2536 `is_idle_and_signal_...`, 2595 `get_system_prompt_options_...`, 2671 `scoped_models_...`, 2710 `unscoped_models_...`, 2734 `session_navigation_...`, 3122 `setting_a_widget_component_...`, 3339 `a_thrown_command_handler_...`. Also delete `a_package_prompt_runs_in_json_mode_without_an_extension_entry` (~165), which is not Bun-gated.

**Kept tests that use extensions as a fixture (rework)**
- `cli/tests/cache.rs` 132-193: an extension provokes `prefix_changed`; use another cause.
- `cli/tests/sandbox.rs` ~207: one Bun test; delete.
- `mr/commands/tests.rs`: 57 (`extensions: None`), 594 (package prompts through `{"pi":...}` and reload; use a project prompt), 863-920 (`user_bash`; delete).
- `micro-testkit/tests/`: `ledger.rs` 206-244, `prefix.rs` 181-337, `agent_loop.rs` 165, 1008-1183, 1573-1592, `delegation_and_budget.rs` 443-475. All depend on the Hooks decision.
- `micro-agent` tests 203-218, 621-679 (warming override, `remove_tools`).
- `micro-commands`: `bill/tests.rs` 290 (virtual; delete), 344 and 385 (`ModelCall`; keep, rename), `why_miss.rs` 572.
- `micro-mcp/src/lib.rs` 1059-1125 (delete); micro-config capability tests (delete); `app/theme.rs` 904 (delete).
- `tui/app/tests.rs`: 145, 210-330, 1341-1343, 1424-1620, 1646, 1766, 2069, 2110-2251; `tui/lib_tests.rs:622`; `tui/menu.rs` 422-493; `tui/render/overlay.rs` 1124, 1224-1269; `tui/render/status.rs` ~716, 993-1015; `tui/render/mod.rs` 989, 1236-1369 (uses "Extensions" as a resource heading; rename it).

## 8. Docs, CI, scripts, dependencies, Bun
**Docs to edit** (besides the four deleted pages):
- `docs/SUMMARY.md` 25-28, `docs/README.md` 22, 29-36, `README.md` 56-58, 105, 133-137, 154-157, `CONTRIBUTING.md` 13, 36-40
- `architecture.md` 15, 58-59, 75, 98, 131, 143-151; `cli-reference.md` 51-52, 108-116, 206; `codemode.md` 40; `configuration.md` 23, 35, 122, 132, 213, 296, 374; `getting-started.md` 3, 80, 156
- `ledger.md` 76, 102, 112, 116, 125; `mcp.md` 51, 122; `models.md` 3, 72, 76; `rpc.md` 136, 140; `sandbox.md` 74, 77, 96; `security.md` 3, 7, 40, 51-83; `sessions.md` 94, 137; `tools.md` 3, 68, 105-115
- `CHANGELOG.md`: add one entry. `book.toml` needs nothing.

**CI**
- `.github/workflows/rust.yml`: in the `test` job, remove `setup-bun`, "Test UI runtime reconciler" and "Test extension compatibility".
- `.github/workflows/release.yml`: in `verify`, remove `setup-bun`, the `bun test` line and the `extension_compatibility` line.

**Bun after removal**: only `scripts/generate-models.ts` (`#!/usr/bin/env bun`, imports `model-types.ts`) still uses it, to regenerate the model catalog. Not needed to build, test or run.

**Cargo**
- Remove `micro-extensions`/`micro-plugin` from micro-runtime, micro-cli, micro-app.
- `globset` and `rusqlite` are used only by micro-extensions.
- In micro-runtime, `url` is used only by `plugin_platform.rs`. `reqwest`, `async-trait`, `base64`, `tempfile`, `flate2`, `crc32fast`, `libc` still have users. My grep found no `sha2::` or `futures::` use in its `src`; confirm before dropping.

`.gitignore` 9-10: `/pi/`, `/.pi/`, `/.micro/node_modules/`. `install.sh` and `stage-dist.sh` do not reference this system.

## 9. pi / earendil / mariozechner outside micro-extensions
- **Extension compat (remove)**: `mr/extensions/tools.rs` 350, 438, 468, 497; `mr/extensions/tests.rs` 1789, 1877-1880; `mr/commands/tests.rs` 594; `cli/tests/cli.rs` ~171, 1122, 1181, 1234, 3030, 3180-3267, 3384, 3434; `cli/tests/cache.rs` 135; the two compatibility suites; `examples/`; `docs/extensions.md` 74, 244-248; `tui/app/mod.rs` 538.
- **pi-format theme (remove)**: `app/theme.rs` 386, 467, 531, 564-604, 904-915; `app/theme/palettes.rs` 437.
- **JSON shape / OAuth identity (keep)**: `micro-auth/src/codex.rs` 28-29, 70, 317 (`ORIGINATOR = "pi"`); `micro-auth/src/xai.rs:17` (`REFERRER = "pi"`); the shapes in `micro-models/src/wire_json.rs` and `micro-provider/src/typed.rs`; the phone event JSON in 0.1.
- **Comments and test names only (reword)**: `micro-agent/src/types.rs` 41; `micro-provider/src/typed.rs` 1-2, 400; `micro-provider/src/credential.rs` 9; `micro-models/src/wire_json.rs` 9, 37, 56, 84; `micro-testkit/tests/agent_loop.rs` 708; `scripts/generate-models.ts` 745, 1224; `scripts/model-types.ts` 215, 310. `model-types.ts:14` is the literal `"pi-messages"`, not a comment.
- **Unrelated**: math pi (`latex.rs`, `typeset.rs`, `M_PI`), `micro-tools/src/files.rs` 818, 825.

## Suggested order
1. Move the phone event code and `follow_selection`'s snapshot half into micro-runtime.
2. Make the saved-tab loading tolerant and add the missing-model path.
3. Remove app, TUI and CLI consumers.
4. Remove the runtime modules and hooks, then the two crates.
5. Remove leaf pieces (`WireApi::Virtual`, `observe`, MCP registration, config key, ledger variant), then docs and CI.

