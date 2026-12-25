# Zed as an ADE: design study

This study measures Zed's interface from its source (Zed at rev `2117a37`, the revision micro-app built against before gpui went standalone) and maps it onto micro-app. Every Zed number below was read from the code; paths are relative to Zed's `crates/` folder. micro-app numbers are relative to `crates/micro-app/src`.

## What makes Zed look like Zed

Zed reads as compact because of five habits, not because of any single component.

1. **One rem, one scale.** Every size is a rem derived from `ui_font_size` (16 by default), and spacing comes from one table (`DynamicSpacing`) with compact, default and comfortable values. Change the font size or the density and the whole window rescales together.
2. **Short, uniform rows.** The title bar is 34px, tabs and panel headers are 32px, buttons are 22px, list rows are one line of text with no vertical padding. Almost nothing is taller than 32px.
3. **Flat chrome, 1px lines.** Regions are separated by 1px borders, never by gaps, shadows or cards. Resize handles are invisible 6px hit areas. Only floating things (menus, pickers, tooltips, notifications) get a shadow.
4. **Three surface tones.** Title bar and status bar share `background`; panels, tab bars and inactive tabs share `surface`; the editor and the active tab share `editor_background`. The active tab visually merges into the content below it.
5. **Ghost controls.** Buttons have no fill until hovered (`ghost_element_hover`); icons are 14–16px and muted; labels are 12–14px. Colour is reserved for state (accent, error, warning).

micro-app keeps its own layout. This study takes Zed's look (density, tokens, chrome and components) and applies it to the regions micro-app already has.

## Tokens

### Spacing

`DynamicSpacing` (`ui/src/styles/spacing.rs:29-44`). A single number `n` expands to `(n-4, n, n+4)`. Values are px at a 16px rem.

| Token | Compact | Default | Comfortable |
|---|---|---|---|
| Base01 | 1 | 1 | 2 |
| Base02 | 1 | 2 | 4 |
| Base03 | 2 | 3 | 4 |
| Base04 | 2 | 4 | 6 |
| Base06 | 3 | 6 | 8 |
| Base08 | 4 | 8 | 10 |
| Base12 | 10 | 12 | 14 |
| Base16 | 14 | 16 | 18 |
| Base20 | 18 | 20 | 22 |
| Base24 | 20 | 24 | 28 |
| Base32 | 28 | 32 | 36 |

micro-app has no spacing scale: 2,551 raw `px(...)` calls, with 24, 28, 32 and 36 repeated as literals.

### Type, icons, heights, radii

| Scale | Zed | micro-app today |
|---|---|---|
| UI font | IBM Plex Sans (`.ZedSans`), 16 | `.SystemUIFont`, 14 (Plex is bundled but unused) |
| Code font | Lilex (`.ZedMono`), 15; agent text 12 | JetBrainsMono Nerd Font |
| Label sizes | 16 / 14 / 12 / 10 (`ui/src/styles/typography.rs:137-157`) | 14 / 12 tokens, plus 189 hardcoded `text_size` calls (11, 11.5, 13…) |
| Icon sizes | 10 / 12 / 14 / 16 (`ui/src/components/icon.rs:70-77`) | 12 / 14 tokens, 15 and 16 as literals |
| Button heights | 32 / 28 / **22** default / 18 / 16 (`button_like.rs:465-471`) | 28–32 |
| Button radius | 4 (`rounded_sm`) | 6 (`RADIUS_MD`) |
| Floating radius | 8 (`rounded_lg`) | 10 (`RADIUS_LG`) |
| Line height (UI) | 1.618 default, 1.0 for labels | 1.5–1.625 |

### Elevation

All floating surfaces use `elevated_surface_background`, an 8px radius, a 1px `border_variant` border and a level-specific shadow (`ui/src/traits/styled_ext.rs:6-12`, `ui/src/styles/elevation.rs:45-91`).

| Level | Used by | Shadow |
|---|---|---|
| Surface | panels | none |
| ElevatedSurface | menus, popovers, tooltips | 0 2 3 black 12%, plus 0 1 black 3% light / 6% dark |
| ModalSurface | pickers, modals, notifications | four layers: 0 2 3, 0 3 6, 0 6 12, 0 1 (4–12%) |

