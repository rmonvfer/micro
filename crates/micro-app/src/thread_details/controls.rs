use super::{Action, Menu, ThreadDetails};
use crate::components::TruncateText;
use crate::theme::{ButtonSize, DynamicSpacing, IconSize, LabelSize};
use crate::{
    components::{icon, icon_button, tooltip},
    theme::{self, Theme},
};
use gpui::{
    anchored, deferred, div, prelude::*, px, relative, Anchor, AnyElement, ClickEvent, Context,
    Div, FontWeight, Hsla, SharedString,
};

pub(super) struct DetailRow {
    id: SharedString,
    icon: &'static str,
    label: String,
    action: Action,
    trailing: Option<String>,
    changes: Option<(usize, usize)>,
    dropdown: Option<Menu>,
    hint: Option<String>,
}
impl DetailRow {
    pub(super) fn new(
        id: impl Into<SharedString>,
        icon: &'static str,
        label: impl Into<String>,
        action: Action,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            action,
            trailing: None,
            changes: None,
            dropdown: None,
            hint: None,
        }
    }
    pub(super) fn trailing(mut self, label: impl Into<String>) -> Self {
        self.trailing = Some(label.into());
        self
    }
    pub(super) fn changes(mut self, added: usize, deleted: usize) -> Self {
        self.changes = Some((added, deleted));
        self
    }
    pub(super) fn dropdown(mut self, menu: Menu) -> Self {
        self.dropdown = Some(menu);
        self
    }
    pub(super) fn hint(mut self, label: impl Into<String>) -> Self {
        self.hint = Some(label.into());
        self
    }
    pub(super) fn render(self, theme: &Theme, cx: &Context<ThreadDetails>) -> AnyElement {
        let hover = theme.control_hover();
        let action = self.action;
        let alternate = match &action {
            Action::Child(id, _) => Some(Action::Child(id.clone(), true)),
            Action::SideChat(thread, _) => Some(Action::SideChat(thread.clone(), true)),
            _ => None,
        };
        let id = self.id.clone();
        let accessible_name = self.changes.map_or_else(
            || self.label.clone(),
            |(added, deleted)| format!("{}, {added} additions, {deleted} deletions", self.label),
        );
        let debug_id = self.id.clone();
        let button = crate::components::ListItem::new(self.id)
            .render(theme)
            .debug_selector(move || debug_id.to_string())
            .role(gpui::Role::Button)
            .tab_index(0)
            .aria_label(SharedString::from(accessible_name))
            .focus_visible(move |s| s.bg(hover))
            .flex()
            .h(ButtonSize::Medium.rems())
            .min_w_0()
            .flex_1()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base08))
            .rounded(theme::sizes::RADIUS_MD)
            .cursor_pointer()
            .when_some(alternate.clone(), |button, action| {
                button.on_mouse_up(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.action(action.clone(), window, cx);
                    }),
                )
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let action = if event.modifiers().secondary(cx) {
                    alternate.as_ref().unwrap_or(&action)
                } else {
                    &action
                };
                if matches!(action, Action::Menu(Menu::Customize)) {
                    this.context_at = Some(event.position());
                }
                this.action(action.clone(), window, cx)
            }))
            .child(icon(
                self.icon,
                IconSize::Medium.px(theme),
                theme.text_muted,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate_text()
                    .text_size(LabelSize::Small.rems())
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.label),
            )
            .children(self.trailing.map(|t| {
                div()
                    .flex_none()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .child(t)
            }))
            .children(self.changes.map(|(added, deleted)| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .text_size(LabelSize::Small.rems())
                    .font_family(crate::theme::FONT_FAMILY)
                    .child(
                        div()
                            .text_color(if added > 0 {
                                theme.status.success
                            } else {
                                theme.text_muted
                            })
                            .child(format!("+{added}")),
                    )
                    .child(
                        div()
                            .text_color(if deleted > 0 {
                                theme.status.error
                            } else {
                                theme.text_muted
                            })
                            .child(format!("−{deleted}")),
                    )
            }))
            .when_some(self.hint, |row, hint| row.tooltip(tooltip(hint)));
        div()
            .flex()
            .min_w_0()
            .items_center()
            .child(button)
            .children(self.dropdown.map(|menu| {
                icon_button(format!("{}-options", id), "chevron-down", theme)
                    .size(ButtonSize::Default.rems())
                    .tooltip(tooltip("More options"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.action(Action::Menu(menu), window, cx)
                    }))
            }))
            .into_any_element()
    }
}

