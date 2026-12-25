use super::*;
use crate::components::TruncateText;
use crate::{
    components::{window_popover, ProviderInstanceIcon},
    composer_menus::effort_label,
    model_picker::{ModelPickerEvent, ProviderModelPicker},
};
use micro_config::Thinking;
use micro_types::clamp_thinking_level;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModelTarget {
    NewThreads,
    ScheduledTask,
}

impl ModelTarget {
    fn trigger_id(self) -> &'static str {
        match self {
            Self::NewThreads => "default-thread-model",
            Self::ScheduledTask => "automation-model",
        }
    }

    fn effort_id(self) -> &'static str {
        match self {
            Self::NewThreads => "default-thread-effort",
            Self::ScheduledTask => "automation-effort",
        }
    }
}

pub(super) struct SettingsModelControl {
    query: Option<(Option<String>, Option<String>)>,
    pub(super) model: Option<engine::DraftModel>,
    picked: Option<engine::DraftModel>,
    pub(super) resolve: Option<Task<()>>,
    pub(super) trigger_focus: FocusHandle,
    pub(super) picker: Option<(Entity<ProviderModelPicker>, Subscription)>,
}

impl SettingsModelControl {
    pub(super) fn invalidate(&mut self) {
        self.resolve = None;
        self.query = None;
    }

    pub(super) fn new(cx: &App) -> Self {
        Self {
            query: None,
            model: None,
            picked: None,
            resolve: None,
            trigger_focus: cx.focus_handle().tab_stop(true),
            picker: None,
        }
    }
}
fn matches_qualified(provider: &str, id: &str, query: &str) -> bool {
    query
        .strip_prefix(provider)
        .and_then(|rest| rest.strip_prefix('/'))
        == Some(id)
}

fn configured_choice<'a>(
    models: &'a [engine::ModelChoice],
    provider: Option<&str>,
    query: &str,
) -> Option<&'a engine::ModelChoice> {
    if let Some(model) = models
        .iter()
        .find(|model| matches_qualified(&model.provider, &model.id, query))
    {
        return Some(model);
    }
    let mut matching = models.iter().filter(|model| {
        model.id == query && provider.is_none_or(|provider| model.provider == provider)
    });
    let model = matching.next()?;
    matching.next().is_none().then_some(model)
}

impl SettingsPage {
    pub(super) fn refresh_model_default(&mut self, cx: &mut Context<Self>) {
        let task_model = match self.section {
            Section::Threads => None,
            Section::Automations => {
                let Some(form) = &self.automation_form else {
                    return;
                };
                form.model.as_ref()
            }
            _ => return,
        };
        let query = if let Some((provider, id)) = task_model {
            (Some(provider.clone()), Some(format!("{provider}/{id}")))
        } else if let Load::Ready(config) = &self.micro {
            (config.provider.clone(), config.model.clone())
        } else {
            return;
        };
        if self.model_control.query.as_ref() == Some(&query) {
            return;
        }
        self.model_control.query = Some(query.clone());
        self.model_control.resolve = None;
        self.model_control.model = None;
        if let Some(id) = query.1.as_deref() {
            if let Load::Ready(choices) = &self.models
                && let Some(model) = configured_choice(&choices.models, query.0.as_deref(), id)
            {
                self.model_control.model = Some(engine::DraftModel::from(model));
                return;
            }
            if let Some(model) = self.model_control.picked.as_ref()
                && matches_qualified(&model.provider, &model.id, id)
            {
                self.model_control.model = Some(model.clone());
                return;
            }
        }
        self.model_control.resolve = Some(cx.spawn(async move |this, cx| {
            let model = crate::tokio_bridge::Tokio::spawn(
                cx,
                engine::default_model_for_settings(query.0, query.1),
            )
            .await
            .ok()
            .flatten();
            let _ = this.update(cx, |page, cx| {
                page.model_control.model = model;
                cx.notify();
            });
        }));
    }

