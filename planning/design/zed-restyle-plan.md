# Plan: restyle micro-app to look like Zed

This is a handoff plan for an agent with no prior context. It restyles the macOS desktop app in `crates/micro-app` so it looks and feels like the Zed editor: compact, dense, flat. **The layout does not change.** Every region stays where it is; only sizes, spacing, type, colour roles and component styling change.

Read [zed-ade-study.md](zed-ade-study.md) first. It holds every Zed measurement this plan uses, each with a file and line in Zed's source. When this plan says "Zed's value", the number is in the study.

## Context

micro-app is a GPUI app (gpui 0.3.0 from crates.io, Rust 1.100.0). Its entry point is `crates/micro-app/src/lib.rs`; the window root is `Workspace` (`src/workspace.rs`, rendered in `src/workspace/render.rs`). Shared styling lives in `src/theme.rs` (+ `src/theme/`) and shared widgets in `src/components.rs` (+ `src/components/`).

Zed's full source is on disk at `~/.cargo/git/checkouts/zed-a70e2ad075855582/2117a37`. Its `ui` crate (`crates/ui/src/`) is the reference implementation for every primitive below; read the matching Zed file before writing each one. Do not add Zed's crates as dependencies: they are built against Zed's monorepo gpui, not gpui 0.3.0.

The regions that keep their place:

| Region | Code |
|---|---|
| Workspace header (title bar row) | `src/workspace/workspace_header.rs` |
| Thread sidebar (left) | `src/sidebar.rs`, `src/sidebar/*` |
| Thread view (centre): transcript, work log, composer | `src/thread_view.rs`, `src/thread_view/*`, `src/composer.rs` |
| Surface panel (right): diff, files, browser, devices | `src/workspace/surface_panel.rs`, `src/workspace/surface_panel/*`, `src/diff_view*`, `src/browser_panel*`, `src/device_panel*` |
| Terminal drawer (bottom) | `src/workspace/render.rs`, `src/terminal_view.rs` |
| Thread details card | `src/thread_details*`, `src/workspace/thread_details_layout.rs` |
| Menus, popovers, pickers | `src/components.rs`, `src/composer_menus.rs`, `src/picker.rs`, `src/model_picker*`, `src/session_picker.rs` |
| Settings page | `src/settings_page.rs`, `src/settings_page/*` |

## Ground rules

These come from the repo owner's standing instructions. They are not optional.

- Address the owner as "Bossman".
- **Never use git to restore or undo files** (`checkout`, `restore`, `reset`). Fix your own mistakes with edits. Commit or push only when asked.
- Make the smallest change that reaches the goal. Do not refactor, rename or clean up anything the restyle does not need. Note unrelated problems at the end instead of fixing them.
- Code and comments are evergreen: no "new", "improved", "old", "previously", and no comments describing the change. Never delete a comment unless it is provably false (a comment that names a value you changed is now false: update it).
- No section-divider comments (`// ======`). All imports at the top of the file.
- Match the surrounding code's style. Rust only here; if any JS tooling comes up, use bun, never npm.
- Do not run or restart dev servers. Launching the desktop app to take screenshots (below) is part of this task and is allowed.
- Real, complete implementations only: no mocks, stubs or TODOs.

## Before you start

1. **Wait for the refactor.** Another agent is doing a large refactor in this checkout. Do not start until Bossman confirms it has landed. Afterwards, file and line references in this plan and the study may have moved: search by name, not by line.
2. **Confirm the build is green.** From the repo root:
   ```bash
   cargo build -p micro-app --features dev-control
   ```