micro-app's single `elevated_shadow` (black 12%, y6, blur 16) is softer and deeper than either.

### Colour roles

Zed's theme exposes these roles; One Dark and One Light values are in `assets/themes/one/one.json:9-60, 428-480`.

| Role | One Dark | One Light | Where |
|---|---|---|---|
| `background` | #3b414d | #dcdcdd | title bar, status bar |
| `surface_background` | #2f343e | #ebebec | panels, tab bar, inactive tab |
| `editor_background` | #282c33 | #fafafa | content, active tab, toolbar |
| `elevated_surface_background` | #2f343e | #ebebec | menus, pickers |
| `ghost_element_hover` / `_active` | #363c46 / #454a56 | #dfdfe0 / #cacaca | button and row states |
| `border` / `border_variant` | #464b57 / #363c46 | #c9c9ca / #dfdfe0 | region lines / quieter lines |
| `border_focused` | #47679e | #7d82e8 | focus |
| `text` / `text_muted` / `text_placeholder` | #dce0e5 / #a9afbc / #878a98 | #242529 / #58585a / #7e8086 | |
| `text_accent` | #74ade8 | #5c78e2 | links, matches |

micro-app's `Theme` already has most of these (`surface`, `elevated_surface`, `title_bar`, `status_bar`, `border`, `border_variant`, `ghost_hover`, `ghost_selected`, `text*`, `editor_background`). The gaps are `tab_bar`, `tab_active`, `panel_background`, `ghost_element_active` and `border_focused`, plus replacing the derived `hairline()` / `control_*()` blends with authored roles.

## Window chrome

micro-app keeps its layout: the thread sidebar on the left, the thread view in the middle, the surface panel on the right and the terminal drawer below. This section applies Zed's chrome metrics to those existing regions.

| micro-app region | Today | Zed reference | Target |
|---|---|---|---|
| Title bar / workspace header | 52, buttons 28–32 | title bar 34, buttons 22 | 34, buttons 22 |
| Sidebar | 256 wide, rows 78 (36 compact) | threads sidebar 300, rows ~24–31 | 256 wide, rows ~24–31 |
| Sidebar header and footer | 48 / 32 rows | panel header 32 | 32 |
| Surface panel tab bar | 52, tabs 24 pills | tab bar 32, tabs 32 | 32, Zed tabs |
| Terminal drawer header | 30 | panel header 32 | 32 |
| Region dividers | hairlines plus 16px resize rail | 1px borders, 6px invisible handles | 1px borders, 6px handles |

### Title bar

Zed's is `max(1.75 rem, 34px)` tall (`ui/src/utils/constants.rs:17-25`), insets the traffic lights by 78px on macOS 26 (`:10`), and holds small 12px-label buttons: project picker, `/` separator, branch picker on the left; status and account on the right (`title_bar/src/title_bar.rs:309-410`). The whole bar drags the window; interactive groups stop propagation.

micro-app's is 52px with 28–32px buttons and breadcrumb pills (`theme.rs:41`, `workspace/workspace_header.rs:96-130`). Target: 34px with Zed's 22px buttons and 12px labels; the header keeps its current contents.

### Docks and panes

Zed draws docks on `panel_background` with a 1px border on the inner edge, 6px invisible resize handles that straddle the edge, and double-click to reset (`workspace/src/dock.rs:25, 1276-1352`). Pane splits are a 1px `pane_group_border` line with a 4px hit area (`workspace/src/pane_group.rs:22, 1161`). The bottom dock defaults to *contained*: it sits under the centre column, between the side docks (`assets/settings/default.json:94`).

micro-app's sidebar, surface panel and terminal drawer take the same treatment: panel background, a 1px border on the inner edge and a 6px invisible resize handle in place of the 16px rail.

### Tabs

A tab bar is 32px on `tab_bar_background` with start and end groups (6px padding, 4px gap, 1px dividers) around a horizontally scrolling strip (`ui/src/components/tab_bar.rs:100-148`). A tab has 4px padding, a 12px start slot and a 14px end slot (`ui/src/components/tab.rs:8-9, 79-174`).