pub(super) struct DetailsSection {
    title: Option<String>,
    pub(super) rows: Vec<AnyElement>,
    fitting_rows: Option<usize>,
    row_height: gpui::Rems,
    padding_y: DynamicSpacing,
}
impl DetailsSection {
    pub(super) fn new(title: Option<&str>, rows: Vec<AnyElement>) -> Self {
        Self {
            title: title.map(str::to_owned),
            rows,
            fitting_rows: None,
            row_height: ButtonSize::Medium.rems(),
            padding_y: DynamicSpacing::Base08,
        }
    }
    pub(super) fn fitting_rows(mut self, count: usize) -> Self {
        self.fitting_rows = Some(count);
        self
    }
    pub(super) fn activity(row: AnyElement, theme: &Theme) -> Self {
        Self {
            row_height: ButtonSize::Compact.rems() * 2. + theme.spacing(DynamicSpacing::Base08),
            padding_y: DynamicSpacing::Base00,
            ..Self::new(None, vec![row])
        }
    }
    pub(super) fn meters(rows: Vec<AnyElement>) -> Self {
        Self {
            row_height: ButtonSize::Default.rems(),
            ..Self::new(None, rows)
        }
    }
    pub(super) fn fitting_height(&self, theme: &Theme) -> gpui::Pixels {
        if self.rows.is_empty() || self.fitting_rows == Some(0) {
            return px(0.);
        }
        let rows = self.fitting_rows.unwrap_or(self.rows.len());
        let padding = theme.spacing(self.padding_y).to_pixels(theme.ui_rem_size);
        let title = if self.title.is_some() {
            theme
                .spacing(theme::PANEL_HEADER_HEIGHT)
                .to_pixels(theme.ui_rem_size)
                + theme
                    .spacing(DynamicSpacing::Base04)
                    .to_pixels(theme.ui_rem_size)
        } else {
            px(0.)
        };
        padding * 2. + title + self.row_height.to_pixels(theme.ui_rem_size) * rows as f32
    }
    pub(super) fn render(self, divider: bool, theme: &Theme) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .flex_col()
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(self.padding_y))
            .when(divider, |s| s.border_t_1().border_color(theme.hairline()))
            .children(self.title.map(|t| {
                div()
                    .flex()
                    .h(theme.spacing(theme::PANEL_HEADER_HEIGHT))
                    .items_center()
                    .px(theme.spacing(DynamicSpacing::Base08))
                    .mb(theme.spacing(DynamicSpacing::Base04))
                    .text_size(LabelSize::Small.rems())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(t)
            }))
            .children(self.rows)
            .into_any_element()
    }
}

pub(super) fn caption(text: impl Into<String>, theme: &Theme) -> AnyElement {
    div()
        .px(theme.spacing(DynamicSpacing::Base08))
        .py(theme.spacing(DynamicSpacing::Base04))
        .text_size(LabelSize::Small.rems())
        .text_color(theme.text_muted)
        .child(text.into())
        .into_any_element()
}

pub(super) struct UsageRow {
    label: &'static str,
    fraction: Option<f32>,
    value: String,
    hint: String,
    opens_usage: bool,
    allowance: Option<AllowanceHint>,
}

struct AllowanceHint {
    id: &'static str,
    tick: Option<f32>,
    pace: Option<&'static str>,
    reset: Option<String>,
}

impl AllowanceHint {
    fn hover_card(&self, value: &str, color: Hsla, theme: &Theme) -> Div {
        div()
            .debug_selector(|| "quota-hover-card".into())
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base02))
            .px(theme.spacing(DynamicSpacing::Base08))
            .py(theme.spacing(DynamicSpacing::Base08))
            .max_w(px(224.))
            .rounded(theme::sizes::RADIUS_MD)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.menu_surface())
            .shadow(crate::theme::Elevation::ElevatedSurface.shadow(theme))
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text_muted)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(theme.spacing(DynamicSpacing::Base04))
                    .pb(theme.spacing(DynamicSpacing::Base02))
                    .text_size(LabelSize::Small.rems())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(div().text_color(color).child(value.to_owned()))
                    .child("quota left"),
            )
            .children(self.pace.map(|pace| div().child(pace)))
            .children(self.reset.as_ref().map(|reset| div().child(reset.clone())))
    }
}