3. **Record the test baseline.** Some micro-app tests already fail for reasons unrelated to this work (model-selection tests that read the machine's real sign-in store, and three layout tests). Record exactly which fail before touching anything, so you never confuse them with your own regressions:
   ```bash
   cargo test -p micro-app --features dev-control --lib 2>&1 | grep -E "FAILED|test result"
   ```
4. **Take baseline screenshots** with the protocol below: the main window, the settings page, a menu, the model picker, the surface panel with a diff, the terminal drawer.

## Screenshot protocol

The app has a built-in control channel (`src/dev_control.rs`) that renders the window straight to PNG, with no screen-recording permission needed.

```bash
mkdir -p /tmp/micro-ctl
HARNESS_CONTROL_DIR=/tmp/micro-ctl ./target/debug/micro-app &
```

Write commands, one per line, to `/tmp/micro-ctl/cmd`; results appear in `/tmp/micro-ctl/out` and images as `/tmp/micro-ctl/<name>.png`:

```text
shot main
key cmd-,
wait 500
shot settings
key escape
click 640 780
```

`dev_control.rs` also has `device …` and `browser …` commands for the surface panel (`browser open about:blank`, `browser float`). Kill the app by the PID you started when done. Compare each phase's screenshots against the baseline and against the Zed values in the study.

## Target decisions

Use these values unless Bossman says otherwise. They are deliberately written down so the phases stay consistent.

| Decision | Value | Why |
|---|---|---|
| Rem | `window.set_rem_size(ui_font_size)` | Zed's model: everything scales with the font size |
| `ui_font_size` default | keep 14 (range 12–18) | Bossman's existing setting; Zed uses 16 |
| Density | add `UiDensity` Compact / Default / Comfortable, default **Default** | Zed's three-step table |
| UI font | IBM Plex Sans (already bundled in `assets/app/fonts/ibm-plex-sans`, registered by `assets::load_fonts`) | it is Zed's UI font |
| Code font | unchanged (JetBrainsMono Nerd Font) | out of scope |
| Theme files | unchanged; read more of their existing Zed keys | bundled themes are already in Zed's format |
| Layout | unchanged | Bossman's decision |

## Phase 1: tokens

**Goal:** one place for every size, so later phases only swap literals for tokens.

1. **Rem.** Set the rem size from `ui_font_size` for every window, and update it when the setting changes. Find where `SettingsStore` changes are observed (`src/settings.rs`) and where windows open (`src/lib.rs`, floating windows in `src/browser_panel/floating.rs` and `src/device_panel/floating.rs`).
2. **Density.** `src/settings.rs` has `enum Density { Compact, Comfortable }` (default Comfortable), read only in `src/thread_view/render.rs` to halve transcript padding. Rename it `UiDensity`, add `Default`, make `Default` the default, and keep the thread-view behaviour working through the spacing tokens. Leave `thread_details`'s own unrelated `Density` enum alone. Expose the setting in the Appearance settings section next to the font size.
3. **Spacing.** Add `src/theme/spacing.rs` with Zed's `DynamicSpacing` table: tokens `Base00`…`Base48` holding (compact, default, comfortable) px values at a 16px rem, returned as `Rems` (value / 16) for the current `UiDensity`. Port the table exactly from Zed's `crates/ui/src/styles/spacing.rs:29-44` and `crates/ui_macros/src/dynamic_spacing.rs` (single `n` expands to `(n-4, n, n+4)`). A plain `fn rems(self, cx: &App) -> Rems` and `fn px(self, cx: &App) -> Pixels` is enough; no macro needed.
4. **Sizes.** Add `src/theme/sizes.rs`:
   - `LabelSize` Large 16 / Default 14 / Small 12 / XSmall 10, as rems.
   - `IconSize` Indicator 10 / XSmall 12 / Small 14 / Medium 16, as rems.
   - `ButtonSize` Large 32 / Medium 28 / Default 22 / Compact 18 / None 16, as rems.
   - Radii: `RADIUS_XS` 2, `RADIUS_SM` 4, `RADIUS_MD` 6, `RADIUS_LG` 8 (as rems: 0.125/0.25/0.375/0.5). micro-app's `RADIUS_LG` is 10 and `RADIUS_XL` 12 today: change `RADIUS_LG` to 8 and replace `RADIUS_XL` uses with `RADIUS_LG`.
   - Chrome heights: `TITLE_BAR_HEIGHT` = max(1.75 rem, 34px); `TAB_BAR_HEIGHT` / `PANEL_HEADER_HEIGHT` = Base32.
   - Remove `TEXT_DEFAULT`, `TEXT_SMALL`, `ICON_SMALL`, `ICON_XSMALL` from `src/theme.rs` once their uses move to `LabelSize` / `IconSize` (do this in phase 2–4 as each file is touched; delete the constants when the last use is gone).
5. **Elevation.** Add `src/theme/elevation.rs` with Zed's two shadows (ElevatedSurface and ModalSurface, light and dark alphas from `crates/ui/src/styles/elevation.rs:45-79`) and an `elevated(level, theme)` helper that applies `elevated_surface` background, `RADIUS_LG`, a 1px `border_variant` border and the shadow. Replace `components::elevated_shadow()`.
6. **Colour roles.** Add to `Theme` the roles micro-app lacks, read from the Zed keys its theme files already contain (`src/theme/palettes.rs` and the theme loader in `src/theme.rs`): `panel_background` (`panel.background`), `tab_bar_background` (`tab_bar.background`), `tab_active_background` (`tab.active_background`), `tab_inactive_background` (`tab.inactive_background`), `ghost_element_active` (`ghost_element.active`), `border_focused` (`border.focused`), `scrollbar_thumb` (`scrollbar.thumb.background`). Give each a fallback derived from existing roles for themes that omit the key, following how the loader already falls back.
7. **Font.** Point `theme::UI_FONT_FAMILY` at `"IBM Plex Sans"`. The bundle has Regular and SemiBold only; there are about 100 `FontWeight::MEDIUM` / `SEMIBOLD` / `BOLD` uses. Check in a screenshot how MEDIUM renders; if it falls back badly, map MEDIUM to SEMIBOLD in one shared helper rather than at each call site.

**Done when:** the app builds, tests match the baseline, the UI renders in IBM Plex Sans, and changing `ui_font_size` or density in settings visibly rescales anything that already uses rems.

## Phase 2: primitives

**Goal:** Zed's base components, built on the phase 1 tokens, in `src/components/`. Each takes the theme and sizes from tokens only: no raw `px()` inside them except 1px borders.

Read the Zed source for each before writing it (paths under Zed's `crates/ui/src/components/`).

| Primitive | Zed source | Key behaviour |
|---|---|---|
| `Button` | `button/button.rs`, `button/button_like.rs` | `ButtonSize` heights, `RADIUS_SM`, padding Base04 (Base08 for Large/Medium), styles Subtle (ghost, default) / Filled / Outlined / Transparent / Tinted, optional icon and keybinding, disabled and toggled states |
| `IconButton` | `button/icon_button.rs` | square or wide, `IconSize::Medium` default, muted icon, toggle state |
| `Label` helpers | `label/label.rs`, `label/label_like.rs` | `LabelSize`, colour (default / muted / accent / disabled), line-height 1 for UI labels |
| `ListItem` | `list/list_item.rs` | Dense (default, no vertical padding) / ExtraDense / Sparse, Base06 inner padding, inset variant, indent 12px per level, start and end slots, end slot on hover, ghost hover / active / selected |
| `ListHeader`, `ListSeparator`, `ListSubHeader` | `list/*` | 28px header, 1px `border_variant` separator with Base06 margins |
| `Tab`, `TabBar` | `tab.rs`, `tab_bar.rs` | 32px; active tab merges into content (side borders, no bottom border); close button on hover; start-slot dot indicator |
| `ContextMenu` | `context_menu.rs` | `elevated(ElevatedSurface)`, min width 200, inset Dense rows, icon + label + right-aligned keybinding, separators, headers, toggle rows with an invisible check, keyboard navigation (up, down, home, end, enter, escape) |
| `Tooltip` | `tooltip.rs` | `elevated`, `py_1 px_2`, title + keybinding, max width 288px, 500ms delay |
| `KeyBinding` | `keybinding.rs` | macOS modifier glyphs, keys Base04 apart, muted, no bordered keycaps |
| `Switch`, `Checkbox` | `toggle.rs` | 32×20 track with 12px thumb; 16px box with 2px radius |
| `Divider` | `divider.rs` | 1px, `border` / `border_variant` |
| `Indicator` | `indicator.rs` | 6px dot |

Then make the existing helpers delegate to these, so call sites keep working while later phases migrate them: `components::button`, `muted_button`, `primary_button`, `icon_button`, `tooltip`, `menu_surface`, `menu_item`, `menu_separator`, `menu_caption`, `menu_choice`, and `components/control.rs` (`outline_button`, `toolbar_button`, `input_frame`, the toggle). When a helper has no remaining distinct purpose, migrate its callers and delete it.

**Done when:** every primitive exists and is used by at least one real call site; the shared helpers render through them; screenshots show Zed-style buttons, menus and tooltips; tests match the baseline. Add GPUI tests for the primitives' measurable behaviour (row heights per spacing variant, tab active borders, menu keyboard navigation), following how existing tests in `src/` use `TestAppContext` and `debug_bounds`.

## Phase 3: window chrome

**Goal:** Zed's chrome metrics on micro-app's existing regions. Targets (details in the study's "Window chrome" table):

| Region | Today | Target |
|---|---|---|
| Workspace header | 52px (`theme::TITLEBAR_HEIGHT`), 28–32px buttons, breadcrumb pills | `TITLE_BAR_HEIGHT` (34px), `ButtonSize::Default` icon buttons, 12px labels, same contents |
| Traffic lights | at (12, 19), `TRAFFIC_LIGHT_PADDING` 78 | vertically centred in 34px; keep 78px inset |
| Sidebar header / footer | 48px / 32px rows | `PANEL_HEADER_HEIGHT` (32px) |
| Surface panel tab bar | 52px, 24px pill tabs | `TabBar` + `Tab` (32px) |
| Terminal drawer header | 30px | `PANEL_HEADER_HEIGHT` |
| Region backgrounds | mixed | header: `title_bar`; sidebar, surface panel, drawer: `panel_background`; thread view: `editor_background` |
| Dividers and resize | hairlines + 16px resize rail (`workspace/render.rs`) | 1px `border` lines; 6px invisible resize handles straddling the edge; double-click resets the size |

Update the many places that derive offsets from `TITLEBAR_HEIGHT`, `TRAFFIC_LIGHT_PADDING`, `PANEL_CONTROLS_WIDTH` and the header constants in `workspace_header.rs` (`HEADER_BUTTON_SIZE`, `SIDEBAR_COLLAPSED_CHROME_WIDTH`, …) and `components/window_popover.rs`. Existing layout tests pin some of these values (for example `workspace_header` and `panel_motion` tests): update their expected values to the new design, and say so in your report.

**Done when:** screenshots show a 34px header and 32px panel headers and tab bars with 1px dividers; dragging the window, resizing panels and the narrow-window (< 640px, ≤ 980px) layouts still work; tests match the baseline except for intentionally updated values.

## Phase 4: content

Work region by region, replacing raw `px()` and `text_size(px(..))` literals with tokens as you go. Measure progress with:

```bash
grep -rc "px(" crates/micro-app/src --include=*.rs | sort -t: -k2 -n -r | head -20
```

1. **Sidebar rows** (`sidebar/rows.rs`, `sidebar.rs`): 78px cards become Dense `ListItem` rows (one line: icon, title, right-aligned time and status), folder and group headers become `ListHeader` / 31px group rows, the 2×14 accent bar becomes the selected ghost background plus a 2px right border when focused (Zed's `thread_item.rs`). The existing row-height tests (78 / 36 / 54) must be updated to the new heights. Keep every feature: pinning, groups, folders, unread and running states, subagent badges, drag and drop.
2. **Transcript** (`thread_view/render.rs`, `rows.rs`): follow Zed's agent panel (study, "The agent panel"). User message: card on `editor_background`, 1px `border`, `RADIUS_MD`, `py_3 px_2`. Assistant message: plain text, no card. Row spacing from tokens; the density setting drives it.
3. **Work log and tool calls** (`thread_view/work_log.rs`, `tool_details*`, `subagent_link.rs`): one-line rows at 13px with Small muted icons and a hover-only chevron; cards only for edits, terminal output and approvals, with `RADIUS_MD`, an 80% border (dashed when failed or cancelled), and expanded content indented behind a 1px left rule.
4. **Composer** (`thread_view/composer_controls.rs`, `composer.rs`, `thread_view.rs` constants): keep it where it is, but restyle to Zed's: `RADIUS_MD` instead of 10, `editor_background`, footer row of `ButtonSize::Default` controls, Small-label model and mode selectors instead of 11.5px monospace pills, Filled accent send button that becomes a Tinted error Stop while running.
5. **Menus and pickers** (`composer_menus.rs`, `picker.rs`, `model_picker*`, `session_picker.rs`, settings dropdowns in `settings_page/widgets.rs`): `ContextMenu` for menus; pickers as `ModalSurface` 34rem wide, max 24rem tall, 36px query row with a divider, Sparse rows, accent-coloured match highlights, footer with 12px keybindings. Keep `window_popover` positioning, updated for the new header height.
6. **Surface panel content** (`diff_view*`, `workspace/surface_panel/files.rs`, `browser_panel.rs`, `device_panel*`): toolbars at `PANEL_HEADER_HEIGHT`, `ListItem` rows for the file tree with 1px indent guides, `IconButton`s.
7. **Thread details card** (`thread_details*`): `elevated` surface, `ListItem` rows, Small labels.
8. **Notifications and toasts** (`notifications.rs`, `toast.rs`): Zed's placement and `ModalSurface` cards.
9. **Scrollbars**, where micro-app draws its own: 6px rounded thumb, autohide after 1s.

**Done when:** each region matches the study in screenshots; all features still work (click through them in the app); tests match the baseline except intentionally updated values.

## Phase 5: settings page and the rest

Restyle `settings_page.rs` and `settings_page/*`: nav items as `ListItem`, form rows with Base12/Base16 spacing, `Switch` and `Checkbox` from phase 2, `KeyBinding` instead of bordered keycaps in the keybindings section, `Button` and `ContextMenu` for dropdowns. Then sweep the remaining views (`plugin/render/*`, `usage.rs`, `automations*`, `device_setup.rs`, `confirm.rs`) the same way.

**Done when:** `grep "px(" … | sort` shows raw literals only for 1px borders and genuinely fixed geometry (terminal grid, device bezels, image sizes); every `text_size` uses `LabelSize` or the code font size.

## Verification, every phase

Run from the repo root and compare against the baseline:

```bash
cargo build -p micro-app --features dev-control
cargo clippy -p micro-app --all-targets --features dev-control
cargo test -p micro-app --features dev-control --lib
```

Clippy must add no warnings in files you touched. Then take the screenshot set and check it against the previous phase and the study. Check both a light and a dark theme, and `ui_font_size` at 12 and 18.

## Risks

- **Rem change.** Switching the rem from gpui's default 16 to `ui_font_size` (14) shrinks anything already written in rems or with Tailwind helpers (`p_2`, `gap_1`, …) by 12.5%. Audit those in phase 1 and fix any that must stay fixed.
- **Font metrics.** IBM Plex Sans is wider than the system font: truncation widths (`max_w` on titles and breadcrumbs) and pinned test values may need adjusting.
- **Pinned layout tests.** Several tests assert exact pixel positions. Updating their expected values is expected; changing what they test is not.
- **Concurrent edits.** If another agent is still working in the checkout, its edits can break your build. Do not touch files outside the restyle to work around that; report it.

## Report back

At the end of each phase, tell Bossman: what now looks different (with screenshots), the test result against the baseline (and any expected values you updated, with the reason), and anything you noticed but did not fix.
