All paths are relative to /Users/ramon/code/biz/micro. This comes from reading and grepping only; nothing was built or run. There is already a design doc for this cleanup at `docs/superpowers/specs/2026-12-25-core-cleanup-design.md`. It orders compare view first, then local models. It also says threads created as attempts become ordinary worktree threads, classifiers and custom `base_url` providers stay, and removed config keys must still load.

# Feature A: compare view / parallel attempts (only `micro-app`)

## A1. Delete entirely
- `crates/micro-app/src/compare_view.rs` (`CompareView`, `CompareEvent`, `MAX_ATTEMPTS`, `attempt_letter`, `run_title`, `attempt_title`, `worktree_label`, `new_run_id`, `run_members`, `group_run`)

## A2. Edit (under `crates/micro-app/src/`)

**`lib.rs:7`**: `mod compare_view;`.

**`store.rs`**
- 358-360: `ThreadState.attempt` field.
- 372-381: `struct Attempt`.
- 403: `attempt: None` in `ThreadState::new`.

**`workspace.rs`**
- 36-39: `compare_view::{…}` import.
- 42: `engine::Prompt` import; only `worktrees.rs` uses it (through `super::*`).
- 51: `Attempt` in the `store` import.
- 177-178 and 367: `Workspace.compare` field and its initialiser.
- 736-738: `ThreadViewEvent::RunAttempts` arm that calls `run_attempts`.
- 761: `self.compare = None` in `activate`.
- 990: `&& this.compare.is_none()` for `OpenChanges`.
- 1384-1389: column removal in `forget_thread`.
- 1540: `self.compare.is_some() ||` in `toggle_diff`.

**`workspace/worktrees.rs`**
- 160-261: `run_attempts`, `start_attempts`, `run_threads`.
- 263-321: `group_run`, `compared_run`, `open_compare`, `close_compare`.
- 323-412: `pick_attempt`.
- 414-436: `create_worktrees`; its only caller is `run_attempts`.
- Keep `merge_worktree`, `offer_worktree_removal`, `leave_worktree`, `open_pull_request`, `discard_worktree` and `inform` (439).

**`workspace/render.rs`**: 348-352 is the `compare` arm of the content match. 492, 566, 573 and 587 are `compare.is_none()/is_some()` conditions.

**Other `compare` guards**
- `workspace/delegated_threads.rs:139`
- `workspace/plugins.rs:50` (`self.compare = None`)
- `workspace/surface_panel.rs:301` (`available_surfaces(self.compare.is_none(), …)`; the argument becomes constant)
- `workspace/surface_panel/render.rs:12,145`
- `workspace/surface_panel/side_chat.rs:19,29,39`
- `workspace/thread_details_layout.rs:67`
- `workspace/workspace_header.rs:500-502` ("Compare attempts" breadcrumb)

**`sidebar/menus.rs`**: 576-591, the `run` lookup and "Compare attempts" item (`menu-compare`) in the group menu.

**`sidebar/rows.rs`**
- 312: `let comparable = self.comparable_run(…)`.
- 418-435: group-row "Compare" button.
- 974-987: `comparable_run`. Check whether the `ThreadStatus` import is then unused.

**`thread_view.rs`**
- 60: `compare_view` import.
- 101: `ATTEMPTS_WIDTH`.
- 127-133: `ThreadViewEvent::RunAttempts`.
- 208-210 and 435: `attempt_models`.
- 707-716: fan-out in submit.
- 1028-1032: third argument of `add_palette`.
- 1169-1172: `PaletteAction::Attempts`.
- 1243: `MenuAnchor::Attempts`.
- 1253: `Menu::AttemptModel(_)` in `close_menu`.
- 1314-1368: `set_attempt_count`, `open_attempt_model`, `attempt_model_name`.
- Keep `in_repository` (`refresh_local_branch` uses it); fix its doc comment at 203-204.

**`thread_view/palettes.rs`**
- 7-9, 18, 27: `Menu::Attempts`, `Menu::AttemptModel`, `MenuAnchor::Attempts`.
- 46-47: `PaletteAction::Attempts`.
- 166-171 and 186-197: `attempts` parameter and "Parallel attempts" row of `add_palette`.

**`thread_view/render.rs`**: 964-1097, `render_attempts`.

**`thread_view/composer_controls.rs`**: 27-34, popups for the two attempt menus.

**`thread_view/effort.rs`**: about line 241, `render_model_menu(…, main: bool, …)`. The only `false` caller is `AttemptModel`, so the parameter becomes constant.

