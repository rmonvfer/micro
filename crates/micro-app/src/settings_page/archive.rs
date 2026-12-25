use super::*;
use crate::{
    session_picker::{place_of, title_of, worth_offering, SavedSession},
    workspace::Workspace,
};
use micro_session::SessionMeta;
use std::collections::BTreeMap;

pub(super) const PAGE_SIZE: usize = 40;

pub(super) struct ArchivedThreadsPanel;

impl ArchivedThreadsPanel {
    pub(super) fn render(
        page: &SettingsPage,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<SettingsPage>,
    ) -> Vec<AnyElement> {
        let sessions = match &page.archive {
            Load::Loading => {
                return vec![div()
                    .flex()
                    .flex_col()
                    .child(group_caption("Archived threads", theme))
                    .child(loading_card("Loading archived threads…", theme))
                    .into_any_element()]
            }
            Load::Failed(message) => {
                return vec![SettingsSection::render(
                    "Archived threads",
                    vec![SettingsRow::render(
                        "Could not load archived threads",
                        message.clone(),
                        theme,
                    )
                    .into_any_element()],
                    theme,
                )
                .into_any_element()]
            }
            Load::Ready(sessions) => sessions,
        };
        let open: HashSet<String> = window
            .root::<Workspace>()
            .flatten()
            .map(|workspace| {
                workspace
                    .read(cx)
                    .threads
                    .values()
                    .filter_map(|thread| thread.read(cx).state.session_id.clone())
                    .collect()
            })
            .unwrap_or_default();
        let closed: Vec<_> = sessions
            .iter()
            .filter(|session| !open.contains(&session.id))
            .collect();
        let mut groups: Vec<Vec<&SessionMeta>> = Vec::new();
        let mut group_index = BTreeMap::new();
        for session in closed.iter().take(page.archive_limit) {
            let path = session.workspace.to_string_lossy();
            let index = *group_index.entry(path).or_insert_with(|| {
                let index = groups.len();
                groups.push(Vec::new());
                index
            });
            groups[index].push(session);
        }
        let mut sections: Vec<_> = groups
            .into_iter()
            .map(|sessions| {
                let title = place_of(sessions[0]);
                let rows = sessions
                    .into_iter()
                    .map(|session| {
                        let saved = SavedSession::from(session);
                        SettingsRow::render(
                            title_of(session),
                            format!(
                                "{} messages · {}",
                                session.message_count,
                                shorten_home(&session.workspace)
                            ),
                            theme,
                        )
                        .child(
                            button(
                                SharedString::from(format!("resume-session-{}", session.id)),
                                Some("rotate-ccw"),
                                "Restore",
                                theme,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.emit(SettingsPageEvent::ResumeSession(saved.clone()))
                                },
                            )),
                        )
                        .into_any_element()
                    })
                    .collect();
                SettingsSection::render(title, rows, theme).into_any_element()
            })
            .collect();
        if sections.is_empty() {
            sections.push(
                SettingsSection::render(
                    "Archived threads",
                    vec![SettingsRow::render(
                        "No archived threads",
                        "Your closed conversations will appear here.",
                        theme,
                    )
                    .into_any_element()],
                    theme,
                )
                .into_any_element(),
            );
        }
        if closed.len() > page.archive_limit {
            sections.push(
                button("archive-more", None, "Show more", theme)
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.archive_limit += PAGE_SIZE;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        sections.push(
            card(theme)
                .child(page.workspace_action_row(
                    "Browse saved sessions",
                    "Search all conversations in the session store.",
                    "Browse…",
                    || SettingsPageEvent::OpenArchive,
                    theme,
                    cx,
                ))
                .into_any_element(),
        );
        sections
    }
}

impl SettingsPage {
    pub(super) fn load_archive(&mut self, cx: &mut Context<Self>) {
        self.archive = Load::Loading;
        let store = engine::session_store(cx).clone();
        cx.spawn(async move |this, cx| {
            let result =
                crate::tokio_bridge::Tokio::spawn(cx, async move { store.list().await }).await;
            let _ = this.update(cx, |page, cx| {
                page.archive = match result {
                    Ok(Ok(sessions)) => Load::Ready(worth_offering(sessions, &HashSet::new())),
                    Ok(Err(error)) => Load::Failed(error.to_string()),
                    Err(error) => Load::Failed(error.to_string()),
                };
                cx.notify();
            });
        })
        .detach();
    }
}
