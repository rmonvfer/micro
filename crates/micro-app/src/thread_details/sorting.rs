use crate::{
    components::{icon, reveal},
    theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize},
};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use gpui::{
    anchored, deferred, div, point, prelude::*, px, AnyElement, Bounds, ClickEvent, Context,
    CursorStyle, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, Role, Window,
};

use super::{controls::DetailsSection, Density, ThreadDetails};
use crate::{
    settings::{Settings, SettingsStore},
    theme::{self, Theme},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    Workspace,
    Changes,
    Activity,
}

impl Group {
    fn key(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Changes => "changes",
            Self::Activity => "activity",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace",
            Self::Changes => "Changes",
            Self::Activity => "Activity",
        }
    }

    pub(super) fn collapsed(self, cx: &gpui::App) -> bool {
        SettingsStore::get(cx)
            .thread_details_collapsed_sections
            .contains(self.key())
    }
}

macro_rules! block_ids {
    ($(($variant:ident, $key:literal, $label:literal, $group:expr)),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
        pub(super) enum BlockId { $($variant),+ }
        impl BlockId {
            const DEFAULT: &'static [Self] = &[$(Self::$variant),+];
            fn key(self) -> &'static str { match self { $(Self::$variant => $key),+ } }
            fn label(self) -> &'static str { match self { $(Self::$variant => $label),+ } }
            fn group(self) -> Option<Group> { match self { $(Self::$variant => $group),+ } }
        }
    };
}

block_ids![
    (
        Environment,
        "environment",
        "Environment and worktree",
        Some(Group::Workspace)
    ),
    (OpenIn, "openIn", "Open in editor", Some(Group::Workspace)),
    (
        Scripts,
        "scripts",
        "Project scripts",
        Some(Group::Workspace)
    ),
    (
        Branch,
        "branch",
        "Branch and pull request",
        Some(Group::Workspace)
    ),
    (Git, "git", "Git actions", Some(Group::Changes)),
    (
        Repositories,
        "repositories",
        "Repositories",
        Some(Group::Workspace)
    ),
    (Agent, "agent", "Current agent", Some(Group::Activity)),
    (Terminals, "terminals", "Terminals", Some(Group::Activity)),
    (Servers, "servers", "Servers", Some(Group::Activity)),
    (
        Automations,
        "automations",
        "Automations",
        Some(Group::Activity)
    ),
    (
        Relationships,
        "relationships",
        "Lineage and side chats",
        Some(Group::Activity)
    ),
    (Tasks, "tasks", "Agent tasks", Some(Group::Activity)),
    (Usage, "usage", "Usage limits", None),
    (Context, "context", "Context window", None),
    (MachineLoad, "machineLoad", "Machine load", None),
];

impl BlockId {
    fn resolve(saved: &[String]) -> Vec<Self> {
        let mut order = Vec::with_capacity(Self::DEFAULT.len());
        for key in saved {
            if let Some(id) = Self::DEFAULT.iter().copied().find(|id| id.key() == key)
                && !order.contains(&id)
            {
                order.push(id);
            }
        }
        let mut after = 0;
        for &id in Self::DEFAULT {
            after = match order.iter().position(|&item| item == id) {
                Some(index) => index + 1,
                None => {
                    order.insert(after, id);
                    after + 1
                }
            };
        }
        order
    }

