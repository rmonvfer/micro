use super::*;
use std::cell::RefCell;

#[derive(Default)]
pub(crate) struct ProjectIdentities(RefCell<Directories>);

#[derive(Default)]
struct Directories {
    locations: HashMap<PathBuf, git::ProjectDirectory>,
    project_order: Vec<PathBuf>,
    primary_projects: HashMap<PathBuf, PathBuf>,
    folders: HashMap<PathBuf, PathBuf>,
}

impl ProjectIdentities {
    pub(super) fn folder(&self, path: &Path, recent: &[PathBuf]) -> PathBuf {
        let mut dirs = self.0.borrow_mut();
        if dirs.project_order != recent {
            dirs.folders.clear();
            dirs.primary_projects.clear();
            for project in recent {
                let location = dirs
                    .locations
                    .entry(project.clone())
                    .or_insert_with(|| git::project_directory(project));
                if location.main.is_none() {
                    let canonical = location.path.clone();
                    let preferred = dirs
                        .primary_projects
                        .entry(canonical.clone())
                        .or_insert_with(|| project.clone());
                    if project == &canonical {
                        *preferred = project.clone();
                    }
                }
            }
            dirs.project_order = recent.to_vec();
        }
        if let Some(folder) = dirs.folders.get(path) {
            return folder.clone();
        }
        let location = dirs
            .locations
            .entry(path.to_owned())
            .or_insert_with(|| git::project_directory(path));
        let canonical = location.path.clone();
        let main = location.main.clone();
        let folder = if let Some(main) = main {
            canonical
                .ancestors()
                .take_while(|ancestor| ancestor.starts_with(&main))
                .find_map(|ancestor| dirs.primary_projects.get(ancestor))
                .cloned()
                .unwrap_or(main)
        } else {
            dirs.primary_projects
                .get(&canonical)
                .cloned()
                .unwrap_or(canonical)
        };
        dirs.folders.insert(path.to_owned(), folder.clone());
        folder
    }
}

impl Workspace {
    pub(super) fn project_folder(&self, path: &Path) -> PathBuf {
        self.sidebar_project_identities
            .folder(path, &self.recent_projects)
    }

    pub(super) fn folder_list<'a>(
        &self,
        paths: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Vec<PathBuf> {
        let mut seen = BTreeSet::new();
        paths
            .into_iter()
            .map(|path| self.project_folder(path))
            .filter(|path| seen.insert(path.clone()))
            .collect()
    }