**`model_picker.rs:151`**: `with_effort`. After removal every `ThreadView` picker uses it, so it can be folded in (optional).

**`composer_menus.rs:219`**: `pub fn caption`. The only outside users are in `render_attempts`, so it can become private.

**`thread_details.rs` and `thread_details/lineage.rs`**: the "related threads" list is filled only from attempts, so all of it becomes dead.
- `thread_details.rs`: 137 and 158 (`Related` variants), 266 (`related` field), 286-292 (computed from `state.attempt`), 350-352, 379, 391, 446, 668.
- `lineage.rs`: 29-52, the related rows with the "Attempt X" label.

**`sidebar.rs:1084`**: only a test group name, "Attempts". Cosmetic.

## A3. Tests
- `compare_view.rs` (deleted with the file): `attempts_are_lettered_in_order`, `titles_and_branches_name_the_attempt`, `a_run_gathers_its_attempts_in_letter_order`, `a_group_holds_the_run_of_its_first_attempt`.
- `store.rs`: delete `threads_saved_without_an_attempt_load_as_single_threads`. Edit `round_trips_through_json` (lines 520-523).
- No other test calls the attempt code.

## A4. Docs
None. `README.md` and `docs/*.md` never mention it.

## A5. Dependencies and assets
None are used only by it. The icons `git-fork` and `git-branch`, `DiffView::totals`, `short_model_name`, `work_duration`, `format_cost`, `muted_button` and `spinner` all have other users.

## A6. Boundary and surprises
- **Worktree code the attempt code relies on, all kept:**
  - `git::{create_worktree, merge_worktree, discard_worktree}`
  - `Worktree` (including `base`) and `WorktreeOptions`
  - `ThreadState.worktree` and `creating_worktree`
  - `add_thread_entity` and `forget_thread`
  - `DiffView::new(dir, base)`
- **Old state:** `store.rs` has no `deny_unknown_fields`, so a saved `"attempt"` key is ignored. Those threads stay as worktree threads in their named group.
- **Overlap with the access-picker removal:** `run_attempts` copies `state.access` (worktrees.rs 173 and 198).
- **"attempt" elsewhere means retries or ID collisions, so leave it alone:** `micro-agent`, `micro-types`, `micro-tui`, `micro-cli`, `micro-commands` (`UnknownAttempt`), `micro-runtime`, `micro-session`, `micro-extensions`, `micro-testkit`, `micro-provider`.
- **The same applies inside `micro-app`:** `transcript.rs`, `thread.rs:1223`, `thread_view/work_log.rs`, `engine/history.rs`, `usage.rs:647`.

# Feature B: local models (llama.cpp)

## B1. Delete entirely
- `crates/micro-provider/src/llama_cpp/` (`mod.rs`, `config.rs`, `huggingface.rs`)
- `crates/micro-cli/src/llama.rs`
- `docs/llama-cpp.md`

## B2. Edit

**CLI (`crates/micro-cli/src/`)**
- `lib.rs:4`: `pub mod llama;`.
- `main.rs`: `llama` in the import at line 3; `Command::Llama` (257-261); `enum LlamaAction` (264-290); dispatch arm (780-794).
- `subcommands.rs:564`: `merge_llama_cpp` call in `models()`.

**Runtime (`crates/micro-runtime/src/`)**
- `runtime.rs:466`: `merge_llama_cpp` call at startup.
- `runtime.rs:1099`: its re-export.
- `runtime/context.rs:725-756`: `LLAMA_CPP_LISTING_TIMEOUT` and `merge_llama_cpp`.

**Provider (`crates/micro-provider/src/`)**
- `lib.rs:13`: `pub mod llama_cpp;`.
- `runtime.rs:130-132`: keyless short-circuit in `has_credential`.
- `runtime.rs:158-160`: keyless branch in `credential`.
- `registry.rs:73`: `WireApi::LlamaCppClassify` in the `NotForChat` arm.
- `classify.rs`:
  - 1-3: module doc.
  - 38-40: dispatch arm.
  - 265 to about 886: `pub(crate) mod llama`, up to the outer `#[cfg(test)] mod tests`.
  - 18-20: `HashMap`, `Mutex`, `OnceLock` appear to serve only that module (its label cache).

**Models (`crates/micro-models/src/`)**
- `catalog.rs:38-40,52`: `WireApi::LlamaCppClassify` and its `model_type` arm.
- `catalog.rs:420`: `Catalog::remove_provider`; its only caller is `merge_llama_cpp`.
- `wire_json.rs:22`: `"llama-cpp-classify"`.