    fn move_to(self, target: Self, settings: &mut Settings) {
        if self == target {
            return;
        }
        let mut order = Self::resolve(&settings.thread_details_order);
        if self.group().is_some() && self.group() == target.group() {
            let from = order.iter().position(|&item| item == self).unwrap();
            let to = order.iter().position(|&item| item == target).unwrap();
            order.remove(from);
            order.insert(to, self);
        } else {
            let mut sections: Vec<Vec<Self>> = Vec::new();
            for id in order {
                let group = id.group();
                if let Some(section) = sections
                    .iter_mut()
                    .find(|section| group.is_some() && section[0].group() == group)
                {
                    section.push(id);
                } else {
                    sections.push(vec![id]);
                }
            }
            let from = sections
                .iter()
                .position(|unit| unit.contains(&self))
                .unwrap();
            let to = sections
                .iter()
                .position(|unit| unit.contains(&target))
                .unwrap();
            let moved = sections.remove(from);
            sections.insert(to, moved);
            order = sections.into_iter().flatten().collect();
        }
        settings.thread_details_order = if order == Self::DEFAULT {
            Vec::new()
        } else {
            order.into_iter().map(|id| id.key().to_owned()).collect()
        };
    }
}

pub(super) fn customized(settings: &Settings) -> bool {
    BlockId::resolve(&settings.thread_details_order) != BlockId::DEFAULT
}

struct BlockContent {
    id: BlockId,
    sections: Vec<DetailsSection>,
}

pub(super) struct CardUnit {
    group: Option<Group>,
    blocks: Vec<BlockContent>,
}

impl CardUnit {
    pub(super) fn ordered(sections: Vec<(BlockId, DetailsSection)>, saved: &[String]) -> Vec<Self> {
        let mut by_id = BTreeMap::<BlockId, Vec<DetailsSection>>::new();
        for (id, section) in sections {
            if !section.rows.is_empty() {
                by_id.entry(id).or_default().push(section);
            }
        }
        let mut units: Vec<Self> = Vec::new();
        for id in BlockId::resolve(saved) {
            let Some(sections) = by_id.remove(&id) else {
                continue;
            };
            let block = BlockContent { id, sections };
            let group = id.group();
            if let Some(unit) = units
                .iter_mut()
                .find(|unit| group.is_some() && unit.group == group)
            {
                unit.blocks.push(block);
            } else {
                units.push(Self {
                    group,
                    blocks: vec![block],
                });
            }
        }
        units
    }

    pub(super) fn fitting_height(&self, theme: &Theme, cx: &gpui::App) -> Pixels {
        let sections = self.blocks.iter().flat_map(|b| &b.sections);
        let Some(group) = self.group else {
            return sections.map(|section| section.fitting_height(theme)).sum();
        };
        let header = ButtonSize::Medium.rems().to_pixels(theme.ui_rem_size)
            + theme
                .spacing(DynamicSpacing::Base04)
                .to_pixels(theme.ui_rem_size)
                * 2.;
        if group.collapsed(cx) {
            return header;
        }
        if group == Group::Activity {
            return header
                + sections
                    .map(|section| section.fitting_height(theme))
                    .sum::<Pixels>();
        }
        let rows = sections.map(|section| section.rows.len()).sum::<usize>();
        let padding = theme
            .spacing(DynamicSpacing::Base08)
            .to_pixels(theme.ui_rem_size);
        header + padding + ButtonSize::Medium.rems().to_pixels(theme.ui_rem_size) * rows as f32
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = BlockId> + '_ {
        self.blocks.iter().map(|block| block.id)
    }

