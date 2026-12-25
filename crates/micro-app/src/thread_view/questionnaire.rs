use crate::theme::{DynamicSpacing, LabelSize};
use gpui::prelude::FluentBuilder;
use gpui::{
    div, px, AnyElement, ClickEvent, Context, Focusable, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, Window,
};

use super::ThreadView;
use crate::{
    components::{button, input_frame, muted_button, primary_button},
    engine::Questionnaire,
    theme::{self, Theme},
};

impl ThreadView {
    pub(super) fn sync_questionnaire_answer(&self, cx: &mut Context<Self>) {
        let custom = self
            .thread
            .read(cx)
            .questions
            .front()
            .and_then(|question| question.questionnaire.as_ref())
            .map(|batch| batch.custom().to_owned())
            .unwrap_or_default();
        if self.answer.read(cx).text() != custom {
            self.answer
                .update(cx, |input, cx| input.set_text(custom, cx));
        }
    }

    pub(super) fn cancel_questionnaire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.thread
            .update(cx, |thread, cx| thread.dismiss_question(cx));
        self.sync_questionnaire_answer(cx);
        window.focus(&self.composer.focus_handle(cx), cx);
    }

    pub(super) fn set_questionnaire_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.thread.update(cx, |thread, _| {
            if let Some(batch) = thread
                .questions
                .front_mut()
                .and_then(|question| question.questionnaire.as_mut())
            {
                batch.edit(text);
            }
        });
        cx.notify();
    }

    pub(super) fn update_questionnaire(
        &mut self,
        action: impl FnOnce(&mut Questionnaire),
        cx: &mut Context<Self>,
    ) {
        let custom = self.thread.update(cx, |thread, _| {
            let batch = thread.questions.front_mut()?.questionnaire.as_mut()?;
            action(batch);
            Some(batch.custom().to_owned())
        });
        if let Some(custom) = custom {
            self.answer
                .update(cx, |input, cx| input.set_text(custom, cx));
            cx.notify();
        }
    }

    pub(super) fn confirm_questionnaire(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reviewing = self
            .thread
            .read(cx)
            .questions
            .front()
            .and_then(|question| question.questionnaire.as_ref())
            .is_some_and(|batch| batch.submission().is_some());
        if reviewing {
            self.thread
                .update(cx, |thread, cx| thread.submit_questionnaire(cx));
            self.sync_questionnaire_answer(cx);
            window.focus(&self.composer.focus_handle(cx), cx);
        } else {
            self.update_questionnaire(Questionnaire::advance, cx);
        }
    }

    pub(super) fn render_questionnaire(
        &self,
        batch: &Questionnaire,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = theme.control_hover();
        let active = theme.control_active();
        let card = div()
            .id("questionnaire")
            .flex()
            .flex_col()
            .rounded(theme::sizes::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.card_surface())
            .font_family(theme::UI_FONT_FAMILY)
            .overflow_hidden()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base16))
            .py(theme.spacing(DynamicSpacing::Base12));
        let mut content = div()
            .id(("questionnaire-content", batch.index))
            .flex()
            .flex_col()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .max_h(px(260.))
            .overflow_y_scroll();
        let can_continue = if let Some(question) = batch.questions.get(batch.index) {
            content = content
                .child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .child(format!(
                            "Question {} of {}",
                            batch.index + 1,
                            batch.questions.len()
                        )),
                )
                .child(
                    div()
                        .text_color(theme.text)
                        .child(question.question.clone()),
                );
            if question.multi_select && !question.options.is_empty() {
                content = content.child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .text_color(theme.text_muted)
                        .child("Select all that apply"),
                );
            }
            let step = batch.index;
            for (index, option) in question.options.iter().enumerate() {
                let selected = batch.selected(index);
                content = content.child(
                    div()
                        .id(("questionnaire-option", index))
                        .cursor_pointer()
                        .rounded(theme::sizes::RADIUS_MD)
                        .border_1()
                        .border_color(if selected {
                            theme.text_accent
                        } else {
                            theme.control_border()
                        })
                        .bg(if selected {
                            active
                        } else {
                            theme.control_fill()
                        })
                        .px(theme.spacing(DynamicSpacing::Base08))
                        .py(theme.spacing(DynamicSpacing::Base06))
                        .hover(move |style| style.bg(if selected { active } else { hover }))
                        .active(move |style| style.bg(active))
                        .child(
                            div()
                                .text_size(LabelSize::Default.rems())
                                .text_color(theme.text)
                                .child(format!(
                                    "{}  {}",
                                    if selected { "✓" } else { "○" },
                                    option.label
                                )),
                        )
                        .children(option.description.as_ref().map(|description| {
                            div()
                                .text_size(LabelSize::Default.rems())
                                .text_color(theme.text_muted)
                                .child(description.clone())
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.update_questionnaire(
                                |batch| {
                                    if batch.index == step {
                                        batch.select(index);
                                    }
                                },
                                cx,
                            );
                        })),
                );
            }
            content = content.child(input_frame(false, theme).child(self.answer.clone()));
            batch.can_advance()
        } else {
            content = content.child(div().text_color(theme.text).child("Review answers"));
            for (index, question) in batch.questions.iter().enumerate() {
                content = content.child(
                    div()
                        .text_size(LabelSize::Default.rems())
                        .child(
                            div()
                                .text_color(theme.text_muted)
                                .child(question.question.clone()),
                        )
                        .child(
                            div()
                                .text_color(theme.text)
                                .child(batch.answer(index).join(", ")),
                        ),
                );
            }
            batch.submission().is_some()
        };
        let submit_label = if batch.index == batch.questions.len() {
            "Submit answers"
        } else {
            "Continue"
        };
        card.child(content)
            .child(
                div()
                    .flex()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .justify_end()
                    .child(
                        muted_button("Cancel", None, "Cancel", theme).on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.cancel_questionnaire(window, cx);
                            },
                        )),
                    )
                    .children((batch.index > 0).then(|| {
                        button("Back", None, "Back", theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.update_questionnaire(Questionnaire::back, cx);
                            },
                        ))
                    }))
                    .child(
                        primary_button(submit_label, submit_label, theme)
                            .when(!can_continue, |button| {
                                button.opacity(0.45).cursor_default()
                            })
                            .when(can_continue, |button| {
                                button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.confirm_questionnaire(window, cx);
                                }))
                            }),
                    ),
            )
            .into_any_element()
    }
}
