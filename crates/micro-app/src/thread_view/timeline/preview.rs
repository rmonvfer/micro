use gpui::{div, prelude::*, rems, Div, FontWeight, Pixels};

use crate::{
    components::{TruncateText, UI_LABEL_LINE_HEIGHT},
    theme::{elevated, Elevation, LabelSize, Theme},
    thread_view::work_log::thought_preview,
};

/// An excerpt from one turn, followed by nearby prompts for context.
pub(super) fn render(
    prompt: &str,
    reply: Option<&str>,
    neighbors: [Option<&str>; 3],
    width: Pixels,
    theme: &Theme,
) -> Div {
    let reply = reply.map(thought_preview).filter(|text| !text.is_empty());
    let neighboring_prompts =
        neighbors
            .into_iter()
            .flatten()
            .zip([0.9, 0.72, 0.48])
            .map(|(prompt, opacity)| {
                div()
                    .truncate_text()
                    .text_color(theme.text_muted.opacity(opacity))
                    .child(prompt_excerpt(prompt).to_owned())
            });

    elevated(Elevation::ModalSurface, theme)
        .debug_selector(|| "timeline-preview".into())
        .bg(theme.elevated_surface.alpha(1.))
        .w(width)
        .h(rems(165. / 16.))
        .min_w_0()
        .flex()
        .flex_col()
        .px(rems(17. / 16.))
        .pt(rems(18. / 16.))
        .gap(rems(6. / 16.))
        .text_size(LabelSize::Small.rems())
        .line_height(UI_LABEL_LINE_HEIGHT)
        .child(
            div()
                .debug_selector(|| "timeline-preview-prompt".into())
                .flex_none()
                .truncate_text()
                .font_weight(FontWeight::MEDIUM)
                .text_size(LabelSize::ToolCall.rems())
                .text_color(theme.text)
                .child(prompt_excerpt(prompt).to_owned()),
        )
        .when_some(reply, |card, reply| {
            card.child(
                div()
                    .debug_selector(|| "timeline-preview-reply".into())
                    .flex_none()
                    .min_w_0()
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(theme.text_muted)
                    .child(reply),
            )
        })
        .when(
            neighbors.into_iter().any(|prompt| prompt.is_some()),
            |card| {
                card.child(
                    div()
                        .debug_selector(|| "timeline-preview-neighbors".into())
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .mt(rems(8. / 16.))
                        .gap(rems(8. / 16.))
                        .children(neighboring_prompts),
                )
            },
        )
}

fn prompt_excerpt(prompt: &str) -> &str {
    prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("Attached files or images")
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::theme::{self, ActiveThemeExt};
    use gpui::{px, size, Context, TestAppContext, Window};

    struct Preview {
        width: Pixels,
    }

    impl Render for Preview {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            super::render(
                "Selected prompt",
                Some(&"An assistant response with enough content to wrap. ".repeat(20)),
                [
                    Some("Following prompt"),
                    Some("Another prompt"),
                    Some("Last prompt"),
                ],
                self.width,
                cx.theme(),
            )
        }
    }

    #[test]
    fn two_reply_lines_leave_room_for_three_neighbor_prompts_at_narrow_width() {
        let mut app = TestAppContext::single();
        app.update(theme::install_test_theme);
        let width = px(206.);
        let (_, cx) = app.add_window_view(|_, _| Preview { width });
        cx.simulate_resize(size(px(330.), px(300.)));
        cx.run_until_parked();
        let card = cx.debug_bounds("timeline-preview").unwrap();
        let prompt = cx.debug_bounds("timeline-preview-prompt").unwrap();
        let reply = cx.debug_bounds("timeline-preview-reply").unwrap();
        let neighbors = cx.debug_bounds("timeline-preview-neighbors").unwrap();
        assert_eq!(card.size.width, width);
        assert!(prompt.bottom() < reply.top());
        assert!(reply.size.height > prompt.size.height);
        assert!(reply.size.height < prompt.size.height * 2.5);
        assert!(reply.bottom() < neighbors.top());
        assert!(neighbors.bottom() < card.bottom());
    }
}
