//! A searchable model catalog with a provider rail and persistent favorites.

mod content;
mod model_list_row;
mod sidebar;

use content::ModelPickerContent;
use model_list_row::ModelListRow;
use sidebar::ModelPickerSidebar;

use std::{collections::HashSet, fs, io, ops::Range, path::PathBuf};

use anyhow::Result;
use gpui::{
    prelude::*, AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, SharedString, Subscription, WeakEntity, Window,
};
use serde::{Deserialize, Serialize};

use crate::{
    components::outline_button,
    engine::{self, ModelChoice},
    fuzzy::{match_strings, StringMatchCandidate},
    picker::{Picker, PickerDelegate},
    settings::SettingsStore,
    theme::{sizes::PICKER_MAX_HEIGHT, ActiveThemeExt, DynamicSpacing, LabelSize},
};

const MAX_MATCHES: usize = 1000;
const FAVORITES_FILE: &str = "favorite_models.json";

pub enum ModelPickerEvent {
    Picked(ModelChoice),
    FocusEffort,
    OpenProviders,
    Dismissed,
}

/// The floating card that holds the model list.
pub struct ProviderModelPicker {
    docked: bool,
    picker: Entity<Picker<ModelPickerDelegate>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ModelPickerEvent> for ProviderModelPicker {}

impl Focusable for ProviderModelPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl ProviderModelPicker {
    pub fn new(
        current: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_catalog(current, None, window, cx)
    }

    pub(super) fn with_catalog(
        current: Option<(String, String)>,
        models: Option<engine::AvailableModels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let delegate = ModelPickerDelegate::new(current, cx.weak_entity(), cx.focus_handle());
        let picker = cx.new(|cx| Picker::new(delegate, window, cx).max_height(PICKER_MAX_HEIGHT));
        let subscriptions = vec![cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(ModelPickerEvent::Dismissed)
        })];
        Self::load_models(models, window, cx);
        Self {
            docked: false,
            picker,
            _subscriptions: subscriptions,
        }
    }
    fn load_models(
        models: Option<engine::AvailableModels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let favorites = cx
                .background_executor()
                .spawn(async move { load_favorites() })
                .await;
            let result = match models {
                Some(choices) => Ok(choices),
                None => crate::tokio_bridge::Tokio::spawn(cx, engine::model_choices())
                    .await
                    .map_err(anyhow::Error::from)
                    .and_then(|result| result),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let engine::AvailableModels { mut models, error } = match result {
                    Ok(choices) => choices,
                    Err(error) => {
                        this.picker.update(cx, |picker, cx| {
                            picker.delegate.load_error = Some(format!("{error:#}").into());
                            picker.refresh(window, cx);
                        });
                        return;
                    }
                };
                let settings = SettingsStore::get(cx);
                models.retain(|model| {
                    !settings.disabled_providers.contains(&model.provider)
                        && !settings
                            .hidden_models
                            .get(&model.provider)
                            .is_some_and(|hidden| hidden.contains(&model.id))
                });
                for model in &mut models {
                    if let Some(label) = settings.provider_names.get(&model.provider) {
                        model.provider_name.clone_from(label);
                    }
                }
                this.picker.update(cx, |picker, cx| {
                    picker.delegate.load_error = error.map(Into::into);
                    picker.delegate.tab =
                        opening_tab(&models, &favorites, picker.delegate.current.as_ref());
                    picker.delegate.sidebar.set_providers(&models);
                    picker.delegate.models = Some(models);
                    picker.delegate.favorites = favorites;
                    picker.refresh(window, cx);
                });
            });
        })
        .detach();
    }
    #[cfg(all(test, feature = "dev-control"))]
    pub(super) fn for_test(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut delegate = ModelPickerDelegate::new(None, cx.weak_entity(), cx.focus_handle());
        delegate.models = Some(Vec::new());
        Self {
            docked: true,
            picker: cx.new(|cx| Picker::new(delegate, window, cx)),
            _subscriptions: Vec::new(),
        }
    }

    pub fn with_effort(mut self) -> Self {
        self.docked = true;
        self
    }

    pub fn handle_shortcut(
        owner: &Entity<Self>,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let picker = owner.read(cx).picker.clone();
        ModelPickerContent::shortcut(&picker, event, window, cx)
    }
}

impl Render for ProviderModelPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ModelPickerContent::render(&self.picker, self.docked, window, cx)
    }
}

