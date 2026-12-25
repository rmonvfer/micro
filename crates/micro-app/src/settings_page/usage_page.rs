use std::collections::BTreeMap;

use super::{
    card, div, icon_button, loading_card, notice_card, px, relative, spinner, theme, tooltip,
    usage, usage_table, AnyElement, ButtonSize, ClickEvent, Context, DismissSettings, Div,
    DropdownItem, DynamicSpacing, IconSize, LabelSize, Load, SettingsPage, SettingsStore,
    SharedString, Theme, Totals, UsageReport, RADIUS_SM, USAGE_CHART_HEIGHT,
};
use gpui::{prelude::*, FontWeight, Hsla};

use crate::{components::TruncateText, theme::PANEL_HEADER_HEIGHT};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Breakdown {
    Model,
    Day,
    Session,
}

const PERIODS: &[(usize, &str)] = &[
    (1, "Today"),
    (7, "7 days"),
    (30, "30 days"),
    (90, "90 days"),
];

fn value(totals: &Totals, tokens: bool) -> f64 {
    if tokens {
        totals.tokens() as f64
    } else {
        totals.cost
    }
}

fn figure(totals: &Totals, tokens: bool) -> String {
    if tokens {
        usage::format_tokens(totals.tokens())
    } else {
        usage::format_cost(totals.cost)
    }
}

fn series_color(provider: &str, theme: &Theme) -> Hsla {
    match provider {
        "claude" | "anthropic" | "claude-code" => gpui::rgb(0xd97757).into(),
        "openai" | "openai-codex" | "codex" => theme.text,
        "google" | "gemini" => gpui::rgb(0x488ae9).into(),
        "openrouter" => gpui::rgb(0x8c74ca).into(),
        "tool" => theme.text_muted,
        _ => theme.text_accent,
    }
}

fn heading(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_size(LabelSize::Default.rems())
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text)
        .child(text)
}

