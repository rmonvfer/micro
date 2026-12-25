use std::collections::{HashSet, VecDeque};

use gpui::Context;

use super::{Command, Prompt, SteeringMessage, Thread};

pub(crate) struct FollowUp {
    pub id: u64,
    pub prompt: Prompt,
    priority: bool,
}

#[derive(Default)]
pub(super) struct FollowUps {
    entries: VecDeque<FollowUp>,
    steering: Vec<SteeringMessage>,
    read_steers: HashSet<i64>,
    next_id: u64,
    editing: Option<u64>,
    pub(super) paused: bool,
}

impl FollowUps {
    fn entry(&mut self, prompt: Prompt) -> FollowUp {
        let id = self.next_id;
        self.next_id += 1;
        FollowUp {
            id,
            prompt,
            priority: false,
        }
    }

    fn remove(&mut self, id: u64) -> Option<FollowUp> {
        let position = self.entries.iter().position(|entry| entry.id == id)?;
        if self.editing == Some(id) {
            self.editing = None;
        }
        self.entries.remove(position)
    }

    fn reorder(&mut self, source: u64, target: u64) -> bool {
        if source == target || self.editing.is_some() {
            return false;
        }
        let Some(from) = self.entries.iter().position(|entry| entry.id == source) else {
            return false;
        };
        let Some(to) = self.entries.iter().position(|entry| entry.id == target) else {
            return false;
        };
        let Some(entry) = self.entries.remove(from) else {
            return false;
        };
        self.entries.insert(to, entry);
        // Deferred steers can insert after expedited entries at the front of the queue.
        let mut expedited = true;
        for entry in &mut self.entries {
            expedited &= entry.priority;
            entry.priority = expedited;
        }
        true
    }

    fn next(&mut self) -> Option<Prompt> {
        let entry = self.entries.front()?;
        if self.paused || self.editing == Some(entry.id) {
            return None;
        }
        self.entries.pop_front().map(|entry| entry.prompt)
    }
}

impl Thread {
    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn test_start_follow_up_turn(
        &mut self,
        cx: &mut Context<Self>,
    ) -> tokio::sync::mpsc::UnboundedReceiver<super::Command> {
        let (session, commands) = super::SessionHandle::command_channel(&super::engine::handle(cx));
        self.session = Some(session);
        self.handle(super::EngineEvent::TurnStarted(1), cx);
        commands
    }

    #[cfg(all(test, feature = "dev-control"))]
    pub(crate) fn test_follow_up_event(
        &mut self,
        event: super::EngineEvent,
        cx: &mut Context<Self>,
    ) {
        self.handle(event, cx);
    }

    pub(crate) fn waiting_follow_ups(&self) -> impl ExactSizeIterator<Item = &FollowUp> {
        self.follow_ups.entries.iter()
    }

    pub(crate) fn pending_steers(&self) -> &[SteeringMessage] {
        &self.follow_ups.steering
    }

    pub(super) fn acknowledge_steer(&mut self, timestamp: i64) {
        if self.take_pending_steer(timestamp).is_some() {
            self.follow_ups.read_steers.insert(timestamp);
        }
    }

    fn take_pending_steer(&mut self, timestamp: i64) -> Option<SteeringMessage> {
        let pending = &mut self.follow_ups.steering;
        let index = pending
            .iter()
            .position(|message| message.timestamp == timestamp)?;
        Some(pending.remove(index))
    }

    pub(crate) fn is_read_steer(&self, timestamp: i64) -> bool {
        self.follow_ups.read_steers.contains(&timestamp)
    }

    pub(super) fn restore_pending_steers(&mut self) {
        let messages = std::mem::take(&mut self.follow_ups.steering);
        self.insert_deferred_steers(messages);
    }

    fn send_steer(&mut self, prompt: Prompt, turn: u64, cx: &mut Context<Self>) {
        let message = SteeringMessage::new(prompt);
        if self.command(
            Command::Steer {
                message: message.clone(),
                turn,
            },
            cx,
        ) {
            self.follow_ups.steering.push(message);
            self.changed(cx);
        }
    }

    pub(crate) fn send_child_steer(
        &mut self,
        id: &str,
        prompt: Prompt,
        cx: &mut Context<Self>,
    ) -> bool {
        let message = SteeringMessage::new(prompt);
        if !micro_runtime::runtime::steer_child(id, message.clone().into_message()) {
            return false;
        }
        self.follow_ups.steering.push(message);
        self.changed(cx);
        true
    }

    pub(crate) fn follow_ups_paused(&self) -> bool {
        self.follow_ups.paused
    }