/// A model the user starred, persisted across sessions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct FavoriteModel {
    provider: String,
    id: String,
}

impl FavoriteModel {
    pub(super) fn is(&self, model: &ModelChoice) -> bool {
        self.provider == model.provider && self.id == model.id
    }
}

fn favorites_path() -> PathBuf {
    SettingsStore::config_dir().join(FAVORITES_FILE)
}

/// The starred models; none when the file is missing or unreadable.
pub(super) fn load_favorites() -> Vec<FavoriteModel> {
    let path = favorites_path();
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            log::warn!("failed to read {}: {error}", path.display());
            return Vec::new();
        }
    };
    serde_json::from_str(&contents).unwrap_or_else(|error| {
        log::warn!("failed to parse {}: {error}", path.display());
        Vec::new()
    })
}

fn save_favorites(favorites: &[FavoriteModel]) -> Result<()> {
    let path = favorites_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_json::to_string_pretty(favorites)?)?;
    Ok(())
}

pub(super) fn toggle_model_favorite(
    favorites: &mut Vec<FavoriteModel>,
    model: &ModelChoice,
) -> Result<()> {
    let mut next = favorites.clone();
    if let Some(index) = next.iter().position(|favorite| favorite.is(model)) {
        next.remove(index);
    } else {
        next.push(FavoriteModel {
            provider: model.provider.clone(),
            id: model.id.clone(),
        });
    }
    save_favorites(&next)?;
    *favorites = next;
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
struct PickerEntry {
    /// Index into the delegate's models.
    index: usize,
    /// Byte ranges of the matched characters in the model's name.
    highlights: Vec<Range<usize>>,
    is_favorite: bool,
}

fn is_target(model: &ModelChoice, target: Option<&(String, String)>) -> bool {
    target.is_some_and(|(provider, id)| *provider == model.provider && *id == model.id)
}

/// The rail scopes browsing to favorites or one provider. Text searches the entire catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ModelTab {
    Favorites,
    Provider(String),
}

fn opening_tab(
    models: &[ModelChoice],
    favorites: &[FavoriteModel],
    current: Option<&(String, String)>,
) -> ModelTab {
    if favorites
        .iter()
        .any(|favorite| models.iter().any(|model| favorite.is(model)))
    {
        return ModelTab::Favorites;
    }
    models
        .iter()
        .find(|model| is_target(model, current))
        .or_else(|| models.first())
        .map_or(ModelTab::Favorites, |model| {
            ModelTab::Provider(model.provider.clone())
        })
}

fn build_rows(
    models: &[ModelChoice],
    favorites: &[FavoriteModel],
    tab: &ModelTab,
    query: &str,
) -> Vec<PickerEntry> {
    let is_favorite = |model: &ModelChoice| favorites.iter().any(|favorite| favorite.is(model));
    if !query.trim().is_empty() {
        let display_names: Vec<_> = models
            .iter()
            .enumerate()
            .map(|(index, model)| {
                StringMatchCandidate::new(index, &format!("{}/{}", model.provider_name, model.name))
            })
            .collect();
        let mut matches: Vec<_> = match_strings(&display_names, query, false, true, MAX_MATCHES)
            .into_iter()
            .map(|found| {
                let model = &models[found.candidate_id];
                let name_start = model.provider_name.len() + 1;
                PickerEntry {
                    index: found.candidate_id,
                    highlights: found
                        .ranges()
                        .filter(|range| range.end > name_start)
                        .map(|range| range.start.saturating_sub(name_start)..range.end - name_start)
                        .collect(),
                    is_favorite: is_favorite(model),
                }
            })
            .collect();
        if matches.len() < MAX_MATCHES {
            let found: HashSet<_> = matches.iter().map(|entry| entry.index).collect();
            let ids: Vec<_> = models
                .iter()
                .enumerate()
                .filter(|(ix, _)| !found.contains(ix))
                .map(|(ix, model)| {
                    StringMatchCandidate::new(ix, &format!("{}/{}", model.provider, model.id))
                })
                .collect();
            matches.extend(
                match_strings(&ids, query, false, true, MAX_MATCHES - matches.len())
                    .into_iter()
                    .map(|item| PickerEntry {
                        index: item.candidate_id,
                        highlights: Vec::new(),
                        is_favorite: is_favorite(&models[item.candidate_id]),
                    }),
            );
        }
        return matches;
    }

    let mut entries: Vec<_> = models
        .iter()
        .enumerate()
        .filter_map(|(index, model)| {
            let favorite = is_favorite(model);
            let include = match tab {
                ModelTab::Favorites => favorite,
                ModelTab::Provider(provider) => &model.provider == provider,
            };
            include.then_some(PickerEntry {
                index,
                highlights: Vec::new(),
                is_favorite: favorite,
            })
        })
        .collect();
    if matches!(tab, ModelTab::Provider(_)) {
        entries.sort_by_key(|entry| !entry.is_favorite);
    }
    entries
}