impl SettingsPage {
    pub(super) fn render_usage_dialog(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("usage-page")
            .key_context("SettingsPage")
            .track_focus(&self.focus_handle)
            .on_action(
                cx.listener(|page, _: &DismissSettings, window, cx| page.dismiss(window, cx)),
            )
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::UI_FONT_FAMILY)
            .text_color(theme.text)
            .child(
                div()
                    .h(theme.spacing(PANEL_HEADER_HEIGHT))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base12))
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .child(heading("Usage", theme))
                    .when(self.viewport.width >= px(1024.), |header| {
                        header.child(self.render_usage_controls(theme, cx).flex_1())
                    })
                    .when(self.viewport.width < px(1024.), |header| {
                        header.child(div().flex_1())
                    })
                    .child(
                        icon_button("close-usage", "x", theme)
                            .tooltip(tooltip("Close usage"))
                            .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                                page.dismiss(window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("usage-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .mx_auto()
                            .w_full()
                            .max_w(px(1216.))
                            .p(theme.spacing(DynamicSpacing::Base24))
                            .flex()
                            .flex_col()
                            .gap(theme.spacing(DynamicSpacing::Base20))
                            .children(self.render_usage(theme, cx)),
                    ),
            )
    }

    pub(super) fn render_usage(&self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = SettingsStore::get(cx);
        let tokens = settings.usage_show_tokens;
        let days = settings.usage_window_days;
        let mut elements = Vec::new();
        if !self.usage_only || self.viewport.width < px(1024.) {
            elements.push(self.render_usage_controls(theme, cx).into_any_element());
        }
        if let Some(limits) = crate::thread_details::quota::cache(cx)
            .and_then(|cache| cache.read(cx).render_details(theme))
        {
            elements.push(
                card(theme)
                    .p(theme.spacing(DynamicSpacing::Base16))
                    .child(limits)
                    .into_any_element(),
            );
        }
        let report = match &self.usage {
            Some(Load::Ready(history)) => history.report(days, self.usage_provider.as_deref()),
            Some(Load::Failed(e)) => {
                elements.push(
                    notice_card("Usage could not be read", e.clone(), theme).into_any_element(),
                );
                return elements;
            }
            _ => {
                elements.push(loading_card("Reading sessions…", theme));
                return elements;
            }
        };
        let totals = report.last_days(days);
        elements.extend([
            self.render_usage_overview(&report, &totals, tokens, theme, cx)
                .into_any_element(),
            usage_totals(&totals, theme),
            self.render_usage_breakdown(&report, tokens, theme, cx),
        ]);
        elements
    }

    fn render_usage_controls(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let settings = SettingsStore::get(cx);
        let tokens = settings.usage_show_tokens;
        let days = settings.usage_window_days;
        let mut controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08));
        if let Some(Load::Ready(history)) = &self.usage {
            let providers = history.providers().to_vec();
            let entries = std::iter::once(None)
                .chain(providers.iter().map(Some))
                .map(|provider| DropdownItem {
                    label: provider
                        .map(|name| name.clone().into())
                        .unwrap_or("All providers".into()),
                    selected: self.usage_provider.as_ref() == provider,
                    group: None,
                })
                .collect();
            controls = controls.child(
                self.preference_dropdown(
                    "usage-provider",
                    self.usage_provider
                        .clone()
                        .unwrap_or_else(|| "All providers".into())
                        .into(),
                    entries,
                    theme,
                    cx,
                    move |index, page, cx| {
                        page.usage_provider =
                            index.checked_sub(1).and_then(|i| providers.get(i)).cloned();
                        page.usage_hovered_day = None;
                        cx.notify();
                    },
                ),
            );
        }
        controls
            .child(div().flex_1())
            .child(self.segmented(
                "usage-period",
                PERIODS,
                days,
                theme,
                cx,
                |days, page, cx| {
                    page.usage_hovered_day = None;
                    SettingsStore::update(cx, |settings| settings.usage_window_days = days);
                    cx.notify();
                },
            ))
            .child(self.segmented(
                "usage-metric",
                &[(false, "Cost"), (true, "Tokens")],
                tokens,
                theme,
                cx,
                |tokens, _, cx| {
                    SettingsStore::update(cx, |settings| settings.usage_show_tokens = tokens);
                    cx.notify();
                },
            ))
            .child(if self.usage_refreshing {
                div()
                    .size(ButtonSize::Medium.rems())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(spinner(
                        "usage-refreshing",
                        IconSize::Small.px(theme),
                        theme.text_muted,
                    ))
                    .into_any_element()
            } else {
                icon_button("refresh-usage", "refresh-cw", theme)
                    .tooltip(tooltip("Refresh usage"))
                    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                        crate::thread_details::quota::refresh(true, cx);
                        page.load_usage(cx);
                    }))
                    .into_any_element()
            })
    }

    fn render_usage_overview(
        &self,
        report: &UsageReport,
        totals: &Totals,
        tokens: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = report.sessions.len();
        let mut providers = BTreeMap::<&str, Totals>::new();
        for day in report.days.iter() {
            for (provider, totals) in &day.providers {
                providers.entry(provider.as_str()).or_default().add(totals);
            }
        }
        let mut ranked: Vec<_> = providers.into_iter().collect();
        ranked.sort_by(|a, b| value(&b.1, tokens).total_cmp(&value(&a.1, tokens)));
        let wide = self.viewport.width >= px(if self.usage_only { 820. } else { 1080. });
        div()
            .flex()
            .gap(theme.spacing(DynamicSpacing::Base24))
            .when(!wide, |row| row.flex_col())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .min_w_0()
                    .when(wide, |col| col.w(px(240.)).flex_none())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(LabelSize::Large.rems())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(figure(totals, tokens)),
                            )
                            .child(
                                div()
                                    .text_size(LabelSize::Small.rems())
                                    .text_color(theme.text_muted)
                                    .child(format!(
                                        "{count} session{}{}",
                                        if count == 1 { "" } else { "s" },
                                        if tokens { "" } else { " · API estimate" }
                                    )),
                            ),
                    )
                    .children(ranked.into_iter().map(|(provider, totals)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.spacing(DynamicSpacing::Base06))
                            .text_size(LabelSize::Default.rems())
                            .child(
                                div()
                                    .size(crate::theme::sizes::INDICATOR_SIZE)
                                    .rounded_full()
                                    .bg(series_color(provider, theme)),
                            )
                            .child(
                                crate::components::ProviderInstanceIcon::provider(
                                    provider, provider,
                                )
                                .render(IconSize::Medium.px(theme), theme),
                            )
                            .child(div().flex_1().truncate_text().child(provider.to_owned()))
                            .child(figure(&totals, tokens))
                    })),
            )
            .child(self.render_usage_chart(report, tokens, theme, cx))
    }

    fn render_usage_breakdown(
        &self,
        report: &UsageReport,
        tokens: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<(SharedString, SharedString, Totals)> = match self.usage_breakdown {
            Breakdown::Model => report
                .models
                .iter()
                .map(|m| (m.model.clone().into(), m.provider.clone().into(), m.totals))
                .collect(),
            Breakdown::Session => report
                .sessions
                .iter()
                .map(|s| {
                    (
                        s.title.clone().into(),
                        s.workspace_name.clone().into(),
                        s.totals,
                    )
                })
                .collect(),
            Breakdown::Day => report
                .days
                .iter()
                .rev()
                .filter(|d| d.totals != Totals::default())
                .map(|d| (usage::day_label(d.day).into(), "".into(), d.totals))
                .collect(),
        };
        if self.usage_breakdown != Breakdown::Day {
            rows.sort_by(|a, b| value(&b.2, tokens).total_cmp(&value(&a.2, tokens)));
        }
        let label = match self.usage_breakdown {
            Breakdown::Model => "Model",
            Breakdown::Day => "Day",
            Breakdown::Session => "Session",
        };
        div()
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(heading("Breakdown", theme))
                    .child(self.segmented(
                        "usage-breakdown",
                        &[
                            (Breakdown::Model, "Model"),
                            (Breakdown::Day, "Day"),
                            (Breakdown::Session, "Session"),
                        ],
                        self.usage_breakdown,
                        theme,
                        cx,
                        |kind, page, cx| {
                            page.usage_breakdown = kind;
                            cx.notify();
                        },
                    )),
            )
            .child(if rows.is_empty() {
                card(theme)
                    .p(theme.spacing(DynamicSpacing::Base16))
                    .text_size(LabelSize::Default.rems())
                    .text_color(theme.text_muted)
                    .child("No activity in this window.")
                    .into_any_element()
            } else {
                usage_table(label, rows, theme)
            })
            .into_any_element()
    }

    fn render_usage_chart(
        &self,
        report: &UsageReport,
        tokens: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let peak = report
            .days
            .iter()
            .map(|d| value(&d.totals, tokens))
            .fold(0., f64::max);
        let selection = self.usage_hovered_day.and_then(|i| report.days.get(i));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(heading(
                        if tokens {
                            "Daily processed tokens"
                        } else {
                            "Daily cost"
                        },
                        theme,
                    ))
                    .children(selection.map(|d| {
                        div()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(format!(
                                "{} · {}",
                                usage::day_label(d.day),
                                figure(&d.totals, tokens)
                            ))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(theme.spacing(if report.days.len() > 30 {
                        DynamicSpacing::Base01
                    } else {
                        DynamicSpacing::Base02
                    }))
                    .h(px(USAGE_CHART_HEIGHT))
                    .border_b_1()
                    .border_color(theme.hairline())
                    .children(report.days.iter().enumerate().map(|(index, d)| {
                        div()
                            .id(("usage-day", index))
                            .flex()
                            .flex_col()
                            .justify_end()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .on_hover(cx.listener(move |page, over: &bool, _, cx| {
                                if *over {
                                    page.usage_hovered_day = Some(index);
                                } else if page.usage_hovered_day == Some(index) {
                                    page.usage_hovered_day = None;
                                }
                                cx.notify();
                            }))
                            .children(
                                d.providers
                                    .iter()
                                    .filter(|(_, t)| value(t, tokens) > 0.)
                                    .enumerate()
                                    .map(|(bar_index, (provider, t))| {
                                        div()
                                            .h(relative((value(t, tokens) / peak) as f32))
                                            .min_h(px(1.))
                                            .when(bar_index == 0, |bar| bar.rounded_t(RADIUS_SM))
                                            .bg(series_color(provider, theme))
                                    }),
                            )
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(LabelSize::Small.rems())
                    .text_color(theme.text_muted)
                    .children(report.days.first().map(|d| usage::day_label(d.day)))
                    .child("Today"),
            )
    }
}

fn usage_totals(totals: &Totals, theme: &Theme) -> AnyElement {
    let metrics = [
        ("Processed tokens", totals.tokens()),
        ("Cached input", totals.cache_read),
        ("Uncached input", totals.input),
        ("Cache writes", totals.cache_write),
        ("Output", totals.output),
    ];
    div()
        .flex()
        .flex_col()
        .gap(theme.spacing(DynamicSpacing::Base08))
        .child(heading("Totals", theme))
        .child(
            card(theme)
                .flex_row()
                .flex_wrap()
                .children(metrics.into_iter().enumerate().map(|(index, (label, n))| {
                    div()
                        .flex()
                        .flex_1()
                        .min_w(px(106.))
                        .flex_col()
                        .gap(theme.spacing(DynamicSpacing::Base04))
                        .py(theme.spacing(DynamicSpacing::Base12))
                        .px(theme.spacing(DynamicSpacing::Base16))
                        .when(index > 0, |cell| {
                            cell.border_l_1().border_color(theme.hairline())
                        })
                        .child(
                            div()
                                .text_size(LabelSize::Small.rems())
                                .text_color(theme.text_muted)
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(LabelSize::Large.rems())
                                .font_weight(FontWeight::MEDIUM)
                                .child(usage::format_tokens(n)),
                        )
                })),
        )
        .into_any_element()
}
