use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use micro_tools::AccessApproval;

use super::{ThreadView, ROW_TEXT};
use crate::{
    components::{button, primary_button},
    engine::{ApprovalActivity, ApprovalStatus},
    theme::{self, Theme},
};

impl ThreadView {
    pub(super) fn render_approval(
        &self,
        activity: &ApprovalActivity,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let waiting = activity.status == ApprovalStatus::Waiting;
        let can_respond = waiting && self.thread.read(cx).can_respond_to_approval(&activity.id);
        let status = match activity.status {
            ApprovalStatus::Waiting if can_respond => "Waiting for your approval",
            ApprovalStatus::Waiting => "Waiting for the session to confirm your response",
            ApprovalStatus::Denied => "Denied",
            ApprovalStatus::AllowedOnce => "Allowed once",
            ApprovalStatus::AllowedForSession => "Allowed for this session",
            ApprovalStatus::Unavailable => "The session is no longer waiting for approval",
        };
        let buttons = [
            ("Deny", AccessApproval::Denied),
            ("Allow for this session", AccessApproval::Session),
            ("Allow once", AccessApproval::Once),
        ];
        div()
            .id(gpui::SharedString::from(format!(
                "approval-{}",
                activity.id
            )))
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.card_surface())
            .text_size(ROW_TEXT)
            .child(
                div()
                    .text_color(theme.text)
                    .child(format!("Allow {} access?", activity.capability)),
            )
            .child(
                div()
                    .text_color(theme.text_muted)
                    .child(activity.reason.clone()),
            )
            .child(
                div()
                    .font_family(theme::FONT_FAMILY)
                    .text_size(theme::TEXT_SMALL)
                    .text_color(theme.code_foreground())
                    .bg(theme.badge_fill())
                    .border_1()
                    .border_color(theme.hairline())
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(theme::RADIUS_SM)
                    .child(activity.command.clone()),
            )
            .child(div().text_color(theme.text_muted).child(status))
            .when(
                waiting || activity.status == ApprovalStatus::Unavailable,
                |card| {
                    card.child(div().flex().flex_wrap().justify_end().gap(px(6.)).children(
                        buttons.into_iter().map(|(label, approval)| {
                            let id = activity.id.clone();
                            let control = if approval == AccessApproval::Once {
                                primary_button(label, label, theme)
                            } else {
                                button(label, None, label, theme)
                            };
                            control
                                .when(!can_respond, |button| button.opacity(0.45).cursor_default())
                                .when(can_respond, |button| {
                                    button.on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.thread.update(cx, |thread, cx| {
                                                thread.respond_to_approval(&id, approval, cx);
                                            });
                                        },
                                    ))
                                })
                        }),
                    ))
                },
            )
            .into_any_element()
    }
}
