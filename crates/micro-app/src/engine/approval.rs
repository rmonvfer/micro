use std::sync::{
    atomic::{AtomicU64, Ordering},
    OnceLock,
};

use async_trait::async_trait;
use micro_agent::Record;
use micro_tools::{AccessApproval, AccessApprover, AccessRequest};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use super::{EngineEvent, TimelineMarker};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ApprovalActivity {
    pub id: String,
    pub capability: String,
    pub reason: String,
    pub command: String,
    pub status: ApprovalStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ApprovalStatus {
    Waiting,
    AllowedOnce,
    AllowedForSession,
    Denied,
    Unavailable,
}

pub(crate) struct ApprovalRequest {
    pub activity: ApprovalActivity,
    pub response: oneshot::Sender<AccessApproval>,
}

impl std::fmt::Debug for ApprovalRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApprovalRequest")
            .field("id", &self.activity.id)
            .finish_non_exhaustive()
    }
}

pub(super) struct GuiAccessApprover {
    events: async_channel::Sender<EngineEvent>,
    recorder: OnceLock<mpsc::WeakUnboundedSender<Record>>,
}

impl GuiAccessApprover {
    pub(super) fn new(events: async_channel::Sender<EngineEvent>) -> Self {
        Self {
            events,
            recorder: OnceLock::new(),
        }
    }

    pub(super) fn attach_recorder(&self, recorder: mpsc::WeakUnboundedSender<Record>) {
        let _ = self.recorder.set(recorder);
    }

    fn record(&self, activity: &ApprovalActivity) {
        if let Some(recorder) = self
            .recorder
            .get()
            .and_then(mpsc::WeakUnboundedSender::upgrade)
        {
            let marker = TimelineMarker::SandboxApproval(activity.clone());
            marker.write_to(&recorder);
        }
    }
}

struct Pending<'a> {
    approver: &'a GuiAccessApprover,
    activity: ApprovalActivity,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.activity.status == ApprovalStatus::Waiting {
            self.activity.status = ApprovalStatus::Unavailable;
        }
        self.approver.record(&self.activity);
        let _ =
            self.approver
                .events
                .try_send(EngineEvent::Activity(TimelineMarker::SandboxApproval(
                    self.activity.clone(),
                )));
    }
}

#[async_trait]
impl AccessApprover for GuiAccessApprover {
    async fn approve(&self, request: AccessRequest) -> AccessApproval {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut pending = Pending {
            approver: self,
            activity: ApprovalActivity {
                id: format!("{}-{id}", micro_types::now_ms()),
                capability: request.capability.name().into(),
                reason: request.reason,
                command: request.command,
                status: ApprovalStatus::Waiting,
            },
        };
        let (response, answer) = oneshot::channel();
        self.record(&pending.activity);
        if self
            .events
            .send(EngineEvent::SandboxApproval(ApprovalRequest {
                activity: pending.activity.clone(),
                response,
            }))
            .await
            .is_err()
        {
            return AccessApproval::Denied;
        }
        match answer.await {
            Ok(approval) => {
                pending.activity.status = match approval {
                    AccessApproval::Once => ApprovalStatus::AllowedOnce,
                    AccessApproval::Session => ApprovalStatus::AllowedForSession,
                    AccessApproval::Denied => ApprovalStatus::Denied,
                };
                approval
            }
            Err(_) => AccessApproval::Denied,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use micro_agent::Record;
    use micro_runtime::runtime::persist;
    use micro_session::SessionStore;
    use micro_tools::{Guard, RequestSandboxAccess, Tool};
    use micro_types::Message;
    use serde_json::json;
    use tokio::sync::Mutex;

    use super::*;
    use crate::{
        engine::History,
        transcript::{Entry, Transcript},
    };

    #[tokio::test]
    async fn grants_and_denials_reach_the_sandbox_and_replay_in_place() {
        let directory = tempfile::tempdir().unwrap();
        let store = SessionStore::new(directory.path());
        let session = store.create(directory.path(), "a").await.unwrap();
        let session_id = session.id().to_owned();
        let (recorder, receive) = mpsc::unbounded_channel();
        let writer = persist(Arc::new(Mutex::new(session)), receive);
        let (events, receiver) = async_channel::unbounded();
        let approver = Arc::new(GuiAccessApprover::new(events));
        approver.attach_recorder(recorder.downgrade());
        let guard = Guard::for_workspace(directory.path());
        let tool = Arc::new(RequestSandboxAccess::new(guard.clone(), approver));
        let arguments = json!({
            "capability": "network",
            "command": "git fetch",
            "reason": "Read the remote refs"
        });

        recorder
            .send(Record::Message(Message::user("Sync refs")))
            .unwrap();
        for (decision, expected) in [
            (AccessApproval::Denied, ApprovalStatus::Denied),
            (AccessApproval::Once, ApprovalStatus::AllowedOnce),
            (AccessApproval::Session, ApprovalStatus::AllowedForSession),
        ] {
            let tool = tool.clone();
            let arguments = arguments.clone();
            let invoking = tokio::spawn(async move { tool.execute(&arguments).await });
            let EngineEvent::SandboxApproval(request) = receiver.recv().await.unwrap() else {
                panic!("expected an approval request");
            };
            assert_eq!(request.activity.status, ApprovalStatus::Waiting);
            assert_eq!(request.activity.reason, "Read the remote refs");
            assert_eq!(request.activity.command, "git fetch");
            assert!(!invoking.is_finished());
            request.response.send(decision).unwrap();
            let result = invoking.await.unwrap();
            assert_eq!(result.is_err(), decision == AccessApproval::Denied);
            assert_eq!(
                guard.sandbox().policy().allows_network(),
                decision == AccessApproval::Session,
            );
            let EngineEvent::Activity(TimelineMarker::SandboxApproval(activity)) =
                receiver.recv().await.unwrap()
            else {
                panic!("expected approval resolution");
            };
            assert_eq!(activity.id, request.activity.id);
            assert_eq!(activity.status, expected);
        }

        let interrupted = tokio::spawn(async move { tool.execute(&arguments).await });
        let EngineEvent::SandboxApproval(request) = receiver.recv().await.unwrap() else {
            panic!("expected an approval request");
        };
        interrupted.abort();
        assert!(interrupted.await.unwrap_err().is_cancelled());
        assert!(request.response.is_closed());
        let EngineEvent::Activity(TimelineMarker::SandboxApproval(activity)) =
            receiver.recv().await.unwrap()
        else {
            panic!("expected the unavailable status");
        };
        assert_eq!(activity.status, ApprovalStatus::Unavailable);

        // A session interrupted before its final activity was written can still be reopened.
        let mut unconfirmed = request.activity;
        unconfirmed.id.push_str("-unconfirmed");
        TimelineMarker::SandboxApproval(unconfirmed).write_to(&recorder);
        drop(recorder);
        writer.finish().await;
        let saved = store.load(&session_id).await.unwrap();
        let transcript = Transcript::from_session(&History::from_tree(saved.session.tree()));
        assert!(matches!(transcript.entries.as_slice(), [
            Entry::User { .. },
            Entry::SandboxApproval(denied),
            Entry::SandboxApproval(once),
            Entry::SandboxApproval(session),
            Entry::SandboxApproval(unavailable),
            Entry::SandboxApproval(unconfirmed),
        ] if denied.status == ApprovalStatus::Denied
            && once.status == ApprovalStatus::AllowedOnce
            && session.status == ApprovalStatus::AllowedForSession
            && unavailable.status == ApprovalStatus::Unavailable
            && unconfirmed.status == ApprovalStatus::Unavailable));
    }
}
