use super::*;
use crate::components::TruncateText;

pub(super) struct ProviderModelsSection;

impl ProviderModelsSection {
    pub(super) fn render(
        page: &SettingsPage,
        provider: &str,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .child(group_caption("Models", theme))
            .when_some(
                page.provider_errors.models.get(provider),
                |section, error| {
                    section.child(inline_failure("provider-models-error", error, theme))
                },
            );
        let models = match &page.models {
            Load::Loading => return section.child(loading_card("Loading models…", theme)),
            Load::Failed(error) => {
                return section.child(inline_failure("provider-model-load-error", error, theme))
            }
            Load::Ready(choices) => {
                if provider == micro_auth::OPENAI_CODEX
                    && let Some(error) = &choices.error
                {
                    section =
                        section.child(inline_failure("provider-model-load-error", error, theme));
                }
                &choices.models
            }
        };
        let catalog: Vec<_> = models
            .iter()
            .filter(|model| model.provider == provider)
            .collect();
        let query = page
            .provider_model_filter
            .read(cx)
            .text()
            .trim()
            .to_lowercase();
        let rows = catalog
            .iter()
            .filter(|model| {
                query.is_empty()
                    || model.id.to_lowercase().contains(&query)
                    || model.name.to_lowercase().contains(&query)
            })
            .map(|model| {
                Self::row(
                    page,
                    model,
                    model.display_qualifier(catalog.iter().copied()),
                    theme,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let count = rows.len();
        if catalog.len() > 1 {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(theme.spacing(DynamicSpacing::Base08))
                    .px(theme.spacing(DynamicSpacing::Base16))
                    .child(
                        field_frame(
                            page.provider_model_filter
                                .focus_handle(cx)
                                .is_focused(window),
                            theme,
                        )
                        .w(px(224.))
                        .min_w_0()
                        .child(page.provider_model_filter.clone()),
                    )
                    .child(
                        div()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(format!("{count} models")),
                    ),
            );
        }
        section.child(
            div()
                .px(theme.spacing(DynamicSpacing::Base08))
                .py(theme.spacing(DynamicSpacing::Base08))
                .children(rows),
        )
    }

    fn row(
        page: &SettingsPage,
        model: &ModelChoice,
        qualifier: Option<String>,
        theme: &Theme,
        cx: &mut Context<SettingsPage>,
    ) -> AnyElement {
        let visible = !SettingsStore::get(cx)
            .hidden_models
            .get(&model.provider)
            .is_some_and(|ids| ids.contains(&model.id));
        let favorite = page.provider_favorites.iter().any(|star| star.is(model));
        let target = model.clone();
        let (provider, id) = (model.provider.clone(), model.id.clone());
        let label = if favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        let hover = theme.control_hover();
        div()
            .flex()
            .items_center()
            .gap(theme.spacing(DynamicSpacing::Base08))
            .px(theme.spacing(DynamicSpacing::Base06))
            .min_h(theme.spacing(DynamicSpacing::Base32))
            .rounded(RADIUS_MD)
            .hover(move |row| row.bg(hover))
            .child(
                icon_button(
                    SharedString::from(format!("favorite-{provider}-{id}")),
                    if favorite { "star-filled" } else { "star" },
                    theme,
                )
                .aria_label(label)
                .tooltip(tooltip(label))
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let Err(error) = crate::model_picker::toggle_model_favorite(
                        &mut page.provider_favorites,
                        &target,
                    ) {
                        page.provider_errors
                            .models
                            .insert(target.provider.clone(), error.to_string());
                    } else {
                        page.provider_errors.models.remove(&target.provider);
                    }
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id(format!("provider-model-name-{}", model.id))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(theme.spacing(DynamicSpacing::Base06))
                    .tooltip(tooltip(format!("{}/{}", model.provider, model.id)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate_text()
                            .text_size(LabelSize::Default.rems())
                            .child(model.name.clone()),
                    )
                    .children(qualifier.map(|qualifier| {
                        div()
                            .min_w_0()
                            .truncate_text()
                            .text_size(LabelSize::Small.rems())
                            .text_color(theme.text_muted)
                            .child(qualifier)
                    })),
            )
            .child(page.toggle(
                format!("Show {} in the model picker", model.name),
                visible,
                true,
                theme,
                cx,
                move |show, _, cx| {
                    SettingsStore::update(cx, |settings| {
                        let ids = settings.hidden_models.entry(provider.clone()).or_default();
                        if show {
                            ids.remove(&id);
                        } else {
                            ids.insert(id.clone());
                        }
                        if ids.is_empty() {
                            settings.hidden_models.remove(&provider);
                        }
                    });
                },
            ))
            .into_any_element()
    }
}
