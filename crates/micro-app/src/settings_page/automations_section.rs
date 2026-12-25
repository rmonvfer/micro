use super::*;

/// The kinds of schedule the automation form offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ScheduleKind {
    Daily,
    Weekdays,
    Weekly,
    EveryHours,
}

impl ScheduleKind {
    fn of(schedule: &Schedule) -> Self {
        match schedule {
            Schedule::Daily { .. } => ScheduleKind::Daily,
            Schedule::Weekdays { .. } => ScheduleKind::Weekdays,
            Schedule::Weekly { .. } => ScheduleKind::Weekly,
            Schedule::EveryHours { .. } => ScheduleKind::EveryHours,
        }
    }
}

/// What is wrong with the automation form, by field.
#[derive(Default)]
pub(super) struct FormErrors {
    name: Option<&'static str>,
    project: Option<&'static str>,
    prompt: Option<&'static str>,
    time: Option<&'static str>,
    worktree: Option<&'static str>,
}

impl FormErrors {
    fn any(&self) -> bool {
        self.name.is_some()
            || self.project.is_some()
            || self.prompt.is_some()
            || self.time.is_some()
            || self.worktree.is_some()
    }
}

/// An automation being added or edited.
pub(super) struct AutomationForm {
    /// The id of the automation being edited; a new one when unset.
    editing: Option<String>,
    pub(super) name: Entity<TextInput>,
    pub(super) prompt: Entity<Composer>,
    time: Entity<TextInput>,
    pub(super) project: Option<PathBuf>,
    /// Whether `project` is in a git repository, so runs can use worktrees.
    project_is_repository: bool,
    kind: ScheduleKind,
    hours: u8,
    day: Day,
    worktree: bool,
    pub(super) model: Option<(String, String)>,
    pub(super) thinking: Option<micro_types::ThinkingLevel>,
    access: Access,
    errors: FormErrors,
    _subscriptions: Vec<Subscription>,
}

impl AutomationForm {
    /// The schedule the form describes, when its time reads as one.
    fn schedule(&self, cx: &App) -> Option<Schedule> {
        let time = TimeOfDay::parse(self.time.read(cx).text());
        match self.kind {
            ScheduleKind::Daily => time.map(|time| Schedule::Daily { time }),
            ScheduleKind::Weekdays => time.map(|time| Schedule::Weekdays { time }),
            ScheduleKind::Weekly => time.map(|time| Schedule::Weekly {
                day: self.day,
                time,
            }),
            ScheduleKind::EveryHours => Some(Schedule::EveryHours { hours: self.hours }),
        }
    }
}