    fn open_settings_model_picker(
        &mut self,
        target: ModelTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .model_control
            .model
            .as_ref()
            .map(|model| (model.provider.clone(), model.id.clone()));
        let catalog = match &self.models {
            Load::Ready(models) => Some(models.clone()),
            _ => None,
        };
        let picker = cx.new(|cx| ProviderModelPicker::with_catalog(current, catalog, window, cx));
        let subscription = cx.subscribe_in(
            &picker,
            window,
            move |page, _, event: &ModelPickerEvent, window, cx| match event {
                ModelPickerEvent::Picked(model) => {
                    page.model_control.picked = Some(engine::DraftModel::from(model));
                    if !matches!(&page.models, Load::Ready(choices) if choices.models.iter().any(|entry| entry.provider == model.provider && entry.id == model.id)) {
                        page.load_models(cx);
                    }
                    let chosen = Some((model.provider.clone(), model.id.clone()));
                    match target {
                        ModelTarget::NewThreads => {
                            page.change_micro(MicroChange::Model(chosen), cx)
                        }
                        ModelTarget::ScheduledTask => {
                            if let Some(form) = &mut page.automation_form
                                && form.model != chosen
                            {
                                form.model = chosen;
                                form.thinking = None;
                                page.refresh_model_default(cx);
                            }
                        }
                    }
                    page.close_settings_model_picker(window, cx);
                }
                ModelPickerEvent::Dismissed => page.close_settings_model_picker(window, cx),
                ModelPickerEvent::OpenProviders => {
                    page.close_settings_model_picker(window, cx);
                    page.select_section(Section::Providers, cx);
                    window.focus(&page.focus_handle, cx);
                }
                ModelPickerEvent::FocusEffort => {}
            },
        );
        window.focus(&picker.focus_handle(cx), cx);
        self.model_control.picker = Some((picker, subscription));
        self.open_dropdown = Some(target.trigger_id());
        cx.notify();
    }

    pub(super) fn close_settings_model_picker(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.model_control.picker = None;
        self.open_dropdown = None;
        window.focus(&self.model_control.trigger_focus, cx);
        cx.notify();
    }

