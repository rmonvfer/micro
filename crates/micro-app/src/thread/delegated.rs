use super::*;
use anyhow::{Context as _, Result};
use futures::future::{select, Either};
use micro_runtime::runtime::{watch_child, ChildLiveSnapshot};
use micro_session::SessionStore;
use micro_types::{ChildAgentActivity, ChildAgentStatus};

#[derive(Clone, PartialEq)]
struct Revision {
    entries: usize,
    records: usize,
    compactions: usize,
    head: Option<String>,
}

struct Snapshot {
    revision: Revision,
    history: History,
    activity: ChildAgentActivity,
}

impl Snapshot {
    async fn read(
        store: &SessionStore,
        id: &str,
        parent: &str,
        previous: Option<&Revision>,
    ) -> Result<Option<Self>> {
        let tree = store.read_tree(id).await?;
        let revision = Revision {
            entries: tree.entries().len(),
            records: tree.customs().len(),
            compactions: tree.compactions().len(),
            head: tree.head().map(str::to_owned),
        };
        if previous == Some(&revision) {
            return Ok(None);
        }
        let activity = tree
            .child_activity(id)
            .filter(|child| child.parent_session_id == parent)
            .context("This session does not belong to the parent thread.")?;
        Ok(Some(Self {
            revision,
            history: History::from_tree(&tree),
            activity,
        }))
    }
}

impl Thread {
    fn show_child_snapshot(
        &mut self,
        snapshot: &Snapshot,
        live: Option<&ChildLiveSnapshot>,
        cx: &mut Context<Self>,
    ) {
        if !self.pending_steers().is_empty() {
            let messages = snapshot.history.0.iter().filter_map(|item| match item {
                HistoryItem::Message(message) => Some(message),
                _ => None,
            });
            for message in messages.chain(live.into_iter().flat_map(|live| live.messages.iter())) {
                if let Message::User { timestamp, .. } = message {
                    self.acknowledge_steer(*timestamp);
                }
            }
        }
        if let Some(live) = live {
            self.transcript = Transcript::from_live_child(&snapshot.history, live);
        } else {
            self.load_history(&snapshot.history);
        }
        self.status = match snapshot.activity.status {
            ChildAgentStatus::Running => ThreadStatus::Running,
            ChildAgentStatus::Failed => {
                let error = snapshot
                    .activity
                    .error
                    .as_deref()
                    .unwrap_or("Subagent failed")
                    .to_owned();
                self.set_error(error.clone());
                ThreadStatus::Failed(error)
            }
            ChildAgentStatus::Completed | ChildAgentStatus::Interrupted => ThreadStatus::Idle,
        };
        self.state.model = Some((
            snapshot.activity.provider.clone(),
            snapshot.activity.model.clone(),
        ));
        self.state.thinking = snapshot.activity.thinking;
        self.child_activity = Some(snapshot.activity.clone());
        self.changed(cx);
    }

    pub(super) fn follow_delegated_session(&mut self, cx: &mut Context<Self>) {
        if self._events.is_some() {
            return;
        }
        let (Some(id), Some(parent)) = (
            self.state.session_id.clone(),
            self.state.delegated_by.clone(),
        ) else {
            return;
        };
        let store = engine::session_store(cx).clone();
        self.status = ThreadStatus::Starting;
        self._events = Some(cx.spawn(async move |this, cx| {
            let mut snapshot: Option<Snapshot> = None;
            let mut live = watch_child(&id);
            let mut durable_check = Instant::now();
            let mut refreshed = true;
            loop {
                let activity = live
                    .as_mut()
                    .map(|updates| updates.borrow_and_update().clone());
                let read_due = Instant::now() >= durable_check;
                if read_due {
                    let previous = snapshot.as_ref().map(|s| s.revision.clone());
                    let (store, id, parent) = (store.clone(), id.clone(), parent.clone());
                    let result = crate::tokio_bridge::Tokio::spawn_result(cx, async move {
                        Snapshot::read(&store, &id, &parent, previous.as_ref()).await
                    })
                    .await;
                    match result {
                        Ok(Some(next)) => {
                            snapshot = Some(next);
                            refreshed = true;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let _ = this.update(cx, |thread, cx| {
                                thread.status = ThreadStatus::Failed(error.to_string());
                                thread.show_error(error.to_string(), cx);
                                thread._events = None;
                            });
                            break;
                        }
                    }
                    durable_check = Instant::now() + Duration::from_secs(1);
                }
                if let Some(stored) = &snapshot {
                    let running = stored.activity.status == ChildAgentStatus::Running;
                    if refreshed {
                        let live_tail = activity.as_deref().filter(|_| running);
                        if this
                            .update(cx, |thread, cx| {
                                thread.show_child_snapshot(stored, live_tail, cx)
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    if !running && watch_child(&id).is_none() {
                        let _ = this.update(cx, |thread, cx| {
                            thread._events = None;
                            if !thread.pending_steers().is_empty() {
                                thread.follow_ups.paused = true;
                                thread.restore_pending_steers();
                            }
                            thread.changed(cx);
                        });
                        break;
                    }
                }

                let tick = cx
                    .background_executor()
                    .timer(durable_check.saturating_duration_since(Instant::now()));
                refreshed = false;
                match live.as_mut() {
                    Some(updates) => {
                        let changed = match select(Box::pin(updates.changed()), tick).await {
                            Either::Left((result, _)) => Some(result),
                            Either::Right(_) => None,
                        };
                        match changed {
                            Some(Ok(())) => {
                                // Coalesce token updates into a frame before rebuilding the transcript.
                                cx.background_executor()
                                    .timer(Duration::from_millis(32))
                                    .await;
                                refreshed = true;
                            }
                            Some(Err(_)) => {
                                live = None;
                                durable_check = Instant::now();
                            }
                            None => {}
                        }
                    }
                    None => {
                        tick.await;
                        live = watch_child(&id);
                        refreshed = live.is_some();
                    }
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::ThreadState;

    #[test]
    fn child_input_requires_a_settled_local_activity() {
        let mut state = ThreadState::new("Child", None);
        state.delegated_by = Some("parent".into());
        let mut thread = Thread::new(std::path::PathBuf::new(), state);
        assert!(!thread.child_accepts_input());
        thread.child_activity = Some(ChildAgentActivity {
            session_id: "settled-child-input-test".into(),
            parent_session_id: "parent".into(),
            tool_call_id: "call".into(),
            task: "Task".into(),
            provider: "test".into(),
            model: "test".into(),
            thinking: None,
            started_at: 0,
            finished_at: None,
            status: ChildAgentStatus::Running,
            error: None,
        });
        assert!(!thread.child_accepts_input());
        thread.child_activity.as_mut().unwrap().status = ChildAgentStatus::Completed;
        assert!(thread.child_accepts_input());
    }
}
