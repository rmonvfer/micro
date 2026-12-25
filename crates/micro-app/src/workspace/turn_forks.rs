use std::path::Path;

use anyhow::Context as _;
use micro_session::SessionStore;
use micro_types::Message;

use crate::{
    engine::{self, Prompt},
    tokio_bridge::Tokio,
};

use super::*;

impl Workspace {
    pub(super) fn fork_turn(
        &mut self,
        parent: &Entity<Thread>,
        entry: &str,
        regenerate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((view, _)) = self.views.get(&parent.entity_id()) else {
            return;
        };
        let view = view.clone();
        let source = parent.read(cx);
        let Some(id) = source.state.session_id.clone() else {
            return;
        };
        if source.is_running()
            || source.needs_answer()
            || !source.turn_history.users.iter().any(|id| id == entry)
        {
            return;
        }
        let cwd = source.cwd();
        let project = source.project.clone();
        let title = self.thread_title(parent, cx);
        let mut state = ThreadState::new(format!("{title} (branch)"), None);
        state.fork_checkout = (cwd != project).then(|| cwd.clone());
        state.chat = source.state.chat;
        state.model = source.state.model.clone();
        state.model_name = source.state.model_name.clone();
        state.thinking = source.state.thinking;

        if !view.update(cx, |view, cx| view.set_forking_turn(true, cx)) {
            return;
        }
        let parent = parent.clone();
        let entry = entry.to_owned();
        let store = engine::session_store(cx).clone();
        let cleanup_store = store.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = Tokio::spawn(cx, async move {
                fork_before_prompt(&store, &id, &cwd, &entry).await
            })
            .await
            .map_err(anyhow::Error::from)
            .and_then(|result| result);
            let mut unclaimed = result.as_ref().ok().map(|(id, _)| id.clone());
            let _ = this.update_in(cx, |workspace, window, cx| {
                view.update(cx, |view, cx| view.set_forking_turn(false, cx));
                match result {
                    Ok((_, prompt)) if workspace.threads.contains_key(&tab_id(&parent)) => {
                        let group = workspace.layout.group_of(tab_id(&parent));
                        state.session_id = unclaimed.take();
                        let branch = workspace.add_thread_entity(project, state, cx);
                        workspace
                            .layout
                            .add_tab(tab_id(&branch), TabStyle::default(), group);
                        let activate = workspace.active.as_ref() == Some(&parent)
                            || workspace.conversation_shown(&parent, cx)
                            || (workspace.panel_display == PanelDisplay::Tabs
                                && workspace.surface_tab == SurfaceTab::SideChat(tab_id(&parent))
                                && workspace.side_chat_visible(tab_id(&parent), cx));
                        if activate {
                            workspace.activate(branch.clone(), window, cx);
                        }
                        if regenerate {
                            branch.update(cx, |thread, cx| thread.send_prompt(prompt, cx));
                        } else {
                            let view = workspace.thread_view(&branch, window, cx);
                            view.update(cx, |view, cx| view.load_edit_draft(prompt, cx));
                        }
                        workspace.state_changed(cx);
                    }
                    Ok(_) => {}
                    Err(error) => inform(window, cx, "Couldn't branch conversation", &error),
                }
            });
            if let Some(id) = unclaimed {
                let _ = Tokio::spawn(cx, async move { cleanup_store.delete(&id).await }).await;
            }
        })
        .detach();
    }
}

async fn fork_before_prompt(
    store: &SessionStore,
    session_id: &str,
    cwd: &Path,
    entry: &str,
) -> anyhow::Result<(String, Prompt)> {
    let source = store.load(session_id).await?.session;
    let tree = source.tree();
    let message = tree
        .head()
        .and_then(|head| tree.path_to(head))
        .and_then(|path| path.into_iter().find(|item| item.id == entry))
        .filter(|item| matches!(item.message, Message::User { .. }))
        .context("This message is no longer on the active conversation")?;
    let prompt = Prompt::from_message(&message.message);
    let mut branch = store
        .fork_loaded(&source, cwd, message.parent_id.as_deref())
        .await?;
    branch.save().await?;
    Ok((branch.id().to_owned(), prompt))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn branch_excludes_selected_prompt_and_preserves_source() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path().join("sessions"));
        let cwd = directory.path();
        let mut source = store.create(cwd, "model").await.unwrap();
        let first = Message::user("First prompt");
        let selected = Message::user("Selected prompt");
        source.append(&first).await.unwrap();
        source.append(&selected).await.unwrap();
        source.save().await.unwrap();

        let (id, prompt) = fork_before_prompt(&store, source.id(), cwd, "2")
            .await
            .unwrap();
        assert_eq!(prompt.text, "Selected prompt");
        let branch = store.load(&id).await.unwrap().session;
        assert_eq!(branch.branch(), vec![first.clone()]);
        assert_eq!(
            store.load(source.id()).await.unwrap().session.branch(),
            vec![first, selected]
        );

        let (id, _) = fork_before_prompt(&store, source.id(), cwd, "1")
            .await
            .unwrap();
        assert!(store.load(&id).await.unwrap().session.branch().is_empty());
    }
}
