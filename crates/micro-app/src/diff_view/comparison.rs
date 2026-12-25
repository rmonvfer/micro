use super::*;

pub(super) struct ComparisonPicker {
    input: Entity<TextInput>,
    choices: Option<Result<diff::ComparisonChoices, SharedString>>,
    _edit: Subscription,
    _task: Task<()>,
}

impl DiffView {
    pub(super) fn toggle_comparison_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.comparison_picker.take().is_some() {
            cx.notify();
            return;
        }

        let input = cx.new(|cx| TextInput::new("Filter branches and commits", cx));
        window.focus(&input.focus_handle(cx), cx);
        let subscription = cx.subscribe(&input, |view, _, event, cx| {
            if matches!(event, TextInputEvent::Cancelled) {
                view.comparison_picker = None;
            }
            cx.notify();
        });
        let dir = self.dir.clone();
        let task = cx.spawn(async move |view, cx| {
            let choices = cx
                .background_executor()
                .spawn(async move { diff::comparison_choices(&dir) })
                .await;
            let _ = view.update(cx, |view, cx| {
                if let Some(picker) = &mut view.comparison_picker {
                    picker.choices = Some(choices.map_err(|error| error.to_string().into()));
                }
                cx.notify();
            });
        });
        self.comparison_picker = Some(ComparisonPicker {
            input,
            choices: None,
            _edit: subscription,
            _task: task,
        });
        cx.notify();
    }

    fn select_comparison(
        &mut self,
        comparison: Option<diff::Comparison>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.checkpoint = None;
        self.comparison = comparison;
        self.reset_target(cx);
        window.focus(&self.focus_handle, cx);
    }

    pub(super) fn comparison_picker(
        &self,
        window: &Window,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let picker = self.comparison_picker.as_ref()?;
        let focused = picker.input.focus_handle(cx).is_focused(window);
        let input_hover = theme.control_hover();
        let query = picker.input.read(cx).text().trim().to_lowercase();
        let list = div()
            .id("diff-comparison-options")
            .flex()
            .flex_col()
            .gap(px(4.))
            .max_h(px(240.))
            .overflow_y_scroll();
        let options = match &picker.choices {
            None => list.child(
                div()
                    .px(px(4.))
                    .text_color(theme.text_muted)
                    .child("Loading branches and commits…"),
            ),
            Some(Err(error)) => list.child(
                div()
                    .px(px(4.))
                    .text_color(theme.error())
                    .child(error.clone()),
            ),
            Some(Ok(choices)) => {
                let branches = choices
                    .branches
                    .iter()
                    .filter(|(_, label)| label.to_lowercase().contains(&query));
                let commits = choices
                    .commits
                    .iter()
                    .filter(|(_, label)| label.to_lowercase().contains(&query));
                let items = branches
                    .map(|(reference, label)| (diff::Comparison::Branch(reference.clone()), label))
                    .chain(
                        commits.map(|(sha, label)| (diff::Comparison::Commit(sha.clone()), label)),
                    );
                list.children(items.enumerate().map(|(index, (choice, label))| {
                    let is_branch = matches!(choice, diff::Comparison::Branch(_));
                    button(
                        ("diff-comparison", index),
                        Some(if is_branch { "git-branch" } else { "history" }),
                        label.clone(),
                        theme,
                    )
                    .justify_start()
                    .on_click(cx.listener(
                        move |view, _: &ClickEvent, window, cx| {
                            view.select_comparison(Some(choice.clone()), window, cx);
                        },
                    ))
                }))
            }
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(8.))
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .id("diff-comparison-filter")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(28.))
                        .px(px(8.))
                        .rounded(theme::RADIUS_MD)
                        .border_1()
                        .border_color(if focused {
                            theme.text_accent
                        } else {
                            theme.control_border()
                        })
                        .bg(theme.control_fill())
                        .when(!focused, |bar| bar.hover(move |s| s.bg(input_hover)))
                        .cursor_text()
                        .on_click({
                            let input = picker.input.clone();
                            move |_, window, cx| window.focus(&input.focus_handle(cx), cx)
                        })
                        .child(icon("search", theme::ICON_SMALL, theme.controls.ink))
                        .child(div().flex_1().min_w_0().child(picker.input.clone())),
                )
                .child(
                    button("diff-comparison-working-tree", None, "Working tree", theme)
                        .justify_start()
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                            view.select_comparison(None, window, cx)
                        })),
                )
                .when_some(self.latest_checkpoint.clone(), |picker, checkpoint| {
                    picker.child(
                        button(
                            "diff-comparison-latest-turn",
                            Some("file-diff"),
                            "Latest turn",
                            theme,
                        )
                        .justify_start()
                        .on_click(cx.listener(
                            move |view, _: &ClickEvent, window, cx| {
                                view.set_checkpoint(checkpoint.clone(), cx);
                                window.focus(&view.focus_handle, cx);
                            },
                        )),
                    )
                })
                .child(options),
        )
    }
}
