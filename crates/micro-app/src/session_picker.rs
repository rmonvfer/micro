//! A searchable list of micro's saved sessions, for bringing a conversation
//! back as a thread: one archived from the sidebar, or one started from
//! micro's terminal interface.

use std::{collections::HashSet, path::PathBuf};

use gpui::{
    div, prelude::*, px, AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, HighlightStyle, SharedString, StyledText, Subscription, WeakEntity,
    Window,
};
use micro_session::SessionMeta;

use crate::{
    composer_menus::{self, match_names},
    picker::{Picker, PickerDelegate},
    process_info::shorten_home,
    sidebar::relative_age,
    store::project_name,
    theme::{self, ActiveThemeExt},
};

const WIDTH: f32 = 520.;
const LIST_MAX_HEIGHT: f32 = 420.;
const ROW_HEIGHT: f32 = 44.;

/// A saved session the user chose to open.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedSession {
    pub id: String,
    pub title: String,
    pub workspace: PathBuf,
    pub parent: Option<String>,
    /// The provider and model the session last used.
    pub model: Option<(String, String)>,
}

impl From<&SessionMeta> for SavedSession {
    fn from(session: &SessionMeta) -> Self {
        Self {
            id: session.id.clone(),
            title: title_of(session),
            workspace: session.workspace.clone(),
            parent: session.parent.clone(),
            model: session
                .model_id
                .split_once('/')
                .map(|(provider, id)| (provider.to_string(), id.to_string())),
        }
    }
}

pub enum SessionPickerEvent {
    Open(SavedSession),
    Dismissed,
}

pub struct SessionPicker {
    picker: Entity<Picker<SessionPickerDelegate>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SessionPickerEvent> for SessionPicker {}

impl Focusable for SessionPicker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.picker.focus_handle(cx)
    }
}

impl SessionPicker {
    /// `open` holds the ids of sessions already shown as threads.
    pub fn new(open: HashSet<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let delegate = SessionPickerDelegate {
            owner: cx.weak_entity(),
            sessions: None,
            matches: Vec::new(),
            selected_index: 0,
        };
        let picker = cx.new(|cx| Picker::new(delegate, window, cx).max_height(px(LIST_MAX_HEIGHT)));
        let subscriptions = vec![cx.subscribe(&picker, |_, _, _: &DismissEvent, cx| {
            cx.emit(SessionPickerEvent::Dismissed)
        })];
        let store = crate::engine::session_store(cx).clone();
        cx.spawn_in(window, async move |this, cx| {
            let listed = crate::tokio_bridge::Tokio::spawn(cx, async move {
                store.list().await.unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            let sessions = worth_offering(listed, &open);
            let _ = this.update_in(cx, |this, window, cx| {
                this.picker.update(cx, |picker, cx| {
                    picker.delegate.sessions = Some(sessions);
                    picker.refresh(window, cx);
                });
            });
        })
        .detach();
        Self {
            picker,
            _subscriptions: subscriptions,
        }
    }
}

/// Sessions with something in them that are not open already, newest first.
pub(super) fn worth_offering(
    mut sessions: Vec<SessionMeta>,
    open: &HashSet<String>,
) -> Vec<SessionMeta> {
    sessions.retain(|session| session.message_count > 0 && !open.contains(&session.id));
    sessions.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
    sessions
}

pub(super) fn title_of(session: &SessionMeta) -> String {
    match session.title.trim() {
        "" => "Untitled".to_string(),
        title => title.to_string(),
    }
}

/// Where a session worked, as the list names it: a chat, or its folder.
pub(super) fn place_of(session: &SessionMeta) -> String {
    let chats = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".harness").join("chats"));
    match chats.is_some_and(|chats| session.workspace.starts_with(chats)) {
        true => "Chat".to_string(),
        false => project_name(&session.workspace),
    }
}

impl Render for SessionPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        composer_menus::popover(theme::RADIUS_XL, &theme)
            .border_color(theme.hairline())
            .w(px(WIDTH))
            .child(self.picker.clone())
    }
}

pub struct SessionPickerDelegate {
    owner: WeakEntity<SessionPicker>,
    /// `None` until the sessions load.
    sessions: Option<Vec<SessionMeta>>,
    /// Indexes into `sessions` with the matched ranges of their titles.
    matches: Vec<(usize, Vec<std::ops::Range<usize>>)>,
    selected_index: usize,
}

