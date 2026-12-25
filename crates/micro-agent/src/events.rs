//! Event fan-out, settlement guard, and provider retry lifecycle reporting.

use crate::retry::MAX_ATTEMPTS;
use crate::Record;
use micro_types::AgentEvent;
use micro_types::ProviderRetryActivity;
use micro_types::ProviderRetryAttempt;
use micro_types::ProviderRetryReason;
use micro_types::ProviderRetryStatus;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc::UnboundedSender;

/// Where an event goes: to whoever asked for the turn, and to anything watching.
pub(crate) struct Fan<'a> {
    pub(crate) primary: &'a UnboundedSender<AgentEvent>,
    pub(crate) observer: Option<UnboundedSender<AgentEvent>>,
}

impl Fan<'_> {
    /// A sender that can be moved into a task, for events produced while a tool runs.
    pub(crate) fn clone_for_updates(&self) -> Updates {
        Updates {
            primary: self.primary.clone(),
            observer: self.observer.clone(),
        }
    }

    pub(crate) fn send(&self, event: AgentEvent) {
        if let Some(observer) = &self.observer {
            let _ = observer.send(event.clone());
        }
        let _ = self.primary.send(event);
    }
}

pub(crate) struct Updates {
    primary: UnboundedSender<AgentEvent>,
    observer: Option<UnboundedSender<AgentEvent>>,
}

impl Updates {
    pub(crate) fn send(&self, event: AgentEvent) {
        if let Some(observer) = &self.observer {
            let _ = observer.send(event.clone());
        }
        let _ = self.primary.send(event);
    }
}

/// Reports and records the lifecycle of the retries for a single model request.
pub(crate) struct ProviderRetry<'a, 'events> {
    activity: Option<ProviderRetryActivity>,
    events: &'a Fan<'events>,
    recorder: Option<UnboundedSender<Record>>,
}

impl<'a, 'events> ProviderRetry<'a, 'events> {
    pub(crate) fn new(events: &'a Fan<'events>, recorder: Option<UnboundedSender<Record>>) -> Self {
        Self {
            activity: None,
            events,
            recorder,
        }
    }

    pub(crate) fn schedule(&mut self, attempt: u32, delay_ms: u64, reason: ProviderRetryReason) {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let activity = self.activity.get_or_insert_with(|| {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            ProviderRetryActivity {
                id: format!("{}-{id}", micro_types::now_ms()),
                max_attempts: MAX_ATTEMPTS,
                attempts: Vec::new(),
                status: ProviderRetryStatus::Waiting,
            }
        });
        activity.attempts.push(ProviderRetryAttempt {
            attempt,
            delay_ms,
            reason,
        });
        activity.status = ProviderRetryStatus::Waiting;
        let update = activity.clone();
        self.publish(update);
    }

    pub(crate) fn start(&mut self) {
        if let Some(activity) = &mut self.activity {
            activity.status = ProviderRetryStatus::Running;
            self.events.send(AgentEvent::ProviderRetry {
                activity: activity.clone(),
            });
        }
    }

    pub(crate) fn fail(&mut self, attempt: u32) {
        self.finish(if attempt >= MAX_ATTEMPTS {
            ProviderRetryStatus::Exhausted
        } else {
            ProviderRetryStatus::Failed
        });
    }

    pub(crate) fn finish(&mut self, status: ProviderRetryStatus) {
        if let Some(mut activity) = self.activity.take() {
            activity.status = status;
            self.publish(activity);
        }
    }

    fn publish(&self, activity: ProviderRetryActivity) {
        if let Some(recorder) = &self.recorder {
            if let Ok(data) = serde_json::to_value(&activity) {
                let _ = recorder.send(Record::Custom {
                    kind: ProviderRetryActivity::RECORD.into(),
                    data,
                });
            }
        }
        self.events.send(AgentEvent::ProviderRetry { activity });
    }
}

impl Drop for ProviderRetry<'_, '_> {
    fn drop(&mut self) {
        self.finish(ProviderRetryStatus::Stopped);
    }
}

/// Reports that a run ended even when `run()` never says so itself.
pub(crate) struct SettleGuard {
    events: Updates,
    armed: bool,
}

impl SettleGuard {
    pub(crate) fn armed(events: Updates) -> Self {
        SettleGuard {
            events,
            armed: true,
        }
    }

    /// Say the run's own `AgentEnd`/`AgentSettled` already went out, so this reports nothing when
    /// it is dropped.
    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for SettleGuard {
    fn drop(&mut self) {
        if self.armed {
            self.events.send(AgentEvent::AgentEnd {
                messages: Vec::new(),
            });
            self.events.send(AgentEvent::AgentSettled);
        }
    }
}