    pub(super) fn render(
        self,
        separated: bool,
        density: Density,
        view: &ThreadDetails,
        theme: &Theme,
        cx: &Context<ThreadDetails>,
    ) -> AnyElement {
        let grouped = self.group.is_some();
        let show_section_titles = self.group.is_none_or(|group| group == Group::Activity);
        let collapsed = self.group.is_some_and(|group| group.collapsed(cx));
        let header = self.group.map(|group| {
            let key = group.key();
            let hover = theme.control_hover();
            let header_padding = theme.spacing(DynamicSpacing::Base04);
            let label_padding = if group == Group::Activity {
                theme.spacing(DynamicSpacing::Base08) - header_padding
            } else {
                header_padding
            };
            div()
                .debug_selector(move || format!("details-header-{key}"))
                .p(header_padding)
                .child(
                    div()
                        .id(format!("details-section-{key}"))
                        .debug_selector(move || format!("details-section-{key}"))
                        .role(Role::Button)
                        .tab_index(0)
                        .aria_label(group.label())
                        .aria_expanded(!collapsed)
                        .flex()
                        .items_center()
                        .gap(theme.spacing(DynamicSpacing::Base06))
                        .h(ButtonSize::Medium.rems())
                        .px(label_padding)
                        .rounded(theme::sizes::RADIUS_SM)
                        .text_size(LabelSize::Small.rems())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .focus_visible(move |style| style.bg(hover))
                        .on_click(cx.listener(move |view, _: &ClickEvent, _, cx| {
                            SettingsStore::update(cx, |settings| {
                                if !settings.thread_details_collapsed_sections.remove(key) {
                                    settings
                                        .thread_details_collapsed_sections
                                        .insert(key.to_owned());
                                }
                            });
                            view.menu = None;
                            view.sorting.cancel();
                            cx.notify();
                        }))
                        .child(icon(
                            if collapsed {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            IconSize::XSmall.rems(),
                            theme.text_muted,
                        ))
                        .child(
                            div()
                                .debug_selector(move || format!("details-header-label-{key}"))
                                .child(group.label()),
                        ),
                )
        });
        if collapsed {
            return div()
                .when(separated, |unit| {
                    unit.border_t_1().border_color(theme.hairline())
                })
                .children(header)
                .into_any_element();
        }
        let body = div()
            .min_w_0()
            .flex()
            .flex_col()
            .when(grouped && !show_section_titles, |unit| {
                unit.px(theme.spacing(DynamicSpacing::Base08))
                    .pb(theme.spacing(DynamicSpacing::Base08))
            })
            .children(self.blocks.into_iter().map(|block| {
                let body = if !show_section_titles {
                    div()
                        .flex()
                        .flex_col()
                        .children(block.sections.into_iter().flat_map(|section| section.rows))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .children(
                            block
                                .sections
                                .into_iter()
                                .enumerate()
                                .map(|(index, section)| section.render(index != 0, theme)),
                        )
                        .into_any_element()
                };
                view.sortable_block(block.id, density, body, theme, cx)
            }));
        let body = if let Some(group) = self.group {
            reveal(format!("details-section-content-{}", group.key()), body, cx)
        } else {
            body.into_any_element()
        };
        div()
            .flex()
            .flex_none()
            .flex_col()
            .when(separated, |unit| {
                unit.border_t_1().border_color(theme.hairline())
            })
            .children(header)
            .child(body)
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct PointerDrag {
    start: Point<Pixels>,
    current: Point<Pixels>,
    bounds: Bounds<Pixels>,
    activated: bool,
}

#[derive(Clone, Copy)]
struct MoveState {
    source: BlockId,
    target: BlockId,
    pointer: Option<PointerDrag>,
}

pub(super) struct BlockSorting {
    visible: Vec<BlockId>,
    bounds: Rc<RefCell<BTreeMap<BlockId, Bounds<Pixels>>>>,
    grips: BTreeMap<BlockId, FocusHandle>,
    active: Option<MoveState>,
}

impl BlockSorting {
    pub(super) fn new(cx: &Context<ThreadDetails>) -> Self {
        Self {
            visible: Vec::new(),
            bounds: Default::default(),
            grips: BlockId::DEFAULT
                .iter()
                .map(|&id| (id, cx.focus_handle()))
                .collect(),
            active: None,
        }
    }

    pub(super) fn set_visible(&mut self, units: &[CardUnit], cx: &gpui::App) {
        self.visible = units
            .iter()
            .filter(|unit| unit.group.is_none_or(|group| !group.collapsed(cx)))
            .flat_map(CardUnit::ids)
            .collect();
        if self
            .active
            .is_some_and(|s| !self.visible.contains(&s.source) || !self.visible.contains(&s.target))
        {
            self.active = None;
        }
    }

    pub(super) fn cancel(&mut self) {
        self.active = None;
    }

    pub(super) fn active(&self) -> bool {
        self.active.is_some()
    }
}

fn grip(theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(theme.spacing(DynamicSpacing::Base02))
        .children((0..3).map(|_| {
            div()
                .flex()
                .gap(theme.spacing(DynamicSpacing::Base02))
                .children((0..2).map(|_| {
                    div()
                        .size(gpui::rems(0.125))
                        .rounded_full()
                        .bg(theme.text_muted)
                }))
        }))
}

impl ThreadDetails {
    fn sortable_block(
        &self,
        id: BlockId,
        density: Density,
        content: AnyElement,
        theme: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let grouped = id.group().is_some_and(|group| group != Group::Activity);
        let compact = matches!(id, BlockId::Usage | BlockId::Context | BlockId::MachineLoad)
            || (id == BlockId::Tasks && density != Density::Full);
        let group = format!("thread-details-block-{}", id.key());
        let target = self
            .sorting
            .active
            .filter(|s| s.pointer.is_none_or(|p| p.activated));
        let dragging = target.is_some_and(|s| s.source == id);
        let marker = target
            .filter(|s| s.target == id && s.source != id)
            .map(|s| {
                self.sorting.visible.iter().position(|&i| i == s.source)
                    < self.sorting.visible.iter().position(|&i| i == id)
            });
        let tracked = self.sorting.bounds.clone();
        let key = id.key();
        // Section and row padding form the gutter. Grouped blocks already sit
        // inside the section inset, so their handles extend into that padding.
        let inset = theme
            .spacing(DynamicSpacing::Base08)
            .to_pixels(theme.ui_rem_size);
        let gutter = (inset * 2.).max(theme.ui_rem_size);
        let agent = id == BlockId::Agent;
        let handle = div()
            .id(format!("details-grip-{key}"))
            .debug_selector(move || format!("details-grip-{key}"))
            .track_focus(&self.sorting.grips[&id])
            .tab_index(0)
            .role(Role::Button)
            .aria_label(format!("Move {}", id.label()))
            .aria_description("Press Space or Enter to pick up. Use the arrow keys to move, Space or Enter to drop, and Escape to cancel.")
            .aria_toggled(dragging.into())
            .aria_position_in_set(self.sorting.visible.iter().position(|&block| block == id).unwrap_or_default() + 1)
            .aria_size_of_set(self.sorting.visible.len())
            .absolute()
            .left(if grouped { -inset } else { px(0.) })
            .top(if grouped || agent { px(0.) } else { inset })
            .when(agent, |handle| handle.left(inset).bg(theme.elevated_surface))
            .w(if agent { IconSize::XSmall.px(theme) } else { gutter })
            .h(if agent {ButtonSize::Compact.rems()} else if compact {ButtonSize::Default.rems()} else {ButtonSize::Medium.rems()})
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::sizes::RADIUS_SM)
            .cursor(CursorStyle::OpenHand)
            .opacity(if dragging { 1. } else { 0. })
            .group_hover(group.clone(), |style| style.opacity(1.))
            .focus_visible(|style| style.opacity(1.))
            .on_key_down(cx.listener(move |view, event, window, cx| {
                view.sort_key(id, event, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                view.begin_pointer_move(id, event.position, window, cx);
            }))
            .child(grip(theme));
        div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    tracked.borrow_mut().insert(id, *bounds);
                }
            })
            .id(group.clone())
            .group(group)
            .relative()
            .min_w_0()
            .debug_selector(move || format!("details-block-{key}"))
            .child(
                div()
                    .min_w_0()
                    .when(!agent, |body| body.pl(gutter - inset * 2.))
                    .when(dragging, |body| body.opacity(0.4))
                    .child(content),
            )
            .child(handle)
            .when_some(marker, |block, after| {
                block.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .right(px(8.))
                        .h(px(2.))
                        .rounded(theme::sizes::RADIUS_SM)
                        .bg(theme.text_accent)
                        .debug_selector(move || format!("details-drop-{key}"))
                        .when(after, |line| line.bottom(px(-1.)))
                        .when(!after, |line| line.top(px(-1.))),
                )
            })
            .into_any_element()
    }

    fn begin_pointer_move(
        &mut self,
        id: BlockId,
        start: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(bounds) = self.sorting.bounds.borrow().get(&id).copied() {
            self.sorting.active = Some(MoveState {
                source: id,
                target: id,
                pointer: Some(PointerDrag {
                    start,
                    current: start,
                    bounds,
                    activated: false,
                }),
            });
            window.focus(&self.sorting.grips[&id], cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn sort_key(
        &mut self,
        id: BlockId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (event.keystroke.key.as_str(), self.sorting.active) {
            ("space" | "enter", None) => {
                self.sorting.active = Some(MoveState {
                    source: id,
                    target: id,
                    pointer: None,
                })
            }
            ("escape", Some(_)) => self.sorting.cancel(),
            ("tab", Some(_)) => {
                self.sorting.cancel();
                cx.notify();
                return;
            }
            ("space" | "enter", Some(moving)) if moving.pointer.is_none() => {
                self.finish_move(window, cx)
            }
            (key @ ("up" | "down"), Some(mut moving)) if moving.pointer.is_none() => {
                let Some(index) = self
                    .sorting
                    .visible
                    .iter()
                    .position(|&id| id == moving.target)
                else {
                    return;
                };
                let index = if key == "up" {
                    index.saturating_sub(1)
                } else {
                    (index + 1).min(self.sorting.visible.len() - 1)
                };
                moving.target = self.sorting.visible[index];
                self.sorting.active = Some(moving);
                if let Some(bounds) = self.sorting.bounds.borrow().get(&moving.target) {
                    let viewport = self.scroll.bounds();
                    let delta = if bounds.top() < viewport.top() {
                        viewport.top() - bounds.top()
                    } else if bounds.bottom() > viewport.bottom() {
                        viewport.bottom() - bounds.bottom()
                    } else {
                        px(0.)
                    };
                    self.scroll
                        .set_offset(self.scroll.offset() + point(px(0.), delta));
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    fn pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(moving) = self.sorting.active.as_mut() else {
            return;
        };
        let Some(pointer) = moving.pointer.as_mut() else {
            return;
        };
        pointer.current = position;
        let delta = position - pointer.start;
        if !pointer.activated && delta.x.abs().max(delta.y.abs()) < px(4.) {
            return;
        }
        pointer.activated = true;
        let viewport = self.scroll.bounds();
        let center = (pointer.bounds.center().y + delta.y).clamp(viewport.top(), viewport.bottom());
        let bounds = self.sorting.bounds.borrow();
        if let Some(target) = self
            .sorting
            .visible
            .iter()
            .filter_map(|id| {
                bounds
                    .get(id)
                    .map(|rect| (*id, (rect.center().y - center).abs()))
            })
            .min_by_key(|(_, distance)| *distance)
        {
            moving.target = target.0;
        }
        cx.notify();
    }

    fn finish_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(moving) = self.sorting.active.take() {
            if moving.pointer.is_none_or(|pointer| pointer.activated)
                && moving.source != moving.target
            {
                SettingsStore::update(cx, |settings| {
                    moving.source.move_to(moving.target, settings)
                });
            }
            window.focus(&self.sorting.grips[&moving.source], cx);
        }
        cx.notify();
    }

    pub(super) fn scroll_while_dragging(&mut self, window: &Window, cx: &Context<Self>) {
        let Some(pointer) = self
            .sorting
            .active
            .and_then(|moving| moving.pointer)
            .filter(|pointer| pointer.activated)
        else {
            return;
        };
        let viewport = self.scroll.bounds();
        let edge = px(32.).min(viewport.size.height / 4.);
        let y = pointer.current.y.clamp(viewport.top(), viewport.bottom());
        let delta = if y < viewport.top() + edge {
            (viewport.top() + edge - y) * 0.4
        } else if y > viewport.bottom() - edge {
            (viewport.bottom() - edge - y) * 0.4
        } else {
            return;
        };
        let offset = self.scroll.offset();
        let next = (offset.y + delta).clamp(-self.scroll.max_offset().y, px(0.));
        if next == offset.y {
            return;
        }
        self.scroll.set_offset(point(offset.x, next));
        let owner = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = owner.update(cx, |view, cx| {
                if let Some(pointer) = view.sorting.active.and_then(|state| state.pointer) {
                    view.pointer_move(pointer.current, cx);
                }
            });
        });
    }

    pub(super) fn sorting_overlay(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let moving = self.sorting.active?;
        let pointer = moving.pointer?;
        let viewport = self.scroll.bounds();
        let top = (pointer.bounds.top() + pointer.current.y - pointer.start.y).clamp(
            viewport.top(),
            (viewport.bottom() - px(32.)).max(viewport.top()),
        );
        let shield = div()
            .id("thread-details-drag")
            .w(self.viewport.width)
            .h(self.viewport.height)
            .occlude()
            .cursor(CursorStyle::ClosedHand)
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                view.pointer_move(event.position, cx)
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, event: &gpui::MouseUpEvent, window, cx| {
                    view.pointer_move(event.position, cx);
                    view.finish_move(window, cx);
                    cx.stop_propagation();
                }),
            )
            .when(pointer.activated, |shield| {
                shield.child(
                    div()
                        .absolute()
                        .left(pointer.bounds.left())
                        .top(top)
                        .flex()
                        .h(ButtonSize::Medium.rems())
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .gap(theme.spacing(DynamicSpacing::Base08))
                        .items_center()
                        .rounded(theme::sizes::RADIUS_MD)
                        .border_1()
                        .border_color(theme.hairline())
                        .bg(theme.menu_surface())
                        .shadow(crate::theme::Elevation::ElevatedSurface.shadow(theme))
                        .child(grip(theme))
                        .child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .child(moving.source.label()),
                        ),
                )
            });
        Some(
            deferred(anchored().position(point(px(0.), px(0.))).child(shield))
                .with_priority(3)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::{automations, store::ThreadState, thread::Thread};
    #[cfg(feature = "dev-control")]
    use gpui::{Modifiers, TestAppContext};
    #[cfg(feature = "dev-control")]
    use std::{fs, path::Path};

    #[test]
    fn stored_order_recovers_missing_neighbors_and_deduplicates_known_blocks() {
        let saved = ["openIn", "unknown", "openIn", "environment"].map(str::to_owned);
        let order = BlockId::resolve(&saved);
        assert_eq!(order.len(), BlockId::DEFAULT.len());
        assert_eq!(order.first(), Some(&BlockId::OpenIn));
        assert_eq!(order[1], BlockId::Scripts);
        assert_eq!(order.last(), Some(&BlockId::Environment));
        let mut settings = Settings::default();
        BlockId::OpenIn.move_to(BlockId::Environment, &mut settings);
        assert_eq!(
            &settings.thread_details_order[..2],
            &["openIn", "environment"]
        );
        BlockId::Environment.move_to(BlockId::OpenIn, &mut settings);
        assert!(settings.thread_details_order.is_empty());
    }

    #[cfg(feature = "dev-control")]
    fn card_app(settings: &Path) -> TestAppContext {
        let app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(settings.into(), cx);
            theme::init(cx);
            automations::init(cx);
        });
        app
    }

    #[cfg(feature = "dev-control")]
    fn card(path: &Path, window: &mut Window, cx: &mut Context<ThreadDetails>) -> ThreadDetails {
        let thread = cx.new(|_| Thread::new(path.into(), ThreadState::new("Sorting", None)));
        ThreadDetails::new(thread, window, cx)
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn native_grips_drag_cancel_keyboard_reorder_and_reopen_from_disk() {
        let project = tempfile::tempdir().unwrap();
        git2::Repository::init(project.path()).unwrap();
        let settings = project.path().join("settings.json");
        let mut app = card_app(&settings);
        let (details, cx) = app.add_window_view(|window, cx| card(project.path(), window, cx));
        cx.simulate_resize(gpui::size(px(280.), px(600.)));
        cx.run_until_parked();
        let source = cx.debug_bounds("details-grip-scripts").unwrap().center();
        let target = cx
            .debug_bounds("details-block-environment")
            .unwrap()
            .center();
        assert!(source.y > target.y);
        cx.simulate_mouse_down(source, MouseButton::Left, Modifiers::default());
        let near = source + point(px(0.), px(2.));
        cx.simulate_mouse_move(near, MouseButton::Left, Modifiers::default());
        assert!(cx.debug_bounds("details-drop-environment").is_none());
        cx.simulate_mouse_move(target, MouseButton::Left, Modifiers::default());
        assert!(cx.debug_bounds("details-drop-environment").is_some());
        assert_eq!(
            cx.debug_bounds("details-grip-scripts").unwrap().center(),
            source
        );
        cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::default());
        let source = cx.debug_bounds("details-grip-scripts").unwrap().center();
        let environment = cx
            .debug_bounds("details-block-environment")
            .unwrap()
            .center();
        assert!(source.y < environment.y);
        let saved: Settings = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert_eq!(
            &saved.thread_details_order[..3],
            &["scripts", "environment", "openIn"]
        );

        cx.simulate_keystrokes("space down escape");
        assert_eq!(
            cx.debug_bounds("details-grip-scripts").unwrap().center(),
            source
        );
        assert!(!details.read_with(cx, |view, _| view.sorting.active()));
        cx.simulate_keystrokes("space down enter");
        assert!(cx.debug_bounds("details-grip-scripts").unwrap().center().y > source.y);

        let mut reopened = card_app(&settings);
        let (_, second) = reopened.add_window_view(|window, cx| card(project.path(), window, cx));
        second.run_until_parked();
        let script = second
            .debug_bounds("details-grip-scripts")
            .unwrap()
            .center();
        let environment = second
            .debug_bounds("details-block-environment")
            .unwrap()
            .center();
        let editor = second
            .debug_bounds("details-block-openIn")
            .unwrap()
            .center();
        assert!(environment.y < script.y && script.y < editor.y);
        second.simulate_mouse_down(script, MouseButton::Left, Modifiers::default());
        second.simulate_mouse_move(editor, MouseButton::Left, Modifiers::default());
        second.simulate_mouse_up(editor, MouseButton::Left, Modifiers::default());
        let saved: Settings = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert!(saved.thread_details_order.is_empty());

        second.simulate_keystrokes("space down enter");
        let branch = second.debug_bounds("details-block-branch").unwrap();
        let script = second.debug_bounds("details-block-scripts").unwrap();
        assert!(script.top() >= branch.bottom());
        second.simulate_mouse_down(script.center(), MouseButton::Right, Modifiers::default());
        second.simulate_mouse_up(script.center(), MouseButton::Right, Modifiers::default());
        let reset = second.debug_bounds("thread-reset-details").unwrap();
        second.simulate_click(reset.center(), Modifiers::default());
        let saved: Settings = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
        assert!(saved.thread_details_order.is_empty());
        assert!(
            second
                .debug_bounds("details-block-scripts")
                .unwrap()
                .bottom()
                <= second.debug_bounds("details-block-branch").unwrap().top()
        );
    }
}
