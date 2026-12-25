use super::*;
use crate::components::{outline_button, ProviderInstanceIcon};
use micro_types::ChildAgentStatus;

impl ThreadView {
    pub(super) fn render_child_composer(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let thread = self.thread.read(cx);
        let width = self
            .lane
            .content_width(px(SettingsStore::get(cx).chat_width_px()));
        let status = thread.child_activity.as_ref().map_or_else(
            || "Starting".to_owned(),
            |activity| {
                let duration = activity
                    .finished_at
                    .unwrap_or_else(micro_types::now_ms)
                    .saturating_sub(activity.started_at)
                    .max(1000);
                let elapsed = format_duration(duration as u64 / 1000);
                match activity.status {
                    ChildAgentStatus::Running => format!("Working {elapsed}"),
                    ChildAgentStatus::Completed => format!("Completed in {elapsed}"),
                    ChildAgentStatus::Failed => "Failed".to_owned(),
                    ChildAgentStatus::Interrupted => "Interrupted".to_owned(),
                }
            },
        );
        let owner = thread.state.delegated_by.clone();
        let lead = div()
            .min_w_0()
            .flex()
            .gap(px(8.))
            .items_center()
            .when_some(thread.model_identity(), |lead, (provider, _)| {
                lead.child(
                    ProviderInstanceIcon::provider(provider, provider).render(px(16.), theme),
                )
            })
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(thread.model_label().to_owned()),
            )
            .when_some(thread.state.thinking, |lead, level| {
                lead.child(
                    div()
                        .text_color(theme.text_muted)
                        .child(effort_label(level)),
                )
            });
        div()
            .id("subagent-composer")
            .debug_selector(|| "subagent-composer".into())
            .min_h(px(48.))
            .w_full()
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.composer_surface())
            .pl(px(16.))
            .pr(px(8.))
            .py(px(8.))
            .text_size(px(14.))
            .text_color(theme.text)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(width <= px(560.), |row| {
                        row.flex_col().items_start().gap(px(2.))
                    })
                    .child(lead)
                    .child(
                        div()
                            .truncate()
                            .text_color(theme.text_muted)
                            .when(width <= px(560.), |label| label.text_size(px(12.)))
                            .child(status),
                    ),
            )
            .when(width > px(640.) && thread.is_running(), |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_color(theme.text_muted)
                        .child("Runs on its own"),
                )
            })
            .when_some(owner, |bar, id| {
                bar.child(
                    outline_button("open-parent-thread", theme)
                        .debug_selector(|| "open-parent-thread".into())
                        .aria_label("Open parent")
                        .px(px(8.))
                        .tooltip(tooltip("Open parent"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ThreadViewEvent::OpenParentSession(id.clone()))
                        }))
                        .child(icon("arrow-up-left", px(16.), theme.controls.ink))
                        .when(width > px(320.), |button| button.child("Open parent")),
                )
            })
            .into_any_element()
    }
}