    pub(crate) fn can_steer(&self) -> bool {
        self.steering_target().is_some()
            || self.child_activity.as_ref().is_some_and(|activity| {
                activity.status == micro_types::ChildAgentStatus::Running
                    && micro_runtime::runtime::child_can_steer(&activity.session_id)
            })
    }

    fn steering_target(&self) -> Option<u64> {
        if self.is_running() && !self.follow_ups.paused {
            self.steering_turn
        } else {
            None
        }
    }

    pub(crate) fn begin_follow_up_edit(&mut self, id: u64) -> Option<String> {
        let entry = self
            .follow_ups
            .entries
            .iter()
            .find(|entry| entry.id == id)?;
        self.follow_ups.editing = Some(id);
        Some(entry.prompt.text.clone())
    }

    pub(crate) fn cancel_follow_up_edit(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.follow_ups.editing == Some(id) {
            self.follow_ups.editing = None;
            self.dispatch_next_follow_up(cx);
        }
    }

    pub(crate) fn save_follow_up_edit(
        &mut self,
        id: u64,
        text: String,
        send_now: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(entry) = self
            .follow_ups
            .entries
            .iter_mut()
            .find(|entry| entry.id == id)
        else {
            return false;
        };
        if text.trim().is_empty() && entry.prompt.images.is_empty() && entry.prompt.files.is_empty()
        {
            return false;
        }
        entry.prompt.text = text;
        self.follow_ups.editing = None;
        if send_now {
            self.promote_follow_up(id, cx);
        } else {
            self.dispatch_next_follow_up(cx);
            self.changed(cx);
        }
        true
    }

    pub(crate) fn remove_follow_up(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.follow_ups.remove(id).is_some() {
            self.dispatch_next_follow_up(cx);
            self.changed(cx);
        }
    }

    pub(crate) fn reorder_follow_up(&mut self, source: u64, target: u64, cx: &mut Context<Self>) {
        if self.follow_ups.reorder(source, target) {
            self.changed(cx);
        }
    }

    pub(crate) fn promote_follow_up(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(mut entry) = self.follow_ups.remove(id) else {
            return;
        };
        if let Some(turn) = self.steering_target() {
            self.send_steer(entry.prompt, turn, cx);
        } else {
            entry.priority = true;
            self.follow_ups.entries.push_front(entry);
            if !self.is_running() {
                self.follow_ups.paused = false;
                self.dispatch_next_follow_up(cx);
            }
        }
        self.changed(cx);
    }

    pub(super) fn queue_follow_up(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        let entry = self.follow_ups.entry(prompt);
        self.follow_ups.entries.push_back(entry);
        self.changed(cx);
    }

    pub(super) fn insert_deferred_steers(&mut self, messages: Vec<SteeringMessage>) {
        let first_waiting = self
            .follow_ups
            .entries
            .iter()
            .take_while(|entry| entry.priority)
            .count();
        for (index, message) in messages.into_iter().enumerate() {
            let message = self
                .take_pending_steer(message.timestamp)
                .unwrap_or(message);
            let mut entry = self.follow_ups.entry(message.prompt);
            entry.priority = true;
            self.follow_ups.entries.insert(first_waiting + index, entry);
        }
    }

    pub(super) fn defer_steering(
        &mut self,
        messages: Vec<SteeringMessage>,
        cx: &mut Context<Self>,
    ) {
        self.insert_deferred_steers(messages);
        self.dispatch_next_follow_up(cx);
        self.changed(cx);
    }

    pub(super) fn dispatch_next_follow_up(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        if let Some(prompt) = self.follow_ups.next() {
            self.dispatch_prompt(prompt, cx);
        }
    }