/// Where the selection lands after the rows change: on `preferred` when it
/// is listed, else on the current model, else on the first model.
fn initial_selection(
    rows: &[PickerEntry],
    models: &[ModelChoice],
    preferred: Option<&(String, String)>,
    current: Option<&(String, String)>,
) -> usize {
    let position = |target: Option<&(String, String)>| {
        target?;
        rows.iter()
            .position(|entry| is_target(&models[entry.index], target))
    };
    position(preferred)
        .or_else(|| position(current))
        .unwrap_or(0)
}

/// "200K", "1M": a context window in a few characters.
fn context_label(tokens: u32) -> String {
    match tokens {
        0 => String::new(),
        tokens if tokens >= 1_000_000 => {
            let millions = format!("{:.1}", tokens as f32 / 1_000_000.);
            format!("{}M", millions.trim_end_matches(".0"))
        }
        tokens => format!("{}K", tokens.div_ceil(1000)),
    }
}

pub struct ModelPickerDelegate {
    owner: WeakEntity<ProviderModelPicker>,
    /// `None` until the models load.
    models: Option<Vec<ModelChoice>>,
    favorites: Vec<FavoriteModel>,
    tab: ModelTab,
    current: Option<(String, String)>,
    load_error: Option<SharedString>,
    rows: Vec<PickerEntry>,
    sidebar: ModelPickerSidebar,
    /// Whether a query is narrowing the list, which drops the sections.
    searching: bool,
    selected_index: usize,
    /// The model to keep selected through the next rebuild of the entries.
    pending_selection: Option<(String, String)>,
}

impl ModelPickerDelegate {
    fn new(
        current: Option<(String, String)>,
        owner: WeakEntity<ProviderModelPicker>,
        rail_focus: FocusHandle,
    ) -> Self {
        Self {
            owner,
            models: None,
            tab: ModelTab::Favorites,
            favorites: Vec::new(),
            current,
            load_error: None,
            rows: Vec::new(),
            sidebar: ModelPickerSidebar::new(rail_focus),
            searching: false,
            selected_index: 0,
            pending_selection: None,
        }
    }

    fn toggle_favorite(&mut self, model: &ModelChoice) {
        if let Err(error) = toggle_model_favorite(&mut self.favorites, model) {
            log::warn!("failed to save favorite models: {error:#}");
        }
        self.pending_selection = Some((model.provider.clone(), model.id.clone()));
    }

    fn selected_model(&self) -> Option<&ModelChoice> {
        self.models
            .as_ref()?
            .get(self.rows.get(self.selected_index)?.index)
    }

    fn open_providers(&self, cx: &mut Context<Picker<Self>>) {
        let _ = self
            .owner
            .update(cx, |_, cx| cx.emit(ModelPickerEvent::OpenProviders));
    }
}

impl PickerDelegate for ModelPickerDelegate {
    type ListItem = AnyElement;

    fn match_count(&self) -> usize {
        self.rows.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.selected_index = ix.min(self.rows.len().saturating_sub(1));
        cx.notify();
    }

    fn placeholder_text(&self) -> SharedString {
        "Search models...".into()
    }

    fn no_matches_text(&self) -> Option<SharedString> {
        if let Some(error) = &self.load_error {
            return Some(error.clone());
        }
        Some(match self.models {
            None => "Loading models…".into(),
            Some(ref models) if models.is_empty() => "Connect a provider to choose a model".into(),
            Some(_) if !self.searching && self.tab == ModelTab::Favorites => {
                "No favorites yet".into()
            }
            Some(_) => "No models found".into(),
        })
    }

    fn update_matches(&mut self, query: &str, _: &mut Window, _: &mut Context<Picker<Self>>) {
        let models = self.models.as_deref().unwrap_or_default();
        self.searching = !query.trim().is_empty();
        self.rows = build_rows(models, &self.favorites, &self.tab, query);
        self.selected_index = initial_selection(
            &self.rows,
            models,
            self.pending_selection.take().as_ref(),
            self.current.as_ref(),
        );
    }