**Commands**
- `crates/micro-commands/src/model.rs:34`: `|| llama_cpp::is_keyless(…)` in `reachable`. Fix the doc comment above it.

**Not present:** there are no llama slash commands, no `micro-app` settings UI, no bundled catalog entries (models come only from the live router), no `providers.json` entry, and no CI, workflow or script steps.

## B3. Tests
- `llama_cpp/mod.rs` (deleted): `a_server_url_is_reduced_to_its_root`, `the_context_window_comes_from_the_best_source_at_hand`, `only_models_a_request_can_reach_are_selectable`, `a_router_model_is_a_chat_model_and_a_classifier`, `download_progress_adds_up_every_file`, `running_context_windows_are_remembered_between_runs`.
- `llama_cpp/huggingface.rs` (deleted): `a_quantization_is_read_from_a_file_name`.
- `classify.rs`, inside `mod llama`: `a_question_is_shown_with_the_state_twice_and_its_options_labeled`, `a_choice_needs_at_least_two_options`, `temperature_softens_the_distribution_without_changing_the_answer`, `a_score_is_the_expected_level`, `the_server_root_drops_the_openai_path`.
- `crates/micro-provider/tests/typed_models.rs`: delete `a_llama_cpp_model_classifies_from_label_probabilities` (210-308) and `the_llama_cpp_router_lists_and_loads_models` (310-372). Edit the module doc (line 1) and the `LlamaClient` import (line 9), and drop any imports that become unused. The image, System One and availability tests stay.
- **Keep:** the outer `classify.rs` tests `a_bool_question_is_sent_as_a_noul` and `a_cloudflare_run_…`.

## B4. Docs
- `README.md:49` (feature bullet) and `:150` (link)
- `docs/README.md:23`
- `docs/SUMMARY.md:19`
- `docs/providers.md:107`: the last sentence of "Live model listings". Keep the "Add a local or compatible endpoint" section (Ollama).
- `docs/models.md:47`: the "every model on a llama.cpp router is also a classifier" clause. Line 66 describes `temperature` (see B6).
- `docs/cli-reference.md:131-142`: the "### llama.cpp" section.
- `docs/configuration.md:20` (`llama-cpp.json`) and `:37` (`llama-cpp-context.json`)
- `book/` is generated output, not source.

## B5. Dependencies and assets
No Cargo dependency or asset is used only by llama.cpp; `reqwest`, `serde`, `serde_json` and `tokio` are all shared. The `ollama`, `huggingface` and `meta-llama` icons in `micro-app` are unrelated. The Hugging Face chat provider (`providers.json`, `HF_TOKEN`, `generate-models.ts`) is a separate feature and stays. Only `llama_cpp/huggingface.rs` (GGUF search) goes.

The environment variables `LLAMA_BASE_URL` and `LLAMA_API_KEY` disappear. So do the reads of `HF_TOKEN_PATH` and `HF_HOME` in `huggingface.rs`.

## B6. Shared code and surprises
- **Classifiers:** the only shared points are:
  - the `match model.api` in `classify()`
  - `crate::request::post_json`, which `images.rs` and System One also use
  - the shared types `ClassifierContext`, `ClassifierQuestion`, `ClassifierAnswer`, `ClassifierResult`, `Ordered`
  - `ModelType::Classifier`
- **`ClassifyOptions.temperature`:** only the llama path reads it. After removal, `options` in `classify()` is unused and would fail clippy. The type is still used by `ModelRuntime::classify`, `micro-runtime/src/codemode_models.rs:133` and `model_registry.rs:114`. Either keep it as `_options`, or remove it everywhere along with `docs/models.md:66`.
- **Custom `base_url` providers (Ollama):** they share no llama.cpp module code. They use `WireApi::OpenaiCompletions` with `Catalog::apply_overrides`. The one behaviour tied to llama.cpp is `is_keyless`, which matches only the provider id `"llama.cpp"`. A hand-written `models.json` provider with that id would now need a key.
- **Stale config risk:** a `models.json` containing `"api": "llama-cpp-classify"` would no longer deserialize once the variant is gone, so `apply_overrides` fails on the whole file. That conflicts with the spec's "config with removed keys loads without error". Ignoring unknown keys does not cover an unknown enum value, so this needs a decision.
- **Desktop app:** it has no llama code, but it gets local models implicitly through the runtime startup merge (`runtime.rs:466`). Removing that call covers the app.
- **Virtual models:** the clause next to `is_keyless` in `micro-commands/src/model.rs` belongs to virtual models, which go with extensions, not with this stage.