    pub(super) fn resolve_sidebar_folders(&mut self) {
        self.sidebar_project_scope = self.folder_list(&self.sidebar_project_scope);
        self.collapsed_projects = self
            .collapsed_projects
            .iter()
            .map(|path| self.project_folder(path))
            .collect();
        self.pinned_projects = self
            .pinned_projects
            .iter()
            .map(|path| self.project_folder(path))
            .collect();
        self.show_all_projects = self
            .show_all_projects
            .iter()
            .map(|path| self.project_folder(path))
            .collect();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::store::{self, AppState, EntryState, SavedThread, ThreadState};
    use crate::tabs::TabStyle;
    use git2::{Repository, Signature};
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn middle_click_opens_a_sidebar_side_thread_in_the_alternate_target() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().to_owned();
        let sessions = micro_session::SessionStore::new(directory.path().join("sessions"));
        let parent = ThreadState::new("Main", None);
        let mut side = ThreadState::new("Follow-up", None);
        side.side_chat = Some(store::SideChatOrigin {
            parent_key: parent.key.clone(),
            cwd: project.clone(),
            started: true,
        });
        let saved = AppState {
            sidebar_open: true,
            active_thread: Some(parent.key.clone()),
            entries: [parent, side]
                .into_iter()
                .map(|state| {
                    EntryState::Thread(SavedThread {
                        project: project.clone(),
                        state,
                        style: TabStyle::default(),
                    })
                })
                .collect(),
            ..Default::default()
        };
        store::save(&sessions, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.run_until_parked();
        let parent = workspace.read_with(cx, |workspace, _| workspace.active.clone().unwrap());
        let mut activity = micro_types::ChildAgentActivity {
            session_id: "child".into(),
            parent_session_id: "parent".into(),
            tool_call_id: "delegate".into(),
            task: "Review".into(),
            model: "model".into(),
            thinking: None,
            provider: "provider".into(),
            started_at: 0,
            finished_at: None,
            status: micro_types::ChildAgentStatus::Running,
            error: None,
        };
        cx.update(|_, cx| {
            parent.update(cx, |thread, cx| {
                thread.transcript.apply(micro_types::AgentEvent::ToolStart {
                    id: activity.tool_call_id.clone(),
                    name: "subagent".into(),
                    arguments: serde_json::json!({}),
                });
                thread
                    .transcript
                    .apply(micro_types::AgentEvent::ChildAgent {
                        activity: activity.clone(),
                    });
                cx.emit(crate::thread::ThreadEvent::Updated);
            })
        });
        assert!(cx.debug_bounds("sidebar-running-subagents").is_some());
        activity.status = micro_types::ChildAgentStatus::Completed;
        cx.update(|_, cx| {
            parent.update(cx, |thread, cx| {
                thread
                    .transcript
                    .apply(micro_types::AgentEvent::ChildAgent { activity });
                cx.emit(crate::thread::ThreadEvent::Updated);
            })
        });
        assert!(cx.debug_bounds("sidebar-running-subagents").is_none());
        let side = cx.debug_bounds("sidebar-side-thread").unwrap().center();
        cx.simulate_mouse_down(side, MouseButton::Middle, gpui::Modifiers::default());
        cx.simulate_mouse_up(side, MouseButton::Middle, gpui::Modifiers::default());
        workspace.read_with(cx, |workspace, cx| {
            let active = workspace.active.as_ref().unwrap().read(cx);
            assert_eq!(active.state.title, "Follow-up");
            assert!(active.state.side_chat.is_some());
        });
    }

    #[test]
    fn restored_linked_worktrees_share_project_scope_and_preserve_the_execution_directory() {
        let directory = tempfile::tempdir().unwrap();
        let main = directory.path().join("repo");
        let checkout = directory.path().join("candidate");
        let alias = directory.path().join("repo-alias");
        let nested = main.join("tools");
        let linked_nested = checkout.join("tools");
        let linked_src = checkout.join("src");
        let repo = Repository::init(&main).unwrap();
        fs::create_dir(&nested).unwrap();
        fs::write(nested.join("spec"), "tools").unwrap();
        fs::create_dir(main.join("src")).unwrap();
        fs::write(main.join("src/main"), "source").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("tools/spec")).unwrap();
        index.add_path(Path::new("src/main")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = Signature::now("Developer", "developer@example.com").unwrap();
        repo.commit(Some("HEAD"), &signature, &signature, "Start", &tree, &[])
            .unwrap();
        repo.worktree("candidate", &checkout, None).unwrap();
        symlink(&main, &alias).unwrap();

        let sessions = micro_session::SessionStore::new(directory.path().join("sessions"));
        let mut saved = AppState {
            sidebar_open: true,
            recent_projects: vec![main.clone(), nested.clone(), alias.clone()],
            sidebar_project_scope: vec![checkout.clone()],
            pinned_projects: BTreeSet::from([alias.clone()]),
            collapsed_projects: BTreeSet::from([checkout.clone()]),
            ..Default::default()
        };
        for (title, project) in [
            ("Main", &main),
            ("Alias", &alias),
            ("Linked", &checkout),
            ("Linked source", &linked_src),
            ("Tools", &nested),
            ("Linked tools", &linked_nested),
        ] {
            let state = ThreadState::new(title, None);
            if title == "Main" {
                saved.active_thread = Some(state.key.clone());
            }
            saved.entries.push(EntryState::Thread(SavedThread {
                project: project.clone(),
                state,
                style: TabStyle::default(),
            }));
        }
        store::save(&sessions, &saved).unwrap();
        let mut app = gpui::TestAppContext::single();
        app.update(|cx| {
            SettingsStore::init_at(directory.path().join("settings.json"), cx);
            theme::init(cx);
            crate::automations::init(cx);
            crate::engine::init(sessions, cx);
        });
        let (workspace, cx) = app.add_window_view(Workspace::new);
        cx.run_until_parked();
        workspace.read_with(cx, |workspace, cx| {
            assert_eq!(workspace.sidebar_project_scope, std::slice::from_ref(&main));
            assert_eq!(workspace.pinned_projects, BTreeSet::from([main.clone()]));
            assert_eq!(workspace.collapsed_projects, BTreeSet::from([main.clone()]));
            assert_eq!(
                workspace.matching_projects(cx),
                [main.clone(), nested.clone()]
            );
            let visible = workspace
                .visible_rows(cx)
                .into_iter()
                .filter_map(|row| match row {
                    Row::Tab { id, .. } => Some(
                        workspace
                            .threads
                            .get(&id)
                            .unwrap()
                            .read(cx)
                            .state
                            .title
                            .clone(),
                    ),
                    _ => None,
                })
                .collect::<BTreeSet<_>>();
            assert_eq!(
                visible,
                BTreeSet::from([
                    "Alias".into(),
                    "Linked".into(),
                    "Linked source".into(),
                    "Main".into()
                ])
            );
            let linked = workspace
                .threads
                .values()
                .find(|t| t.read(cx).state.title == "Linked source")
                .unwrap()
                .read(cx);
            assert_eq!(linked.cwd(), linked_src);
            assert!(linked.state.worktree.is_none());
            assert_eq!(workspace.project_folder(&linked_nested), nested);
        });
    }
}
