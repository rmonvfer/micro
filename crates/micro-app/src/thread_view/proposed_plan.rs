use super::*;

pub(super) fn proposed_plan_text(call: &ToolCall) -> Option<String> {
    if call.name != "propose_plan" || call.status != ToolStatus::Done {
        return None;
    }
    let output: serde_json::Value = serde_json::from_str(&call.output).ok()?;
    output
        .get("proposed_plan")?
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
}

impl ThreadView {
    pub(super) fn render_proposed_plan(
        &mut self,
        call: &ToolCall,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(markdown) = proposed_plan_text(call) else {
            return div().child("Plan unavailable").into_any_element();
        };
        let open = self.open_steps.contains(&call.id);
        let id = call.id.clone();
        let copy = markdown.clone();
        let save = markdown.clone();
        let rendered = if open {
            let needs_parse = self
                .caches
                .proposed_plan
                .get(&call.id)
                .is_none_or(|(cached, _)| cached != &markdown);
            if needs_parse {
                let parsed = Markdown::new(&markdown);
                self.caches
                    .proposed_plan
                    .insert(call.id.clone(), (markdown.clone(), parsed));
            }
            self.caches.proposed_plan.get(&call.id).map(|(_, parsed)| {
                parsed.render_with_matches(
                    SharedString::from(format!("proposed-plan-markdown-{}", call.id)),
                    theme,
                    &markdown_style(cx),
                    &|_| crate::markdown::TextMatches::default(),
                )
            })
        } else {
            None
        };
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(theme::RADIUS_LG)
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.card_surface())
            .overflow_hidden()
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .when(open, |header| {
                        header.border_b_1().border_color(theme.hairline())
                    })
                    .child(
                        work_log::WorkLogRow::render(
                            format!("proposed-plan-{}", call.id),
                            icon("clipboard-list", px(16.), theme.text_muted),
                            div().child("Proposed plan"),
                            "Proposed plan".into(),
                            Some(open),
                            theme,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.open_steps.remove(&id) {
                                view.open_steps.insert(id.clone());
                            }
                            view.relayout(cx);
                        })),
                    ),
            )
            .when(open, |card| {
                card.when_some(rendered, |card, rendered| {
                    card.child(div().px(px(14.)).py(px(10.)).child(rendered))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(10.))
                        .py(px(6.))
                        .border_t_1()
                        .border_color(theme.hairline())
                        .child(
                            icon_button(
                                SharedString::from(format!("copy-plan-{}", call.id)),
                                "copy",
                                theme,
                            )
                            .tooltip(tooltip("Copy plan"))
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                SharedString::from(format!("save-plan-{}", call.id)),
                                "download",
                                theme,
                            )
                            .tooltip(tooltip("Save plan as Markdown"))
                            .on_click(cx.listener(
                                move |view, _, _, cx| view.save_proposed_plan(save.clone(), cx),
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    fn save_proposed_plan(&self, markdown: String, cx: &mut Context<Self>) {
        let choice = cx.prompt_for_new_path(&self.thread.read(cx).cwd(), Some("plan.md"));
        cx.spawn(async move |_, cx| {
            let Ok(result) = choice.await else { return };
            let result = match result {
                Ok(Some(path)) => {
                    cx.background_executor()
                        .spawn(async move {
                            std::fs::write(path, markdown).map_err(anyhow::Error::from)
                        })
                        .await
                }
                Ok(None) => return,
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                cx.update(|cx| crate::toast::error("Could not save plan", error.to_string(), cx));
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_uses_the_accepted_plan_from_tool_history() {
        let mut call = ToolCall {
            id: "plan".into(),
            name: "propose_plan".into(),
            arguments: serde_json::json!({"markdown": "Original"}),
            output: serde_json::json!({"proposed_plan": "# Accepted"}).to_string(),
            status: ToolStatus::Done,
            nested: Vec::new(),
            child: None,
        };
        assert_eq!(proposed_plan_text(&call).as_deref(), Some("# Accepted"));
        call.status = ToolStatus::Failed;
        assert!(proposed_plan_text(&call).is_none());
        call.status = ToolStatus::Done;
        call.output = "unavailable".into();
        assert!(proposed_plan_text(&call).is_none());
    }
}