impl SettingsPage {
    /// Open the automation form, filled in from `existing` when editing.
    pub(super) fn open_automation_form(
        &mut self,
        existing: Option<&Automation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let schedule = existing.map(|automation| automation.schedule);
        let time_text = match schedule {
            Some(
                Schedule::Daily { time }
                | Schedule::Weekdays { time }
                | Schedule::Weekly { time, .. },
            ) => time.label(),
            _ => TimeOfDay::DEFAULT.label(),
        };
        let name = cx.new(|cx| {
            let mut input = TextInput::new("Morning triage", cx);
            if let Some(automation) = existing {
                input.set_text(automation.name.clone(), cx);
            }
            input
        });
        let time = cx.new(|cx| {
            let mut input = TextInput::new(TimeOfDay::DEFAULT.label(), cx);
            input.set_text(time_text, cx);
            input
        });
        let prompt = cx.new(|cx| {
            let mut composer = Composer::new("What should the agent do on each run?", cx);
            if let Some(automation) = existing {
                composer.set_text(automation.prompt.clone(), cx);
            }
            composer
        });
        let confirm = |page: &mut Self, _, event: &TextInputEvent, cx: &mut Context<Self>| {
            if let TextInputEvent::Confirmed = event {
                page.save_automation_form(cx);
            }
        };
        let subscriptions = vec![
            cx.subscribe(&name, confirm),
            cx.subscribe(&time, confirm),
            // Return starts a new line, as in any multi-line field.
            cx.subscribe(&prompt, |_, composer, event: &ComposerEvent, cx| {
                if let ComposerEvent::Submit = event {
                    composer.update(cx, |composer, cx| {
                        let at = composer.cursor();
                        composer.replace_range(at..at, "\n", cx);
                    });
                }
            }),
        ];
        let project = existing.map(|automation| automation.project.clone());
        let project_is_repository = project
            .as_deref()
            .is_some_and(|project| project.is_dir() && git::is_repository(project));
        let focus = name.focus_handle(cx);
        self.automation_form = Some(AutomationForm {
            editing: existing.map(|automation| automation.id.clone()),
            name,
            prompt,
            time,
            project,
            project_is_repository,
            kind: schedule
                .as_ref()
                .map_or(ScheduleKind::Weekdays, ScheduleKind::of),
            hours: match schedule {
                Some(Schedule::EveryHours { hours }) => hours,
                _ => 4,
            },
            day: match schedule {
                Some(Schedule::Weekly { day, .. }) => day,
                _ => Day::Monday,
            },
            worktree: existing.is_some_and(|automation| automation.worktree),
            model: existing.and_then(|automation| automation.model.clone()),
            thinking: existing.and_then(|automation| automation.thinking),
            access: existing.map_or(Access::AskForApproval, |automation| automation.access),
            errors: FormErrors::default(),
            _subscriptions: subscriptions,
        });
        self.refresh_model_default(cx);
        self.automation_delete_armed = None;
        self.open_dropdown = None;
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn choose_automation_project(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Use Folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |page, cx| {
                if let Some(form) = &mut page.automation_form {
                    form.project_is_repository = git::is_repository(&path);
                    form.worktree &= form.project_is_repository;
                    form.project = Some(path);
                    form.errors.project = None;
                    form.errors.worktree = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Check the form and, when it is complete, add or update its
    /// automation and close it.
    pub(super) fn save_automation_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.automation_form else {
            return;
        };
        let name = form.name.read(cx).text().trim().to_string();
        let prompt = form.prompt.read(cx).text().trim().to_string();
        let schedule = form.schedule(cx);
        let mut errors = FormErrors::default();
        if name.is_empty() {
            errors.name = Some("Give the automation a name.");
        }
        match &form.project {
            None => errors.project = Some("Choose the folder the agent works in."),
            Some(project) if !project.is_dir() => {
                errors.project = Some("This folder no longer exists.")
            }
            Some(_) => {}
        }
        if prompt.is_empty() {
            errors.prompt = Some("Write what the agent should do.");
        }
        if schedule.is_none() {
            errors.time = Some("Enter a 24-hour time, such as 09:00.");
        }
        if form.worktree && !form.project_is_repository {
            errors.worktree = Some("Worktrees need a folder inside a git repository.");
        }
        let (Some(project), Some(schedule), false) = (form.project.clone(), schedule, errors.any())
        else {
            form.errors = errors;
            cx.notify();
            return;
        };
        let editing = form.editing.clone();
        let worktree = form.worktree;
        let model = form.model.clone();
        let thinking = form.thinking;
        let access = form.access;
        Automations::update(cx, |list| {
            let existing = editing
                .as_ref()
                .and_then(|id| list.iter_mut().find(|automation| automation.id == *id));
            let automation = match existing {
                Some(automation) => automation,
                None => {
                    list.push(Automation::new(
                        name.clone(),
                        project.clone(),
                        prompt.clone(),
                        schedule,
                    ));
                    let Some(automation) = list.last_mut() else {
                        return;
                    };
                    automation
                }
            };
            // A changed schedule counts from now, rather than catching up
            // on slots the old one would have missed.
            if automation.schedule != schedule {
                automation.edited_at = now_ms();
            }
            automation.name = name;
            automation.project = project;
            automation.prompt = prompt;
            automation.schedule = schedule;
            automation.worktree = worktree;
            automation.model = model;
            automation.thinking = thinking;
            automation.access = access;
        });
        self.automation_form = None;
        cx.notify();
    }

    pub(super) fn set_automation_enabled(
        &mut self,
        id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        Automations::update(cx, |list| {
            if let Some(automation) = list.iter_mut().find(|automation| automation.id == id) {
                automation.enabled = enabled;
                // Resuming starts from now instead of catching up on the
                // runs skipped while paused.
                if enabled {
                    automation.edited_at = now_ms();
                }
            }
        });
    }

    pub(super) fn delete_automation(&mut self, id: String, cx: &mut Context<Self>) {
        Automations::update(cx, |list| list.retain(|automation| automation.id != id));
        self.automation_delete_armed = None;
        if self
            .automation_form
            .as_ref()
            .is_some_and(|form| form.editing.as_ref() == Some(&id))
        {
            self.automation_form = None;
        }
        cx.notify();
    }

    pub(super) fn render_automations(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let automations = Automations::get(cx).to_vec();
        let now = automations::local_now();
        let adding = self
            .automation_form
            .as_ref()
            .is_some_and(|form| form.editing.is_none());

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(4.))
            .pb(px(8.))
            .child(
                div()
                    .text_size(theme::TEXT_SMALL)
                    .text_color(theme.text_muted)
                    .child("Scheduled"),
            )
            .when(!adding, |header| {
                header.child(
                    button("new-automation", None, "New automation", theme)
                        .debug_selector(|| "new-automation".into())
                        .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
                            page.open_automation_form(None, window, cx);
                        })),
                )
            });