- The active tab gets `tab_active_background`, `text`, side borders and no bottom border, so it merges into the content. Inactive tabs are `text_muted` on `tab_inactive_background` with a bottom border.
- The close button is a 16px `ButtonSize::None` icon button, visible on hover only (`workspace/src/pane.rs:3020-3030`). Middle-click closes.
- The start slot holds a dot indicator: accent when dirty, warning on conflict (`pane.rs:5043-5052`).
- Preview tabs are italic; pinned tabs sit before the scroll area.
- End buttons (new, split, zoom) show only when the pane is focused (`pane.rs:4316-4318`).

micro-app's surface-panel tabs are 24px pills with `RADIUS_MD` (`workspace/surface_panel/tabs_ui.rs:208-257`). Target: Zed's 32px tab bar and tabs, with the active tab merging into the panel below.

### Status bar

4px padding, 8px gap, `status_bar_background`, left and right groups with 4px gaps (`workspace/src/status_bar.rs:150-221`). It carries the dock toggle buttons: one 22px icon button per panel with a toggle state and count badge, grouped by dock and split by 1px dividers; right-click offers dock position (`workspace/src/dock.rs:1536-1583`). micro-app has no status bar and keeps it that way; the sidebar footer and the terminal drawer header take these metrics instead.

### Lists and trees

Zed's `ListItem` has no fixed height and no vertical padding by default (Dense): a row is one line of text plus a 1px border, about 24px. Inner padding is 6px horizontal, indent is 12px per level (project panel 20px), and hover, active and selected use the ghost colours with `rounded_sm` (`ui/src/components/list/list_item.rs:10-15, 304-470`). Indent guides are 1px lines (`ui/src/components/indent_guides.rs:145`). Focused rows show a 2px right border in `panel_focused_border`.

micro-app's sidebar thread rows are 78px cards (36px compact) with 8px margins and a 2×14 accent bar (`sidebar/rows.rs:774-835`). Zed's own thread history row is a single line with `py_1 px_1p5` and Small labels (`ui/src/components/ai/thread_item.rs:431-626`); group rows are 31px (`sidebar/src/sidebar.rs:2389-2392`).

## Floating UI

### Menus

`ContextMenu` is `elevation_2`, min width 200px, max height 75% of the viewport, with a 4px vertical list padding and no other container padding (`ui/src/components/context_menu.rs:2306-2323`). Items are inset `ListItem`s: 4px outer and 6px inner padding (10px from edge to text), Dense, icon and label 6px apart, keybinding right-aligned 16px after the label. Separators are 1px `border_variant` with 6px vertical margins; headers are 20px with a Small muted label. Toggle items reserve an invisible check so labels align. Submenus open beside the trigger with a 2px overlap and flip left when there is less than 200px. Keys: up, down, home, end, right and left for submenus, enter, cmd-enter, escape.

micro-app's menus use 28–30px rows, 14px text, a `RADIUS_LG` (10px) surface with 4px padding and 16px icons (`components.rs:133-172`, `composer_menus.rs:21-25, 338-361`). Target: Dense rows, 14px label, 14px muted icons, 8px radius, Zed's shadow.

### Pickers

The picker is a `ModalSurface` 34rem (544px) wide and at most 24rem (384px) tall, placed 80px from the top (`picker/src/picker.rs:45-46`, `workspace/src/modal_layer.rs:316-317`). The query row is 36px with 10px padding and a full-width divider below it. Rows are inset `ListItem`s with Sparse spacing (`py_1`); matches are coloured `text_accent`, not bolded. The footer has 6px padding, a top border, and buttons showing 12px keybindings (`picker/src/footer.rs:109-148`). The command palette is 38rem wide and humanises action names ("editor: go to definition").

micro-app's model picker is 360px wide with 32px rows and a 32px search field (`model_picker.rs:29-33`, `picker.rs:383-408`).

### Tooltips, keybindings, notifications, scrollbars