    fn confirm(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(model) = self.selected_model().cloned() else {
            return;
        };
        self.current = Some((model.provider.clone(), model.id.clone()));
        cx.notify();
        let event = ModelPickerEvent::Picked(model);
        let _ = self.owner.update(cx, |_, cx| cx.emit(event));
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let entry = self.rows.get(ix)?;
        let models = self.models.as_ref()?;
        let model = models.get(entry.index)?;
        Some(
            ModelListRow {
                model,
                qualifier: model.display_qualifier(models),
                ix,
                entry,
                highlighted: selected,
                current: is_target(model, self.current.as_ref()),
                favorites_tab: !self.searching && self.tab == ModelTab::Favorites,
            }
            .render(window, cx),
        )
    }

    fn search_icon(&self) -> bool {
        true
    }

    fn render_sidebar(
        &self,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<AnyElement> {
        self.has_sidebar()
            .then(|| self.sidebar.render(&self.tab, window, cx))
    }

    fn render_footer(&self, _: &mut Window, cx: &mut Context<Picker<Self>>) -> Option<AnyElement> {
        if let Some(error) = &self.load_error {
            return Some(
                gpui::div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(cx.theme().spacing(DynamicSpacing::Base08))
                    .when(!self.rows.is_empty(), |row| {
                        row.child(
                            gpui::div()
                                .min_w_0()
                                .flex_1()
                                .text_size(LabelSize::Small.rems())
                                .text_color(cx.theme().text_muted)
                                .child(error.clone()),
                        )
                    })
                    .child(
                        outline_button("retry-model-list", cx.theme())
                            .debug_selector(|| "retry-model-list".into())
                            .child("Retry")
                            .on_click(cx.listener(|picker, _, window, cx| {
                                picker.delegate.load_error = None;
                                if picker.delegate.models.as_ref().is_some_and(Vec::is_empty) {
                                    picker.delegate.models = None;
                                }
                                let _ = picker.delegate.owner.update(cx, |_, cx| {
                                    ProviderModelPicker::load_models(None, window, cx)
                                });
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
        }
        self.models.as_ref().filter(|models| models.is_empty())?;
        Some(
            gpui::div()
                .flex()
                .justify_center()
                .child(
                    outline_button("model-picker-add-provider", cx.theme())
                        .debug_selector(|| "model-picker-add-provider".into())
                        .child("Open provider settings")
                        .on_click(
                            cx.listener(|picker, _, _, cx| picker.delegate.open_providers(cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl ModelPickerDelegate {
    fn has_sidebar(&self) -> bool {
        !self.searching && !self.sidebar.providers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "dev-control")]
    use crate::{picker, text_input, theme};
    #[cfg(feature = "dev-control")]
    use gpui::{Modifiers, TestAppContext};
    #[cfg(feature = "dev-control")]
    use std::{cell::RefCell, rc::Rc};

    fn model(provider: &str, name: &str) -> ModelChoice {
        ModelChoice {
            provider: provider.into(),
            provider_name: provider.into(),
            id: name.to_lowercase().replace(' ', "-"),
            name: name.into(),
            context_window: 200_000,
            levels: vec![micro_types::ThinkingLevel::Off],
        }
    }

    fn catalog() -> Vec<ModelChoice> {
        vec![
            model("anthropic", "Claude Sonnet 4.5"),
            model("anthropic", "Claude Opus 4.1"),
            model("openai", "GPT-5"),
            model("openai", "GPT-5 Mini"),
            model("ollama", "Mistral"),
        ]
    }

    fn favorite(provider: &str, id: &str) -> FavoriteModel {
        FavoriteModel {
            provider: provider.into(),
            id: id.into(),
        }
    }

    fn describe(rows: &[PickerEntry], models: &[ModelChoice]) -> Vec<String> {
        rows.iter()
            .map(|entry| {
                format!(
                    "{}{}",
                    models[entry.index].name,
                    if entry.is_favorite { " *" } else { "" }
                )
            })
            .collect()
    }

    #[test]
    fn provider_tab_lists_only_its_models() {
        let models = catalog();
        let rows = build_rows(&models, &[], &ModelTab::Provider("openai".into()), "");
        assert_eq!(describe(&rows, &models), ["GPT-5", "GPT-5 Mini"]);
    }

    #[test]
    fn favorites_tab_lists_starred_models() {
        let models = catalog();
        let favorites = [favorite("openai", "gpt-5-mini")];
        let rows = build_rows(&models, &favorites, &ModelTab::Favorites, "");
        assert_eq!(describe(&rows, &models), ["GPT-5 Mini *"]);
    }

    #[test]
    fn query_filters_without_sections() {
        let models = catalog();
        let rows = build_rows(
            &models,
            &[],
            &ModelTab::Provider("anthropic".into()),
            "mini",
        );
        assert_eq!(describe(&rows, &models), vec!["GPT-5 Mini"]);
        let rows = build_rows(
            &models,
            &[],
            &ModelTab::Provider("anthropic".into()),
            "ollama",
        );
        assert_eq!(describe(&rows, &models), vec!["Mistral"]);
    }

    #[test]
    fn shared_display_names_keep_each_model_searchable_by_its_id() {
        let mut primary = model("openai", "Shared model");
        primary.id = "research/primary".into();
        let mut alternate = primary.clone();
        alternate.id = "research/alternate".into();
        let mut other_provider = primary.clone();
        other_provider.provider = "anthropic".into();
        other_provider.provider_name = "Anthropic".into();
        let models = [primary, alternate, other_provider];

        let rows = build_rows(&models, &[], &ModelTab::Favorites, "shared model");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            models[0].display_qualifier(&models).as_deref(),
            Some("research/primary")
        );
        assert_eq!(
            models[2].display_qualifier(&models).as_deref(),
            Some("Anthropic")
        );
        let rows = build_rows(&models, &[], &ModelTab::Favorites, "research/alternate");
        assert_eq!(rows.len(), 1);
        assert_eq!(models[rows[0].index].id, "research/alternate");
        assert!(rows[0].highlights.is_empty());
    }

    #[test]
    fn highlights_are_relative_to_the_model_name() {
        let models = catalog();
        let rows = build_rows(
            &models,
            &[],
            &ModelTab::Provider("anthropic".into()),
            "opus",
        );
        assert_eq!(rows[0].highlights, vec![7..11]);
        let rows = build_rows(
            &models,
            &[],
            &ModelTab::Provider("anthropic".into()),
            "ollmis",
        );
        assert_eq!(rows[0].highlights, vec![0..3]);
    }

    #[test]
    fn selection_tracks_current_and_preferred_models() {
        let models = catalog();
        let rows = build_rows(&models, &[], &ModelTab::Provider("anthropic".into()), "");
        let target = ("anthropic".into(), "claude-opus-4.1".into());
        assert_eq!(initial_selection(&rows, &models, None, Some(&target)), 1);
        assert_eq!(initial_selection(&rows, &models, None, None), 0);
        assert_eq!(initial_selection(&[], &[], None, None), 0);
    }

    #[test]
    fn only_live_favorites_change_the_opening_tab() {
        let models = catalog();
        let target = ("openai".into(), "gpt-5".into());
        assert_eq!(
            opening_tab(&models, &[favorite("other", "gone")], Some(&target)),
            ModelTab::Provider("openai".into())
        );
        assert_eq!(
            opening_tab(
                &models,
                &[favorite("anthropic", "claude-opus-4.1")],
                Some(&target)
            ),
            ModelTab::Favorites
        );
    }

    #[test]
    fn search_accepts_the_catalog_id_without_highlighting_unrelated_text() {
        let mut models = catalog();
        models[0].id = "deployment-496".into();
        let rows = build_rows(&models, &[], &ModelTab::Favorites, "496");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].index, 0);
        assert!(rows[0].highlights.is_empty());
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn picker_offers_retry_while_models_from_other_providers_can_be_selected() {
        let directory = tempfile::tempdir().unwrap();
        let mut app = TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::install_test_theme(cx);
            cx.bind_keys(text_input::key_bindings());
            cx.bind_keys(picker::key_bindings());
        });
        let (owner, cx) = app.add_window_view(|window, cx| {
            let listing = engine::AvailableModels {
                models: vec![model("anthropic", "Writer")],
                error: Some("Codex model listing returned HTTP 503".into()),
            };
            let owner = ProviderModelPicker::with_catalog(None, Some(listing), window, cx);
            window.focus(&owner.focus_handle(cx), cx);
            owner
        });
        let chosen = Rc::new(RefCell::new(None));
        cx.update(|_, cx| {
            let chosen = chosen.clone();
            cx.subscribe(&owner, move |_, event, _| {
                if let ModelPickerEvent::Picked(model) = event {
                    *chosen.borrow_mut() =
                        Some((model.provider.clone(), model.id.clone(), model.name.clone()));
                }
            })
            .detach();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("retry-model-list").is_some());
        let row = cx.debug_bounds("model-option-0").unwrap();
        cx.simulate_click(row.center(), Modifiers::default());
        assert_eq!(
            *chosen.borrow(),
            Some((
                "anthropic".to_owned(),
                "writer".to_owned(),
                "Writer".to_owned()
            ))
        );
    }

    #[cfg(feature = "dev-control")]
    #[test]
    fn native_picker_search_rail_shortcuts_and_pointer_select_live_rows() {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            theme::install_test_theme(cx);
            cx.bind_keys(text_input::key_bindings());
            cx.bind_keys(picker::key_bindings());
        });
        let (owner, cx) = app.add_window_view(|window, cx: &mut Context<ProviderModelPicker>| {
            let models = catalog();
            let mut delegate = ModelPickerDelegate::new(
                Some(("openai".into(), "gpt-5".into())),
                cx.weak_entity(),
                cx.focus_handle(),
            );
            delegate.tab = opening_tab(&models, &[], delegate.current.as_ref());
            delegate.sidebar.set_providers(&models);
            delegate.models = Some(models);
            let picker = cx.new(|cx| Picker::new(delegate, window, cx));
            window.focus(&picker.focus_handle(cx), cx);
            ProviderModelPicker {
                docked: true,
                picker,
                _subscriptions: Vec::new(),
            }
        });
        let picked = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let picked = picked.clone();
            cx.subscribe(&owner, move |_, event, _| {
                picked.borrow_mut().push(match event {
                    ModelPickerEvent::FocusEffort => "effort".to_owned(),
                    ModelPickerEvent::OpenProviders => "providers".to_owned(),
                    ModelPickerEvent::Picked(model) => model.id.clone(),
                    ModelPickerEvent::Dismissed => "dismissed".to_owned(),
                });
            })
            .detach();
        });
        cx.simulate_keystrokes("left");
        cx.update(|window, cx| {
            let picker = owner.read(cx).picker.read(cx);
            assert!(picker.delegate.sidebar.has_focus(window));
        });
        cx.simulate_keystrokes("home down enter");
        cx.update(|window, cx| {
            let picker = owner.read(cx).picker.read(cx);
            assert_eq!(picker.delegate.tab, ModelTab::Provider("anthropic".into()));
            assert!(picker.focus_handle(cx).is_focused(window));
        });
        cx.simulate_keystrokes("cmd-2");
        assert_eq!(picked.borrow().last().unwrap(), "claude-opus-4.1");
        cx.simulate_keystrokes("right");
        assert_eq!(picked.borrow().last().unwrap(), "effort");
        cx.simulate_keystrokes("cmd-shift-down");
        cx.simulate_keystrokes("m i n i");
        cx.update(|_, cx| {
            let picker = owner.read(cx).picker.read(cx);
            assert_eq!(picker.query(cx), "mini");
            assert!(!picker.delegate.has_sidebar());
            assert_eq!(picker.delegate.selected_model().unwrap().id, "gpt-5-mini");
        });
        cx.simulate_keystrokes("left right");
        assert_eq!(picked.borrow().last().unwrap(), "effort");
        let row = cx.debug_bounds("model-option-0").unwrap();
        cx.simulate_click(row.center(), Modifiers::default());
        assert_eq!(picked.borrow().last().unwrap(), "gpt-5-mini");

        cx.update(|window, cx| {
            let picker = owner.read(cx).picker.clone();
            picker.update(cx, |picker, cx| {
                picker.delegate.models = Some(Vec::new());
                picker.delegate.sidebar.set_providers(&[]);
                picker.refresh(window, cx);
            });
        });
        cx.run_until_parked();
        let settings = cx.debug_bounds("model-picker-add-provider").unwrap();
        cx.simulate_click(settings.center(), Modifiers::default());
        assert_eq!(picked.borrow().last().unwrap(), "providers");
    }

    #[test]
    fn context_windows_read_short() {
        assert_eq!(context_label(200_000), "200K");
        assert_eq!(context_label(1_000_000), "1M");
        assert_eq!(context_label(1_048_576), "1M");
        assert_eq!(context_label(1_500_000), "1.5M");
        assert_eq!(context_label(131_072), "132K");
    }
}