impl PickerDelegate for SessionPickerDelegate {
    type ListItem = AnyElement;

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn selected_index(&self) -> usize {
        self.selected_index
    }

    fn set_selected_index(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.selected_index = ix.min(self.matches.len().saturating_sub(1));
        cx.notify();
    }

    fn placeholder_text(&self) -> SharedString {
        "Search earlier sessions".into()
    }

    fn no_matches_text(&self) -> Option<SharedString> {
        Some(match self.sessions {
            None => "Loading sessions…".into(),
            Some(_) => "No earlier sessions".into(),
        })
    }

    fn update_matches(&mut self, query: &str, _: &mut Window, _: &mut Context<Picker<Self>>) {
        let sessions = self.sessions.as_deref().unwrap_or_default();
        let titles: Vec<String> = sessions.iter().map(title_of).collect();
        self.matches = match query.trim().is_empty() {
            true => (0..sessions.len())
                .map(|index| (index, Vec::new()))
                .collect(),
            false => match_names(titles.iter().map(String::as_str), query)
                .into_iter()
                .map(|matched| (matched.index, matched.highlights))
                .collect(),
        };
        self.selected_index = 0;
    }

    fn confirm(&mut self, _: &mut Window, cx: &mut Context<Picker<Self>>) {
        let Some(session) = self
            .matches
            .get(self.selected_index)
            .and_then(|(index, _)| self.sessions.as_ref()?.get(*index))
        else {
            return;
        };
        let saved = SavedSession::from(session);
        let _ = self
            .owner
            .update(cx, |_, cx| cx.emit(SessionPickerEvent::Open(saved)));
    }

    fn render_match(
        &self,
        ix: usize,
        selected: bool,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> Option<Self::ListItem> {
        let theme = cx.theme().clone();
        let (index, highlights) = self.matches.get(ix)?;
        let session = self.sessions.as_ref()?.get(*index)?;
        let highlight = HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..Default::default()
        };
        // A chat's folder says nothing useful; a project's path says where.
        let place = match place_of(session).as_str() {
            "Chat" => "Chat".to_string(),
            _ => shorten_home(&session.workspace),
        };
        let detail = format!("{} messages · {place}", session.message_count);
        let row_hover = theme.control_hover();
        let row_active = theme.control_active();
        let hairline = theme.hairline();
        Some(
            div()
                .flex()
                .flex_col()
                .justify_center()
                .h(px(ROW_HEIGHT))
                .mx(px(4.))
                .mb(px(2.))
                .px(px(10.))
                .rounded(theme::RADIUS_MD)
                .border_1()
                .border_color(if selected {
                    hairline
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |row| row.bg(row_active))
                .when(!selected, |row| row.hover(move |s| s.bg(row_hover)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(theme.text)
                                .child(
                                    StyledText::new(SharedString::from(title_of(session)))
                                        .with_highlights(
                                            highlights
                                                .iter()
                                                .map(|range| (range.clone(), highlight))
                                                .collect::<Vec<_>>(),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .text_color(theme.text_placeholder)
                                .child(relative_age(session.updated_at.max(0) as u64)),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(theme.text_placeholder)
                        .child(detail),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, updated_at: i64, message_count: usize) -> SessionMeta {
        serde_json::from_value(serde_json::json!({
            "v": 1,
            "id": id,
            "created_at": 0,
            "updated_at": updated_at,
            "workspace": "/tmp/project",
            "model_id": "openrouter/z-ai/glm-5.3",
            "title": "",
            "message_count": message_count,
        }))
        .unwrap()
    }

    #[test]
    fn offers_written_sessions_not_already_open_newest_first() {
        let open = HashSet::from(["b".to_string()]);
        let offered = worth_offering(
            vec![
                session("a", 10, 3),
                session("b", 30, 3),
                session("c", 20, 0),
                session("d", 40, 1),
            ],
            &open,
        );
        let ids: Vec<&str> = offered.iter().map(|session| session.id.as_str()).collect();
        assert_eq!(ids, ["d", "a"]);
        assert_eq!(title_of(&offered[0]), "Untitled");
    }
}