- **Tooltip:** `elevation_2`, `py_1 px_2`, 14px text, title and keybinding 16px apart, max width 288px, 500ms delay (`ui/src/components/tooltip.rs:197-233`).
- **Keybinding:** macOS modifiers drawn as icon glyphs (⌘ ⇧ ⌥ ⌃ ↩ ⎋), keys 4px apart with `rounded_xs`, muted (`ui/src/components/keybinding.rs:276-560`). micro-app's keycaps are bordered 21px chips (`settings_page/widgets.rs:295-303`).
- **Notifications:** bottom-right stack 12px from the edges, 448px wide, cards with 12px padding on `elevation_3` (`workspace/src/workspace.rs:6919-6928`). Toasts sit bottom-centre for 10s and pause on hover.
- **Scrollbars:** 6px fully rounded thumb in a 14px track, hidden after 1s and faded over 400ms (`ui/src/components/scrollbar.rs:22-27, 373-376`).

## The agent panel

Zed's own agent UI is the closest reference for micro-app's centre column.

- **Toolbar:** 32px, `tab_bar_background`, bottom border; agent icon and editable title on the left; new-thread, zoom and options as Small icon buttons on the right (`agent_ui/src/agent_panel.rs:6145-6236`). Content is capped at 850px and centred.
- **User message:** a card on `editor_background` with a 1px border, `rounded_md`, `py_3 px_2`; the border turns `border_focused` while editing (`agent_ui/src/conversation_view/thread_view.rs:6625-6690`).
- **Assistant message:** plain text, no card, `px_5 py_1p5`, `gap_3` (`:6785-6825`).
- **Tool calls:** one line by default (13px label, Small muted icon, chevron visible on hover). Edits, terminal calls and confirmations become cards: `rounded_md`, a 1px border at 80% (dashed when failed or cancelled), a header with 2px padding tinted 2.5% toward the foreground, and expanded content indented with a 1px left rule (`:8637-9133, 10557-11643`).
- **Composer:** flush with the panel, not a floating card: `py_2`, `editor_background`, a top border once there are messages; it grows from one line. The footer row holds context, follow and thinking toggles on the left; token usage, profile, mode and model selectors and a Filled accent send button on the right. Send becomes a red Stop while generating (`:4769-5875`).

micro-app's transcript (736px lane, 10px-radius bubbles, 24px work-log steps) and composer (floating 10px-radius card, 30px send button, 26px pills in 11.5px monospace) are close in structure; the differences are radius, padding, card-vs-flush composer and font.

## How to get there

Three routes, recommendation first.

1. **Port Zed's token system into micro-app (recommended).** Add `ui::spacing` (the `DynamicSpacing` table and a density setting), `ui::size` (label, icon, button, radius scales), Zed's elevation helpers and the missing colour roles to `theme.rs`. Then rebuild `components.rs` / `components/control.rs` around Zed's primitives: `Button`, `IconButton`, `ListItem`, `Tab`, `TabBar`, `ContextMenu`, `Tooltip`, `KeyBinding`. This keeps our code, matches Zed exactly, and replaces the raw `px()` calls view by view.
2. **Adopt `gpui-component` 1.1.0** (Longbridge). It targets gpui `=0.3.0` and has Zed-like components, but it pulls in `gpui-fast`, a gpui fork, which may conflict with the `gpui` we depend on, and its look is its own rather than Zed's.
3. **Vendor Zed's `ui` crate.** Not standalone: it depends on Zed's `theme`, `settings`, `menu` and `ui_macros`, all built against Zed's monorepo gpui rather than gpui 0.3.0.

The port lands in this order, each step shippable on its own. None of them changes the layout.

1. Tokens and theme roles; switch the UI font to the bundled IBM Plex Sans and the rem to `ui_font_size`.
2. Primitives: button, icon button, list item, tab, menu, tooltip, keybinding.
3. Window chrome: 34px header, 32px panel headers and tab bars, 1px borders, invisible resize handles.
4. Content: sidebar rows to Dense list items, transcript and composer to the agent-panel style, menus and pickers to Zed's metrics.
5. Settings page and the remaining views.

## Open decisions

- **Theme.** Keep micro-app's palettes and add the missing roles, or ship One Dark / One Light as the defaults.
- **Density.** Zed defaults to a 16px rem at default density; micro-app runs at 14px. Pick the rem and the default density together, since every token scales from both.