impl UsageRow {
    pub(super) fn new(label: &'static str, fraction: Option<f32>, value: String) -> Self {
        Self {
            label,
            fraction: fraction.map(|value| value.clamp(0., 1.)),
            value,
            hint: String::new(),
            opens_usage: false,
            allowance: None,
        }
    }
    pub(super) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }
    pub(super) fn open_usage(mut self) -> Self {
        self.opens_usage = true;
        self
    }
    pub(super) fn allowance(
        mut self,
        id: &'static str,
        tick: Option<f32>,
        pace: Option<&'static str>,
        reset: Option<String>,
    ) -> Self {
        self.allowance = Some(AllowanceHint {
            id,
            tick,
            pace,
            reset,
        });
        self
    }
    pub(super) fn section(
        rows: Vec<Self>,
        hovered_allowance: Option<&'static str>,
        theme: &Theme,
        window: &gpui::Window,
        cx: &Context<ThreadDetails>,
    ) -> DetailsSection {
        let measure = |text: &str, weight| {
            let style = gpui::TextStyle {
                font_family: crate::theme::UI_FONT_FAMILY.into(),
                font_weight: weight,
                ..Default::default()
            };
            window
                .text_system()
                .layout_line(
                    text,
                    LabelSize::Small.rems().to_pixels(window.rem_size()),
                    &[style.to_run(text.len())],
                    None,
                )
                .width
                .ceil()
        };
        let label_width = rows
            .iter()
            .map(|row| measure(row.label, FontWeight::NORMAL))
            .max()
            .unwrap_or_default();
        let value_width = rows
            .iter()
            .filter(|row| row.fraction.is_some())
            .map(|row| measure(&row.value, FontWeight::MEDIUM))
            .max()
            .unwrap_or_default();
        DetailsSection::meters(
            rows.into_iter()
                .map(|row| row.render(label_width, value_width, hovered_allowance, theme, cx))
                .collect(),
        )
    }

    fn render(
        self,
        label_width: gpui::Pixels,
        value_width: gpui::Pixels,
        hovered_allowance: Option<&'static str>,
        theme: &Theme,
        cx: &Context<ThreadDetails>,
    ) -> AnyElement {
        let color = match self.fraction {
            Some(left) if self.allowance.is_some() && left <= 0.1 => theme.status.error,
            Some(left) if self.allowance.is_some() && left <= 0.2 => theme.status.warning,
            Some(_) if self.allowance.is_some() => theme.text.opacity(0.8),
            _ => theme.text_muted,
        };
        let hover = theme.control_hover();
        let active = theme.control_active();
        let label = self.label;
        let allowance = self.allowance.as_ref();
        let id = allowance.map_or(label, |hint| hint.id);
        let accessible_name = if allowance.is_some() {
            format!("{label}, {} quota left", self.value)
        } else {
            format!("{label}, {}", self.value)
        };
        let hover_card = allowance
            .filter(|_| hovered_allowance == Some(id))
            .map(|hint| hint.hover_card(&self.value, color, theme));
        let row = div()
            .id(format!("thread-meter-{id}"))
            .debug_selector(move || format!("thread-meter-{label}"))
            .aria_label(accessible_name)
            .tab_index(0)
            .h(ButtonSize::Default.rems())
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base12))
            .px(theme.spacing(DynamicSpacing::Base08))
            .rounded(theme::sizes::RADIUS_MD)
            .text_size(LabelSize::Small.rems())
            .text_color(theme.text_muted)
            .hover(move |style| style.bg(hover))
            .active(move |style| style.bg(active))
            .focus_visible(move |style| style.bg(hover))
            .child(div().w(label_width).min_w_0().flex_none().child(label))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .debug_selector(move || format!("thread-meter-track-{label}"))
                    .when_some(self.fraction, |track, fraction| {
                        track
                            .relative()
                            .h(px(3.))
                            .rounded_full()
                            .bg(theme.text_muted.opacity(0.25))
                            .when(fraction > 0., |bar| {
                                bar.child(
                                    div()
                                        .h_full()
                                        .min_w(px(6.))
                                        .w(relative(fraction))
                                        .rounded_full()
                                        .bg(color),
                                )
                            })
                            .when_some(allowance.and_then(|hint| hint.tick), |bar, tick| {
                                bar.child(
                                    div()
                                        .absolute()
                                        .left(relative(tick))
                                        .ml(px(-0.5))
                                        .top(px(-3.))
                                        .w(px(1.))
                                        .h(px(9.))
                                        .bg(theme.text.opacity(0.75)),
                                )
                            })
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .when(self.fraction.is_some(), |value| value.w(value_width))
                    .text_right()
                    .text_color(color)
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.value),
            );
        let row = if let Some(hint) = allowance {
            let description = hint
                .pace
                .into_iter()
                .chain(hint.reset.as_deref())
                .chain(["Opens usage"])
                .collect::<Vec<_>>()
                .join(". ");
            row.aria_description(description).on_hover(cx.listener(
                move |details, hovered: &bool, _, cx| {
                    if *hovered {
                        details.hovered_allowance = Some(id);
                        cx.notify();
                    } else if details.hovered_allowance == Some(id) {
                        details.hovered_allowance = None;
                        cx.notify();
                    }
                },
            ))
        } else {
            row.when(!self.hint.is_empty(), |row| row.tooltip(tooltip(self.hint)))
        };
        let row = row.when(self.opens_usage, |row| {
            row.role(gpui::Role::Link).cursor_pointer().on_click(
                cx.listener(|details, _, window, cx| details.action(Action::Usage, window, cx)),
            )
        });
        if let Some(card) = hover_card {
            row.relative()
                .child(
                    div().absolute().top(relative(0.5)).right_0().child(
                        // The inset clears half the row plus a gap, even if the card flips up.
                        deferred(
                            anchored()
                                .anchor(Anchor::TopRight)
                                .child(div().py(theme.spacing(DynamicSpacing::Base16)).child(card)),
                        )
                        .with_priority(3),
                    ),
                )
                .into_any_element()
        } else {
            row.into_any_element()
        }
    }
}