        let mut elements = vec![header.into_any_element()];
        if adding && let Some(form) = &self.automation_form {
            elements.push(
                card(theme)
                    .child(self.render_automation_form(form, theme, window, cx))
                    .into_any_element(),
            );
        }
        if automations.is_empty() {
            if !adding {
                elements.push(
                    card(theme)
                        .p(px(16.))
                        .text_size(theme::TEXT_SMALL)
                        .text_color(theme.text_muted)
                        .child(
                            "Nothing scheduled. An automation sends a prompt to a new thread in a project at the times you choose.",
                        )
                        .into_any_element(),
                );
            }
            return elements;
        }
        let rows = automations
            .iter()
            .map(|automation| match &self.automation_form {
                Some(form) if form.editing.as_ref() == Some(&automation.id) => self
                    .render_automation_form(form, theme, window, cx)
                    .into_any_element(),
                _ => self.render_automation_row(automation, now, theme, cx),
            })
            .collect();
        elements.push(
            div()
                .when(adding, |list| list.mt(px(12.)))
                .child(SettingsGroup::render(rows, theme))
                .into_any_element(),
        );
        elements
    }

    pub(super) fn render_automation_row(
        &self,
        automation: &Automation,
        now: chrono::NaiveDateTime,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = automation.id.clone();
        let next = automation.next_run();
        let timing = match (automation.enabled, next > now) {
            (false, _) => "Paused".to_string(),
            (true, true) => format!("Next run {}", automations::relative_label(next, now)),
            (true, false) => "Starting soon".to_string(),
        };
        let detail = format!(
            "{} · {} · {}",
            automation.schedule.summary(),
            store::project_name(&automation.project),
            timing
        );
        let problem = match (automation.project.is_dir(), &automation.last_error) {
            (false, _) => Some(format!(
                "{} no longer exists",
                shorten_home(&automation.project)
            )),
            (true, Some(error)) => Some(format!("The last run didn't start: {error}")),
            (true, None) => None,
        };
        let armed = self.automation_delete_armed.as_ref() == Some(&id);
        let red = error_color(theme);

        let delete: AnyElement = if armed {
            button(
                format!("automation-delete-confirm-{id}"),
                None,
                "Delete",
                theme,
            )
            .text_color(red)
            .on_click(cx.listener({
                let id = id.clone();
                move |page, _: &ClickEvent, _, cx| page.delete_automation(id.clone(), cx)
            }))
            .into_any_element()
        } else {
            icon_button(format!("automation-delete-{id}"), "trash-2", theme)
                .tooltip(tooltip("Delete"))
                .on_click(cx.listener({
                    let id = id.clone();
                    move |page, _: &ClickEvent, _, cx| {
                        page.automation_delete_armed = Some(id.clone());
                        cx.notify();
                    }
                }))
                .into_any_element()
        };

        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .px(px(16.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_DEFAULT)
                            .text_color(if automation.enabled {
                                theme.text
                            } else {
                                theme.text_muted
                            })
                            .child(SharedString::from(automation.name.clone())),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(theme.text_muted)
                            .child(SharedString::from(detail)),
                    )
                    .children(problem.map(|problem| {
                        div()
                            .text_size(theme::TEXT_SMALL)
                            .text_color(red)
                            .child(SharedString::from(problem))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button(format!("automation-run-{id}"), None, "Run now", theme)
                            .debug_selector(|| "run-scheduled-task".into())
                            .on_click(cx.listener({
                                let automation = automation.clone();
                                move |page, _: &ClickEvent, _, cx| {
                                    page.automation_delete_armed = None;
                                    cx.emit(SettingsPageEvent::RunAutomation(automation.clone()));
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        icon_button(format!("automation-edit-{id}"), "pencil", theme)
                            .debug_selector(|| "edit-scheduled-task".into())
                            .tooltip(tooltip("Edit"))
                            .on_click(cx.listener({
                                let automation = automation.clone();
                                move |page, _: &ClickEvent, window, cx| {
                                    page.open_automation_form(Some(&automation), window, cx);
                                }
                            })),
                    )
                    .child(delete)
                    .child(self.toggle(
                        format!("automation-enabled-{id}"),
                        automation.enabled,
                        true,
                        theme,
                        cx,
                        move |on, page, cx| page.set_automation_enabled(id.clone(), on, cx),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_automation_form(
        &self,
        form: &AutomationForm,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let errors = &form.errors;
        let project_detail: SharedString = match &form.project {
            Some(project) => shorten_home(project).into(),
            None => "The folder the agent works in.".into(),
        };
        let schedule_detail: SharedString = match form.schedule(cx) {
            Some(schedule) => schedule.summary().into(),
            None => "Times are in your local time zone.".into(),
        };
        let prompt_focus = form.prompt.focus_handle(cx);
        let prompt_focused = prompt_focus.is_focused(window);
        let dark = theme.appearance == Appearance::Dark;
        let prompt_fill = theme
            .surface
            .blend(theme.text.opacity(if dark { 0.045 } else { 0.025 }));

        let mut rows: Vec<AnyElement> = vec![
            form_row(
                "Name",
                "How the automation and its threads are titled.",
                errors.name,
                theme,
            )
            .child(text_field(&form.name, window, theme, cx))
            .into_any_element(),
            form_row("Project", project_detail, errors.project, theme)
                .child(
                    button(
                        "automation-project",
                        None,
                        if form.project.is_some() {
                            "Change…"
                        } else {
                            "Choose…"
                        },
                        theme,
                    )
                    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                        page.choose_automation_project(cx);
                    })),
                )
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .child(field_label(
                    "Prompt",
                    "Sent to a new thread on every run.",
                    errors.prompt,
                    theme,
                ))
                .child(
                    div()
                        .min_h(px(PROMPT_FIELD_MIN_HEIGHT))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(theme::RADIUS_MD)
                        .border_1()
                        .border_color(if prompt_focused {
                            theme.text_accent
                        } else {
                            theme.control_border()
                        })
                        .bg(prompt_fill)
                        .cursor_text()
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            window.focus(&prompt_focus, cx);
                        })
                        .child(form.prompt.clone()),
                )
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .child(
                    div()
                        .text_size(theme::TEXT_DEFAULT)
                        .text_color(theme.text)
                        .child("Model"),
                )
                .child(self.settings_model_controls(ModelTarget::ScheduledTask, theme, cx))
                .into_any_element(),
            form_row("Schedule", schedule_detail, None, theme)
                .child(self.segmented(
                    "automation-schedule",
                    &[
                        (ScheduleKind::Daily, "Every day"),
                        (ScheduleKind::Weekdays, "Weekdays"),
                        (ScheduleKind::Weekly, "Weekly"),
                        (ScheduleKind::EveryHours, "Every N hours"),
                    ],
                    form.kind,
                    theme,
                    cx,
                    |kind, page, _| {
                        if let Some(form) = &mut page.automation_form {
                            form.kind = kind;
                            form.errors.time = None;
                        }
                    },
                ))
                .into_any_element(),
        ];
        if form.kind == ScheduleKind::Weekly {
            rows.push(
                form_row("Day", "The day of the week it runs.", None, theme)
                    .child(self.segmented(
                        "automation-day",
                        &Day::ALL.map(|day| (day, day.short_label())),
                        form.day,
                        theme,
                        cx,
                        |day, page, _| {
                            if let Some(form) = &mut page.automation_form {
                                form.day = day;
                            }
                        },
                    ))
                    .into_any_element(),
            );
        }
        if form.kind == ScheduleKind::EveryHours {
            rows.push(
                form_row(
                    "Interval",
                    "Hours between runs, counted from the last one.",
                    None,
                    theme,
                )
                .child(self.stepper(
                    "automation-hours",
                    form.hours.into(),
                    (HOURS_RANGE.0.into(), HOURS_RANGE.1.into()),
                    1.,
                    match form.hours {
                        1 => "1 hour".to_string(),
                        hours => format!("{hours} hours"),
                    },
                    theme,
                    cx,
                    |hours, page, _| {
                        if let Some(form) = &mut page.automation_form {
                            form.hours = hours as u8;
                        }
                    },
                ))
                .into_any_element(),
            );
        } else {
            let time_focus = form.time.focus_handle(cx);
            rows.push(
                form_row("Time", "24-hour clock, local time.", errors.time, theme)
                    .child(
                        field_frame(time_focus.is_focused(window), theme)
                            .flex_none()
                            .w(px(TIME_FIELD_WIDTH))
                            .cursor_text()
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                window.focus(&time_focus, cx);
                            })
                            .child(div().flex_1().min_w_0().child(form.time.clone())),
                    )
                    .into_any_element(),
            );
        }
        rows.extend([
            form_row(
                "Run in a worktree",
                if form.project_is_repository {
                    "Each run gets a fresh git worktree, leaving your checkout alone."
                } else {
                    "Available when the project is a git repository."
                },
                errors.worktree,
                theme,
            )
            .child(self.toggle(
                "automation-worktree",
                form.worktree,
                form.project_is_repository,
                theme,
                cx,
                |on, page, _| {
                    if let Some(form) = &mut page.automation_form {
                        form.worktree = on;
                        form.errors.worktree = None;
                    }
                },
            ))
            .into_any_element(),
            form_row("Access", form.access.description(), None, theme)
                .child(self.segmented(
                    "automation-access",
                    &Access::ALL.map(|access| (access, access.label())),
                    form.access,
                    theme,
                    cx,
                    |access, page, _| {
                        if let Some(form) = &mut page.automation_form {
                            form.access = access;
                        }
                    },
                ))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .px(px(16.))
                .py(px(12.))
                .child(
                    button("automation-cancel", None, "Cancel", theme).on_click(cx.listener(
                        |page, _: &ClickEvent, _, cx| {
                            page.automation_form = None;
                            page.open_dropdown = None;
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button(
                        "automation-save",
                        None,
                        if form.editing.is_some() {
                            "Save"
                        } else {
                            "Add automation"
                        },
                        theme,
                    )
                    .debug_selector(|| "automation-save".into())
                    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| {
                        page.save_automation_form(cx);
                    })),
                )
                .into_any_element(),
        ]);

        let separator = theme.hairline();
        div()
            .flex()
            .flex_col()
            .children(rows.into_iter().enumerate().map(move |(index, row)| {
                div()
                    .when(index > 0, |wrapper| {
                        wrapper.border_t_1().border_color(separator)
                    })
                    .child(row)
            }))
    }
}