    pub(super) fn settings_model_controls(
        &self,
        target: ModelTarget,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let micro = match &self.micro {
            Load::Ready(micro) => Some(micro),
            _ => None,
        };
        let default_effort = micro.map(|micro| micro.thinking).unwrap_or_default();
        let (raw_id, customized, effort) = match target {
            ModelTarget::NewThreads => (
                micro.and_then(|m| m.model.as_deref()),
                micro.is_some_and(|m| {
                    m.model.is_some() || m.provider.is_some() || m.thinking != Thinking::default()
                }),
                default_effort,
            ),
            ModelTarget::ScheduledTask => {
                let Some(form) = &self.automation_form else {
                    return div().into_any_element();
                };
                (
                    form.model
                        .as_ref()
                        .map(|(_, id)| id.as_str())
                        .or_else(|| micro.and_then(|m| m.model.as_deref())),
                    form.model.is_some() || form.thinking.is_some(),
                    form.thinking.unwrap_or(default_effort),
                )
            }
        };
        let model = self.model_control.model.as_ref();
        let available = model.is_some_and(|m| {
            let settings = SettingsStore::get(cx);
            matches!(&self.models, Load::Ready(choices) if choices.models.iter().any(|entry| entry.provider == m.provider && entry.id == m.id))
                && !settings.disabled_providers.contains(&m.provider)
                && !settings.hidden_models.get(&m.provider).is_some_and(|ids| ids.contains(&m.id))
        });
        let shown = model.filter(|_| available || raw_id.is_some());
        let label = shown
            .map(|m| {
                engine::friendly_model_name(&m.name, &m.id)
                    .map(str::to_owned)
                    .or_else(|| engine::known_model_name(&m.provider, &m.id))
                    .unwrap_or_else(|| m.id.clone())
            })
            .or_else(|| {
                raw_id.map(|query| {
                    let qualified = query.split_once('/');
                    qualified
                        .and_then(|(provider, id)| engine::known_model_name(provider, id))
                        .or_else(|| micro.and_then(|m| m.provider.as_deref()).and_then(|provider| {
                            engine::known_model_name(provider, query)
                        }))
                        .unwrap_or_else(|| query.to_owned())
                })
            })
            .unwrap_or_else(|| {
                if matches!(&self.models, Load::Ready(choices) if choices.models.is_empty() && choices.error.is_none()) {
                    "No providers available".to_owned()
                } else {
                    "Automatic".to_owned()
                }
            });
        let id = target.trigger_id();
        let open = self.open_dropdown == Some(id);
        let trigger = outline_button(id, theme)
            .debug_selector(move || id.into())
            .track_focus(&self.model_control.trigger_focus)
            .aria_label(format!("Model, {label}"))
            .aria_expanded(open)
            .max_w(px(216.).min((self.content_width(theme) - px(36.)).max(px(64.))))
            .when(open, |button| button.border_color(theme.border_focused))
            .when_some(shown, |button, m| {
                button.child(
                    ProviderInstanceIcon::model(&m.provider, &m.id)
                        .render(IconSize::Small.px(theme), theme),
                )
            })
            .tooltip(tooltip(label.clone()))
            .child(div().truncate_text().child(label))
            .child(icon(
                "chevron-down",
                IconSize::XSmall.rems(),
                theme.controls.ink,
            ))
            .on_click(cx.listener(move |page, _, window, cx| {
                page.open_settings_model_picker(target, window, cx)
            }));
        let menu = self
            .model_control
            .picker
            .as_ref()
            .filter(|_| open)
            .map(|(picker, _)| div().occlude().child(picker.clone()).into_any_element());
        let mut controls = default_controls(theme)
            .when(target == ModelTarget::ScheduledTask, |row| {
                row.justify_start()
            })
            .when(customized, |row| {
                let (id, label) = match target {
                    ModelTarget::NewThreads => {
                        ("reset-default-model", "Reset default model and effort")
                    }
                    ModelTarget::ScheduledTask => (
                        "reset-automation-model",
                        "Use the default model and effort for new threads",
                    ),
                };
                row.child(reset_button(id, label, theme).on_click(cx.listener(
                    move |page, _, _, cx| match target {
                        ModelTarget::NewThreads => page.change_micro(MicroChange::Model(None), cx),
                        ModelTarget::ScheduledTask => {
                            if let Some(form) = &mut page.automation_form {
                                form.model = None;
                                form.thinking = None;
                                page.refresh_model_default(cx);
                                cx.notify();
                            }
                        }
                    },
                )))
            })
            .child(self.default_popover(trigger, menu, theme, cx));
        if let Some(m) = model.filter(|m| available && m.levels.len() > 1) {
            let levels = m
                .levels
                .iter()
                .map(|level| (*level, effort_label(*level)))
                .collect::<Vec<_>>();
            let current = clamp_thinking_level(&m.levels, effort);
            controls = controls.child(self.default_select(
                target.effort_id(),
                "Reasoning effort",
                &levels,
                current,
                theme,
                cx,
                move |level, page, cx| match target {
                    ModelTarget::NewThreads => page.change_micro(MicroChange::Thinking(level), cx),
                    ModelTarget::ScheduledTask => {
                        if let Some(form) = &mut page.automation_form
                            && let Some(model) = &page.model_control.model
                        {
                            form.model = Some((model.provider.clone(), model.id.clone()));
                            form.thinking = Some(level);
                            page.refresh_model_default(cx);
                        }
                    }
                },
            ));
        }
        controls.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn default_select<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        title: &'static str,
        choices: &[(T, &'static str)],
        value: T,
        theme: &Theme,
        cx: &mut Context<Self>,
        change: impl Fn(T, &mut Self, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let active = choices
            .iter()
            .find(|(choice, _)| *choice == value)
            .map_or("", |(_, label)| *label);
        let open = self.open_dropdown == Some(id);
        let trigger = button(id, None, active, theme)
            .debug_selector(move || id.into())
            .aria_label(format!("{title}, {active}"))
            .aria_expanded(open)
            .when(open, |button| button.border_color(theme.border_focused))
            .child(icon(
                "chevron-down",
                IconSize::XSmall.rems(),
                theme.controls.ink,
            ))
            .on_click(cx.listener(move |page, _, _, cx| {
                page.open_dropdown = Some(id);
                cx.notify();
            }));
        let menu = open.then(|| {
            let items = choices
                .iter()
                .map(|(choice, label)| DropdownItem {
                    label: (*label).into(),
                    selected: *choice == value,
                    group: None,
                })
                .collect();
            let values = choices
                .iter()
                .map(|(choice, _)| *choice)
                .collect::<Vec<_>>();
            self.dropdown_menu(id, items, false, theme, cx, move |index, page, cx| {
                if let Some(value) = values.get(index) {
                    change(*value, page, cx);
                }
            })
            .into_any_element()
        });
        self.default_popover(trigger, menu, theme, cx)
    }

    fn default_popover(
        &self,
        trigger: Stateful<Div>,
        menu: Option<AnyElement>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .child(trigger)
            .when_some(menu, |container, menu| {
                container.child(self.dropdown_backdrop(cx)).child(
                    div()
                        .absolute()
                        .right_0()
                        .top(ButtonSize::Medium.rems() + theme.spacing(DynamicSpacing::Base04))
                        .child(
                            deferred(window_popover(Anchor::TopRight, None, px(0.), menu))
                                .with_priority(crate::components::MODAL_MENU),
                        ),
                )
            })
            .into_any_element()
    }
}

pub(super) fn default_controls(theme: &Theme) -> Div {
    div()
        .flex()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(theme.spacing(DynamicSpacing::Base06))
}

pub(super) fn reset_button(id: &'static str, label: &'static str, theme: &Theme) -> Stateful<Div> {
    icon_button(id, "refresh-cw", theme)
        .debug_selector(move || id.into())
        .aria_label(label)
        .tooltip(tooltip(label))
}

#[cfg(all(test, feature = "dev-control"))]
mod tests {
    use super::*;
    use crate::{composer, picker, text_input};
    use gpui::{size, Modifiers, TestAppContext, VisualTestContext};
    use micro_models::Catalog;
    use micro_types::ThinkingLevel;
    use std::cell::RefCell;

    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        cx.run_until_parked();
    }

    #[test]
    fn scheduled_task_picks_search_results_saves_effort_and_restores_inheritance() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.json");
        let catalog = Catalog::bundled();
        let mut choices = catalog.models().iter().filter(|model| {
            model.provider == "anthropic" && model.thinking_levels().contains(&ThinkingLevel::High)
        });
        let inherited = choices.next().unwrap();
        let target = choices.next().unwrap();
        let config = micro_settings::apply_at(
            &config_path,
            MicroChange::Model(Some((inherited.provider.clone(), inherited.id.clone()))),
        )
        .unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(dir.path().join("settings.json"), cx);
            theme::init(cx);
            automations::init(cx);
            engine::init(micro_session::SessionStore::in_memory(), cx);
            cx.bind_keys(text_input::key_bindings());
            cx.bind_keys(composer::key_bindings());
            cx.bind_keys(picker::key_bindings());
        });
        let (page, cx) = app.add_window_view(SettingsPage::new);
        cx.simulate_resize(size(px(1200.), px(1300.)));
        cx.run_until_parked();
        let launched = Rc::new(RefCell::new(None));
        cx.update(|_, cx| {
            let launched = launched.clone();
            cx.subscribe(&page, move |_, event, _| {
                if let SettingsPageEvent::RunAutomation(automation) = event {
                    *launched.borrow_mut() =
                        Some(automation.thread_state(automations::local_now()));
                }
            })
            .detach();
            page.update(cx, |page, cx| {
                page.models_task = None;
                page.micro = Load::Ready(config);
                page.models = Load::Ready(engine::AvailableModels {
                    models: vec![ModelChoice::from(inherited), ModelChoice::from(target)],
                    error: None,
                });
                page.select_section(Section::Automations, cx);
            });
        });
        cx.run_until_parked();
        click(cx, "new-automation");
        cx.update(|_, cx| {
            page.update(cx, |page, cx| {
                let form = page.automation_form.as_mut().unwrap();
                assert!(form.model.is_none());
                assert!(form.thinking.is_none());
                assert_eq!(page.model_control.model.as_ref().unwrap().id, inherited.id);
                form.name
                    .update(cx, |input, cx| input.set_text("Daily triage", cx));
                form.prompt
                    .update(cx, |input, cx| input.set_text("Review the build", cx));
                form.project = Some(dir.path().to_owned());
                cx.notify();
            });
        });
        click(cx, "automation-model");
        cx.simulate_input(&target.id);
        cx.run_until_parked();
        let model_row = cx.debug_bounds("model-option-0").unwrap();
        assert!(model_row.size.height >= px(28.));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let selection = Some((target.provider.clone(), target.id.clone()));
        cx.update(|window, cx| {
            assert_eq!(
                page.read(cx).automation_form.as_ref().unwrap().model,
                selection
            );
            assert!(page.read(cx).model_control.trigger_focus.is_focused(window));
        });
        click(cx, "automation-effort");
        click(cx, "automation-effort-1");
        click(cx, "automation-save");
        let persisted = dir.path().join("automations.json");
        let stored: Vec<Automation> =
            serde_json::from_slice(&std::fs::read(&persisted).unwrap()).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].model, selection);
        assert_eq!(stored[0].thinking, Some(target.thinking_levels()[1]));
        click(cx, "run-scheduled-task");
        assert_eq!(launched.borrow().as_ref().unwrap().model, selection);
        assert_eq!(
            launched.borrow().as_ref().unwrap().thinking,
            stored[0].thinking
        );
        click(cx, "edit-scheduled-task");
        cx.update(|_, cx| {
            assert_eq!(
                page.read(cx).automation_form.as_ref().unwrap().thinking,
                stored[0].thinking
            )
        });
        click(cx, "automation-model");
        cx.simulate_input(&inherited.id);
        cx.run_until_parked();
        click(cx, "model-option-0");
        cx.update(|_, cx| {
            assert_eq!(
                page.read(cx).automation_form.as_ref().unwrap().model,
                Some((inherited.provider.clone(), inherited.id.clone()))
            )
        });
        click(cx, "reset-automation-model");
        click(cx, "automation-save");
        let cleared: Vec<Automation> =
            serde_json::from_slice(&std::fs::read(&persisted).unwrap()).unwrap();
        assert_eq!(cleared[0].id, stored[0].id);
        assert_eq!(
            (cleared[0].model.as_ref(), cleared[0].thinking),
            (None, None)
        );
        assert_eq!(cleared[0].schedule, stored[0].schedule);
    }
}