    /// The primary and alternate actions swap between waiting and steering.
    pub(crate) fn submit_composer_prompt(
        &mut self,
        prompt: Prompt,
        queue_by_default: bool,
        alternate: bool,
        cx: &mut Context<Self>,
    ) {
        if prompt.is_empty() || !self.child_accepts_input() {
            return;
        }
        if queue_by_default == alternate
            && let Some(turn) = self.steering_target()
        {
            self.send_steer(prompt, turn, cx);
        } else {
            self.send_prompt(prompt, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use micro_runtime::attachments::Attachment;

    #[test]
    fn drag_reordering_preserves_messages_and_edit_locks() {
        let mut queue = FollowUps::default();
        for text in ["first", "second", "third"] {
            let item = queue.entry(Prompt::text(text));
            queue.entries.push_back(item);
        }
        queue.entries[0].priority = true;
        queue.editing = Some(2);
        assert!(!queue.reorder(0, 2));
        queue.editing = None;
        assert!(!queue.reorder(0, 99));
        assert!(queue.reorder(0, 2));
        assert!(queue.entries.iter().all(|entry| !entry.priority));
        assert_eq!(queue.next(), Some(Prompt::text("second")));
        assert!(queue.reorder(0, 2));
        assert_eq!(queue.next(), Some(Prompt::text("first")));
        assert_eq!(queue.next(), Some(Prompt::text("third")));
    }

    #[test]
    fn pending_prompts_keep_their_attachments_and_fifo_order_through_queue_actions() {
        let mut queue = FollowUps::default();
        let image = Attachment {
            data: "image".into(),
            mime_type: "image/png".into(),
        };
        let entry = queue.entry(Prompt {
            text: "first".into(),
            images: vec![image.clone()],
            files: Vec::new(),
        });
        queue.entries.push_back(entry);
        let entry = queue.entry(Prompt::text("remove"));
        queue.entries.push_back(entry);
        let entry = queue.entry(Prompt::text("promote"));
        queue.entries.push_back(entry);

        queue.editing = Some(0);
        assert!(queue.next().is_none());
        queue.entries[0].prompt.text = "edited".into();
        queue.editing = None;

        queue.remove(1).unwrap();
        let promoted = queue.remove(2).unwrap();
        queue.entries.push_front(promoted);
        queue.paused = true;
        assert!(queue.next().is_none());
        queue.paused = false;
        assert_eq!(queue.next(), Some(Prompt::text("promote")));
        assert_eq!(
            queue.next(),
            Some(Prompt {
                text: "edited".into(),
                images: vec![image],
                files: Vec::new(),
            })
        );
        assert!(queue.next().is_none());
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    use crate::engine::{Command, EngineEvent, SessionHandle};
    use crate::store::ThreadState;
    use crate::thread::{ThreadStatus, UNTITLED};
    use gpui::AppContext as _;
    use std::path::PathBuf;

    #[test]
    fn composer_actions_dispatch_steering_once_and_resume_pending_messages_in_order() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (session, mut commands) = SessionHandle::command_channel(runtime.handle());
        let app = gpui::TestAppContext::single();
        app.update(|cx| {
            let thread = cx.new(|_| Thread::new(PathBuf::new(), ThreadState::new(UNTITLED, None)));
            thread.update(cx, |thread, cx| {
                thread.session = Some(session);
                thread.status = ThreadStatus::Idle;
                thread.submit_composer_prompt(Prompt::text("initial"), true, false, cx);
                assert!(matches!(commands.try_recv().unwrap(), Command::Prompt(prompt) if prompt.text == "initial"));

                thread.handle(EngineEvent::TurnStarted(1), cx);
                thread.submit_composer_prompt(Prompt::text("keep"), true, false, cx);
                thread.submit_composer_prompt(Prompt::text("steer"), true, true, cx);
                assert!(matches!(commands.try_recv().unwrap(), Command::Steer { message, turn: 1 } if message.prompt.text == "steer"));
                thread.submit_composer_prompt(Prompt::text("remove"), false, true, cx);
                thread.submit_composer_prompt(Prompt::text("promote"), false, true, cx);

                thread.remove_follow_up(1, cx);
                assert_eq!(thread.begin_follow_up_edit(0).as_deref(), Some("keep"));
                assert!(thread.save_follow_up_edit(0, "edited".into(), false, cx));
                thread.promote_follow_up(2, cx);
                thread.promote_follow_up(2, cx);
                let Command::Steer { message, turn: 1 } = commands.try_recv().unwrap() else { panic!("expected a steer") };
                assert_eq!(message.prompt.text, "promote");
                assert!(commands.try_recv().is_err());

                thread.stop(cx);
                assert!(matches!(commands.try_recv().unwrap(), Command::Stop));
                thread.handle(EngineEvent::TurnFinished {
                    interrupted: true,
                    seconds: 1,
                    pending: vec![message],
                }, cx);
                let mut waiting = thread.waiting_follow_ups();
                let returned = waiting.next().unwrap();
                assert_eq!(returned.prompt.text, "promote");
                let returned_id = returned.id;
                assert_eq!(waiting.next().unwrap().prompt.text, "edited");
                assert!(waiting.next().is_none());
                drop(waiting);
                assert!(commands.try_recv().is_err());

                thread.promote_follow_up(returned_id, cx);
                assert!(matches!(commands.try_recv().unwrap(), Command::Prompt(prompt) if prompt.text == "promote"));
                thread.handle(EngineEvent::TurnFinished {
                    interrupted: false,
                    seconds: 1,
                    pending: Vec::new(),
                }, cx);
                assert!(matches!(commands.try_recv().unwrap(), Command::Prompt(prompt) if prompt.text == "edited"));
                assert!(commands.try_recv().is_err());
                assert_eq!(thread.waiting_follow_ups().len(), 0);
            });
        });
    }
}
