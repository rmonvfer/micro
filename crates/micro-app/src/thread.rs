//! One conversation with an agent: its micro session, its transcript, and
//! the questions it is waiting on.

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{App, Context, EventEmitter, Task};
use micro_types::{
    clamp_thinking_level, AgentEvent, CompactionStatus, Message, StopReason, ThinkingLevel,
};

use crate::{
    engine::{
        self, Choice, Command, EngineEvent, History, HistoryItem, Prompt, Question, SessionConfig,
        SessionHandle, SessionInfo, SteeringMessage, TimelineMarker,
    },
    store::{now_ms, Access, ThreadState},
    transcript::{Entry, NoticeKind, Transcript},
};

/// Title a thread carries until its first prompt names it.
pub const UNTITLED: &str = "New thread";
const TITLE_LENGTH: usize = 60;
/// Title of a thread whose first prompt was only images.
const IMAGE_TITLE: &str = "Image";

#[derive(Clone, Debug, PartialEq)]
pub enum ThreadStatus {
    /// No session yet; one starts with the first prompt or when the thread
    /// is opened.
    Dormant,
    Starting,
    Idle,
    Running,
    Failed(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum TurnOutcome {
    #[default]
    Complete,
    Interrupted,
    Failed,
}

pub enum ThreadEvent {
    BrowserRequest(std::cell::RefCell<Option<micro_runtime::browser_tool::BrowserRequest>>),
    /// Anything shown changed.
    Updated,
    /// What harness saves about the thread changed.
    StateChanged,
    /// An earlier prompt was recalled.
    Draft(String),
    EditDraft(Prompt),
    /// The agent did not accept one or more prompts.
    SendFailed,
    /// A turn ended.
    Finished,
    /// micro asked the user something.
    NeedsAnswer,
}

#[derive(Default)]
pub struct ExtensionDrawings {
    pub title: Option<String>,
    entries: std::collections::BTreeMap<(String, String), engine::ExtensionDrawing>,
}

impl ExtensionDrawings {
    fn apply(&mut self, drawing: engine::ExtensionDrawing) {
        let key = (drawing.method.clone(), drawing.key.clone());
        match drawing.method.as_str() {
            "deactivate_extension" => {
                self.entries
                    .retain(|_, entry| entry.owner.as_deref() != Some(&drawing.key));
            }
            "set_title" => {
                self.title = (!drawing.key.trim().is_empty()).then_some(drawing.key);
            }
            "set_status" => match drawing.detail.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => {
                    self.entries.insert(key, drawing);
                }
                _ => {
                    self.entries.remove(&key);
                }
            },
            _ if drawing.lines.is_empty() => {
                self.entries.remove(&key);
            }
            _ => {
                self.entries.insert(key, drawing);
            }
        }
    }

    pub fn lines(&self, method: &str, below: bool) -> Vec<String> {
        self.entries
            .values()
            .filter(|drawing| {
                drawing.method == method
                    && (method != "set_widget"
                        || (drawing.detail.as_deref() == Some("belowEditor")) == below)
            })
            .flat_map(|drawing| {
                if method == "set_status" {
                    drawing.detail.iter().cloned().collect::<Vec<_>>()
                } else {
                    drawing.lines.clone()
                }
            })
            .map(|line| {
                line.chars()
                    .filter(|character| !character.is_control() || matches!(character, '\n' | '\t'))
                    .collect()
            })
            .collect()
    }
}

#[derive(Default)]
struct DraftMetadata {
    model: Option<engine::DraftModel>,
    default_thinking: Option<ThinkingLevel>,
    default_access: Option<Access>,
    metadata_request: Option<(Option<(String, String)>, PathBuf)>,
    metadata_task: Option<Task<()>>,
    commands: Option<(PathBuf, Vec<engine::SlashCommand>)>,
    commands_task: Option<Task<()>>,
}

pub struct Thread {
    pub state: ThreadState,
    pub project: PathBuf,
    pub transcript: Transcript,
    pub status: ThreadStatus,
    pub(super) child_activity: Option<micro_types::ChildAgentActivity>,
    pub info: Option<SessionInfo>,
    draft: DraftMetadata,
    pending_model: Option<(String, String)>,
    pub questions: VecDeque<Question>,
    approvals: HashMap<String, tokio::sync::oneshot::Sender<micro_tools::AccessApproval>>,
    pub drawings: ExtensionDrawings,
    /// A list a command offered, waiting for a pick.
    pub choice: Option<Choice>,
    /// What the session has cost so far, once micro's ledger can price it.
    pub cost: Option<f64>,
    /// The session restarts once the running turn ends, to take on a new
    /// sandbox.
    restart_pending: bool,
    /// Bumped on every change to the transcript, so views know to refresh.
    pub revision: u64,
    /// A prompt was sent before the session was ready; it runs once it is.
    prompt_waiting: bool,
    follow_ups: FollowUps,
    dispatching: VecDeque<Prompt>,
    pub(super) unsent: VecDeque<Prompt>,
    pub(super) failure: Option<RunFailure>,
    pub(super) turn_outcome: TurnOutcome,
    pub(super) turn_history: engine::TurnHistory,
    pub(super) editing_history: bool,
    /// When the running turn started.
    turn_started: Option<Instant>,
    steering_turn: Option<u64>,
    session: Option<SessionHandle>,
    session_saved: bool,
    closing_session: Option<tokio::task::JoinHandle<()>>,
    _events: Option<Task<()>>,
}

#[derive(Debug)]
pub(super) struct RunFailure {
    pub id: u64,
    pub raw: String,
    pub dismissed: bool,
    pub notice: Option<usize>,
}

mod delegated;
mod follow_ups;
use follow_ups::FollowUps;

impl EventEmitter<ThreadEvent> for Thread {}

impl Thread {
    pub fn new(project: PathBuf, state: ThreadState) -> Self {
        Self {
            state,
            project,
            transcript: Transcript::default(),
            status: ThreadStatus::Dormant,
            child_activity: None,
            info: None,
            draft: DraftMetadata::default(),
            pending_model: None,
            questions: VecDeque::new(),
            approvals: HashMap::new(),
            drawings: ExtensionDrawings::default(),
            choice: None,
            cost: None,
            restart_pending: false,
            revision: 0,
            prompt_waiting: false,
            follow_ups: FollowUps::default(),
            dispatching: VecDeque::new(),
            unsent: VecDeque::new(),
            failure: None,
            turn_outcome: TurnOutcome::Complete,
            turn_history: engine::TurnHistory::default(),
            editing_history: false,
            turn_started: None,
            steering_turn: None,
            session: None,
            session_saved: false,
            closing_session: None,
            _events: None,
        }
    }

    /// Where the agent works: the thread's worktree, or the project itself.
    pub fn cwd(&self) -> PathBuf {
        if let Some(origin) = &self.state.side_chat {
            return origin.cwd.clone();
        }
        self.state
            .worktree
            .as_ref()
            .map(|worktree| worktree.path.clone())
            .unwrap_or_else(|| self.project.clone())
    }

    /// Whether the agent is working on a prompt, or about to.
    pub fn is_running(&self) -> bool {
        self.editing_history
            || self.status == ThreadStatus::Running
            || (self.status == ThreadStatus::Starting && self.prompt_waiting)
    }

    pub fn needs_answer(&self) -> bool {
        !self.questions.is_empty()
            || self
                .approvals
                .values()
                .any(|response| !response.is_closed())
    }

    fn session_config(&self, cx: &App) -> SessionConfig {
        SessionConfig {
            cwd: self.cwd(),
            resume: self.state.session_id.clone(),
            model: self.state.model.clone(),
            thinking: self.state.thinking,
            sandbox: self.state.access.map(|access| access.sandbox().to_string()),
            device_access: crate::settings::SettingsStore::device_access(cx),
        }
    }

    pub(crate) fn child_accepts_input(&self) -> bool {
        if self.state.delegated_by.is_none() || self.session.is_some() {
            return true;
        }
        self.child_activity.as_ref().is_some_and(|activity| {
            if activity.status == micro_types::ChildAgentStatus::Running {
                micro_runtime::runtime::child_can_steer(&activity.session_id)
            } else {
                micro_runtime::runtime::watch_child(&activity.session_id).is_none()
            }
        })
    }

    pub(super) fn restore_existing_session(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.state.session_id.clone() else {
            return;
        };
        if self.session.is_some() {
            return;
        }
        if self.state.delegated_by.is_some() {
            self.ensure_started(cx);
            return;
        }

        let store = engine::session_store(cx).clone();
        let candidate = id.clone();
        let check = engine::handle(cx).spawn(async move { store.exists(&candidate).await });
        cx.spawn(async move |entity, cx| {
            let result = check.await;
            let _ = entity.update(cx, |thread, cx| {
                if thread.session.is_some() || thread.state.session_id.as_ref() != Some(&id) {
                    return;
                }
                if matches!(result, Ok(Ok(false))) {
                    thread.state.session_id = None;
                    cx.emit(ThreadEvent::StateChanged);
                    thread.changed(cx);
                } else {
                    thread.ensure_started(cx);
                }
            });
        })
        .detach();
    }

    /// Start the micro session, resuming the saved one when there is one.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if self.state.delegated_by.is_some()
            && self.session.is_none()
            && (self
                .child_activity
                .as_ref()
                .is_none_or(|activity| activity.status == micro_types::ChildAgentStatus::Running)
                || !self.child_accepts_input())
        {
            self.follow_delegated_session(cx);
            return;
        }
        if self.session.is_some() {
            return;
        }
        let (sender, receiver) = async_channel::unbounded();
        let config = self.session_config(cx);
        self.session = Some(engine::start(
            config,
            sender,
            self.closing_session.take(),
            cx,
        ));
        self.status = ThreadStatus::Starting;
        self._events = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = receiver.recv().await {
                if this
                    .update(cx, |thread, cx| thread.handle(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    fn command(&mut self, command: Command, cx: &mut Context<Self>) -> bool {
        self.ensure_started(cx);
        let Some(session) = &self.session else {
            return false;
        };
        match session.try_send(command) {
            Ok(()) => true,
            Err(command) => {
                if self.status != ThreadStatus::Starting {
                    match command {
                        Command::Prompt(prompt) => self.dispatching.push_back(prompt),
                        Command::Steer { message, .. } => {
                            self.dispatching.push_back(message.prompt)
                        }
                        _ => {}
                    }
                }
                self.handle(
                    EngineEvent::Failed(
                        "The agent session closed before accepting the message.".into(),
                    ),
                    cx,
                );
                false
            }
        }
    }

    pub(super) fn show_error(&mut self, message: String, cx: &mut Context<Self>) {
        self.set_error(message);
        self.changed(cx);
    }

    fn set_error(&mut self, raw: String) {
        self.failure = Some(RunFailure {
            id: self.revision,
            raw,
            dismissed: false,
            notice: None,
        });
    }

    pub(super) fn dismiss_failure(&mut self, cx: &mut Context<Self>) {
        if let Some(failure) = &mut self.failure {
            failure.dismissed = true;
            self.changed(cx);
        }
    }

    fn send_user_command(&mut self, prompt: Prompt, cx: &mut Context<Self>) -> bool {
        if !self.child_accepts_input() {
            return false;
        }
        self.ensure_started(cx);
        if self.status == ThreadStatus::Starting {
            self.dispatching.push_back(prompt.clone());
        }
        self.failure = None;
        self.turn_outcome = TurnOutcome::Complete;
        self.command(Command::Prompt(prompt), cx)
    }

    /// Send text alone as a prompt.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) {
        self.send_prompt(Prompt::text(text), cx);
    }

    /// Start a turn or keep the message waiting behind the running turn.
    pub fn send_prompt(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        if !self.child_accepts_input() || prompt.is_empty() {
            return;
        }
        if self.is_running() {
            self.queue_follow_up(prompt, cx);
            return;
        }
        self.follow_ups.paused = false;
        if self.waiting_follow_ups().len() > 0 {
            self.queue_follow_up(prompt, cx);
            self.dispatch_next_follow_up(cx);
        } else {
            self.dispatch_prompt(prompt, cx);
        }
    }

    fn dispatch_prompt(&mut self, prompt: Prompt, cx: &mut Context<Self>) {
        let first_side_prompt = self.state.side_chat.as_mut().is_some_and(|origin| {
            let first = !origin.started;
            origin.started = true;
            first
        });
        if self.state.title == UNTITLED || first_side_prompt {
            self.state.title = match prompt.text.trim().is_empty() {
                true => IMAGE_TITLE.to_string(),
                false => title_from(prompt.text.trim()),
            };
        }
        self.state.updated_at = now_ms();
        if !self.send_user_command(prompt, cx) {
            return;
        }
        match self.status {
            ThreadStatus::Starting => self.prompt_waiting = true,
            _ => self.status = ThreadStatus::Running,
        }
        cx.emit(ThreadEvent::StateChanged);
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if self.session.is_none()
            && let Some(activity) = &self.child_activity
        {
            micro_runtime::runtime::stop_child(&activity.session_id);
        }
        self.follow_ups.paused = true;
        if let Some(session) = &self.session {
            session.send(Command::Stop);
        }
        self.prompt_waiting = false;
        cx.notify();
    }

    pub fn refresh_model_metadata(&mut self, cx: &mut Context<Self>) {
        if self.state.delegated_by.is_some() {
            return;
        }
        let request = (self.state.model.clone(), self.cwd());
        if self.draft.metadata_request.as_ref() == Some(&request) {
            return;
        }
        self.draft.metadata_request = Some(request.clone());
        self.draft.metadata_task = Some(cx.spawn(async move |this, cx| {
            let (request, metadata) = cx
                .background_executor()
                .spawn(async move {
                    let metadata = engine::draft_model_metadata(request.0.as_ref(), &request.1);
                    (request, metadata)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.draft.metadata_request.as_ref() == Some(&request) {
                    this.draft.metadata_request = None;
                    if this.state.model == request.0 && this.cwd() == request.1 {
                        this.draft.default_thinking = Some(metadata.default_thinking);
                        this.draft.default_access = metadata.access;
                        this.draft.model = metadata.model;
                        cx.emit(ThreadEvent::Updated);
                        cx.notify();
                    }
                }
            });
        }));
    }

    pub(super) fn composer_commands(&self) -> &[engine::SlashCommand] {
        self.info
            .as_ref()
            .map(|info| info.commands.as_slice())
            .or_else(|| {
                self.draft
                    .commands
                    .as_ref()
                    .filter(|(cwd, _)| cwd == &self.cwd())
                    .map(|(_, commands)| commands.as_slice())
            })
            .unwrap_or_else(|| engine::builtin_slash_commands())
    }

    pub(super) fn refresh_draft_commands(&mut self, cx: &mut Context<Self>) {
        if self.info.is_some() || self.draft.commands_task.is_some() {
            return;
        }
        let cwd = self.cwd();
        if self
            .draft
            .commands
            .as_ref()
            .is_some_and(|(loaded, _)| loaded == &cwd)
        {
            return;
        }
        let requested = cwd.clone();
        let commands =
            engine::handle(cx).spawn(async move { engine::draft_slash_commands(&requested).await });
        self.draft.commands_task = Some(cx.spawn(async move |this, cx| {
            let result = commands.await;
            let _ = this.update(cx, |this, cx| {
                this.draft.commands_task = None;
                if let Ok(commands) = result {
                    this.draft.commands = Some((cwd, commands));
                    cx.emit(ThreadEvent::Updated);
                    cx.notify();
                }
            });
        }));
    }

    pub fn default_thinking(&self) -> Option<ThinkingLevel> {
        self.draft.default_thinking
    }

    pub fn model_identity(&self) -> Option<(&str, &str)> {
        self.state
            .model
            .as_ref()
            .map(|(provider, id)| (provider.as_str(), id.as_str()))
            .or_else(|| {
                self.info
                    .as_ref()
                    .map(|i| (i.provider.as_str(), i.model_id.as_str()))
            })
            .or_else(|| {
                self.draft
                    .model
                    .as_ref()
                    .map(|m| (m.provider.as_str(), m.id.as_str()))
            })
    }

    fn selected_info(&self) -> Option<&SessionInfo> {
        self.info
            .as_ref()
            .filter(|info| self.model_identity() == Some((&info.provider, &info.model_id)))
    }

    fn selected_draft(&self) -> Option<&engine::DraftModel> {
        self.draft
            .model
            .as_ref()
            .filter(|m| self.model_identity() == Some((&m.provider, &m.id)))
    }

    pub fn model_label(&self) -> &str {
        self.selected_info()
            .map(|i| i.model_name.as_str())
            .or_else(|| self.selected_draft().map(|m| m.name.as_str()))
            .or(self.state.model_name.as_deref())
            .or_else(|| self.model_identity().map(|(_, id)| id))
            .unwrap_or("Model")
    }

    pub fn thinking_levels(&self) -> Vec<ThinkingLevel> {
        self.selected_info()
            .map(|info| info.thinking_levels.clone())
            .or_else(|| self.selected_draft().map(|model| model.levels.clone()))
            .unwrap_or_default()
    }

    pub fn thinking_level(&self) -> ThinkingLevel {
        let desired = self
            .state
            .thinking
            .or_else(|| self.selected_info().map(|info| info.thinking))
            .or(self.draft.default_thinking)
            .unwrap_or_default();
        clamp_thinking_level(&self.thinking_levels(), desired)
    }

    pub fn set_model(&mut self, provider: String, id: String, cx: &mut Context<Self>) {
        self.state.model = Some((provider.clone(), id.clone()));
        self.state.model_name = None;
        self.refresh_model_metadata(cx);
        if self.session.is_some()
            && self.status == ThreadStatus::Idle
            && !self.session_has_history()
        {
            self.defer_unwritten_session(cx);
        } else if let Some(session) = &self.session {
            self.pending_model = self.state.model.clone();
            session.send(Command::SetModel {
                provider,
                id,
                thinking: self.state.thinking.or(self.draft.default_thinking),
            });
        }
        cx.emit(ThreadEvent::StateChanged);
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    pub fn set_thinking(&mut self, level: ThinkingLevel, cx: &mut Context<Self>) {
        self.apply_thinking(Some(level), level, cx);
    }

    pub fn reset_thinking(&mut self, default: ThinkingLevel, cx: &mut Context<Self>) {
        self.apply_thinking(None, default, cx);
    }

    fn apply_thinking(
        &mut self,
        choice: Option<ThinkingLevel>,
        level: ThinkingLevel,
        cx: &mut Context<Self>,
    ) {
        self.state.thinking = choice;
        if let Some(session) = &self.session {
            session.send(Command::SetThinking(level));
        }
        cx.emit(ThreadEvent::StateChanged);
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    fn receive_model(&mut self, info: SessionInfo) {
        if self.pending_model.is_none() {
            self.state.model = Some((info.provider.clone(), info.model_id.clone()));
            self.state.model_name = Some(info.model_name.clone());
        }
        self.info = Some(info);
    }

    /// Run a slash command line, such as `/resume` or a skill.
    pub fn run_command(&mut self, line: String, cx: &mut Context<Self>) {
        self.choice = None;
        self.command(Command::Slash(line), cx);
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    /// Run the command behind an item of the offered list.
    pub fn pick(&mut self, command: String, cx: &mut Context<Self>) {
        self.run_command(command, cx);
    }

    pub fn dismiss_choice(&mut self, cx: &mut Context<Self>) {
        if self.choice.take().is_some() {
            cx.emit(ThreadEvent::Updated);
            cx.notify();
        }
    }

    /// The access the agent runs with: the thread's choice, or what micro's
    /// settings gave the session.
    pub fn access(&self) -> Option<Access> {
        self.state
            .access
            .or_else(|| {
                self.info
                    .as_ref()
                    .and_then(|info| Access::from_sandbox(&info.sandbox))
            })
            .or(self.draft.default_access)
    }

    /// Change how freely the agent may act. The session restarts under the
    /// new sandbox, carrying on the same conversation.
    pub fn set_access(&mut self, access: Access, cx: &mut Context<Self>) {
        if self.access() == Some(access) && self.state.access.is_some() {
            return;
        }
        self.state.access = Some(access);
        cx.emit(ThreadEvent::StateChanged);
        let starting = self.status == ThreadStatus::Starting;
        match (self.session.is_some(), starting || self.is_running()) {
            (true, false) => self.restart(cx),
            (true, true) => self.restart_pending = true,
            (false, _) => {}
        }
        cx.notify();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        self.restart_pending = false;
        if !self.session_has_history() {
            self.defer_unwritten_session(cx);
            return;
        }
        self.shut_down();
        self.ensure_started(cx);
    }

    fn session_has_history(&self) -> bool {
        self.session_saved || self.transcript.has_messages()
    }

    fn defer_unwritten_session(&mut self, cx: &mut Context<Self>) {
        self.shut_down();
        self.info = None;
        self.status = ThreadStatus::Dormant;
        self.changed(cx);
    }

    /// How full the model's context is, from the last request's input.
    pub fn context_used(&self) -> Option<f32> {
        let window = self.info.as_ref()?.context_window;
        let used = self.transcript.last_input_tokens()?;
        (window > 0).then(|| (used as f32 / window as f32).min(1.))
    }

    /// Answer the oldest open question with one of its options.
    pub fn choose(&mut self, option: &str, cx: &mut Context<Self>) {
        if let Some(question) = self.questions.pop_front() {
            question.choose(option);
            cx.emit(ThreadEvent::Updated);
            cx.notify();
        }
    }

    pub fn reply(&mut self, text: String, cx: &mut Context<Self>) {
        if let Some(question) = self.questions.pop_front() {
            question.reply(text);
            cx.emit(ThreadEvent::Updated);
            cx.notify();
        }
    }

    pub(crate) fn submit_questionnaire(&mut self, cx: &mut Context<Self>) {
        if self
            .questions
            .front()
            .and_then(|question| question.questionnaire.as_ref())
            .is_some_and(|questionnaire| questionnaire.submission().is_some())
            && let Some(question) = self.questions.pop_front()
        {
            question.submit_questionnaire();
            self.changed(cx);
        }
    }

    pub fn dismiss_question(&mut self, cx: &mut Context<Self>) {
        if let Some(question) = self.questions.pop_front() {
            question.cancel();
            cx.emit(ThreadEvent::Updated);
            cx.notify();
        }
    }

    pub(crate) fn can_respond_to_approval(&self, id: &str) -> bool {
        self.approvals
            .get(id)
            .is_some_and(|response| !response.is_closed())
    }

    pub(crate) fn respond_to_approval(
        &mut self,
        id: &str,
        approval: micro_tools::AccessApproval,
        cx: &mut Context<Self>,
    ) {
        if let Some(response) = self.approvals.remove(id) {
            let _ = response.send(approval);
            self.changed(cx);
        }
    }

    /// End the session, letting it finish writing its log.
    pub fn shut_down(&mut self) {
        if let Some(session) = self.session.take() {
            self.closing_session = Some(session.shut_down());
        }
        self.steering_turn = None;
        self.pending_model = None;
        self._events = None;
        self.approvals.clear();
        for question in self.questions.drain(..) {
            question.cancel();
        }
    }

    /// Take the closing session join handle so app shutdown can await log flushing.
    pub fn take_closing_session(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        self.closing_session.take()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.emit(ThreadEvent::Updated);
        cx.notify();
    }

    fn record_outcome(&mut self, reason: StopReason, error: Option<&str>) {
        match reason {
            StopReason::Error => {
                self.turn_outcome = TurnOutcome::Failed;
                self.set_error(
                    error
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or("The model request failed.")
                        .to_owned(),
                );
            }
            StopReason::Aborted => self.turn_outcome = TurnOutcome::Interrupted,
            _ => {}
        }
    }

    fn index_failure_notice(&mut self) {
        if let Some(failure) = &mut self.failure
            && matches!(
                self.transcript.entries.last(),
                Some(Entry::Notice {
                    kind: NoticeKind::Error,
                    ..
                })
            )
        {
            failure.notice = self.transcript.entries.len().checked_sub(1);
        }
    }

    pub fn elapsed_work(&self) -> Option<Duration> {
        self.turn_started.map(|started| started.elapsed())
    }

    pub(super) fn edit_from(&mut self, entry: String, cx: &mut Context<Self>) {
        if self.is_running() || !self.state.draft.is_empty() || self.needs_answer() {
            return;
        }
        if self.command(Command::EditFrom(entry), cx) {
            self.editing_history = true;
            self.follow_ups.paused = true;
            self.changed(cx);
        }
    }

    fn load_history(&mut self, history: &History) {
        self.turn_history = history.1.clone();
        self.transcript = Transcript::from_session(history);
        self.failure = None;
        self.turn_outcome = TurnOutcome::Complete;
        if !self.prompt_waiting
            && let Some(Message::Assistant(message)) =
                history.0.iter().rev().find_map(|item| match item {
                    HistoryItem::Message(message) => Some(message),
                    _ => None,
                })
        {
            self.record_outcome(message.stop_reason, message.error.as_deref());
            self.index_failure_notice();
        }
        if matches!(
            self.transcript.entries.last(),
            Some(Entry::Interrupted { .. })
        ) {
            self.turn_outcome = TurnOutcome::Interrupted;
            self.failure = None;
        }
    }

    fn handle(&mut self, event: EngineEvent, cx: &mut Context<Self>) {
        match event {
            EngineEvent::Ready {
                info,
                history,
                saved,
            } => {
                self.dispatching.clear();
                if self.transcript.entries.is_empty() {
                    self.load_history(&history);
                }
                self.session_saved = saved;
                self.state.session_id = (saved || self.prompt_waiting).then(|| info.id.clone());
                self.receive_model(info);
                self.status = match std::mem::take(&mut self.prompt_waiting) {
                    true => ThreadStatus::Running,
                    false => ThreadStatus::Idle,
                };
                if self.restart_pending && self.status == ThreadStatus::Idle {
                    self.restart(cx);
                }
                cx.emit(ThreadEvent::StateChanged);
                self.dispatch_next_follow_up(cx);
                self.changed(cx);
            }
            EngineEvent::Agent(event) => {
                self.status = ThreadStatus::Running;
                self.turn_started.get_or_insert_with(Instant::now);
                let ended = matches!(
                    &event,
                    AgentEvent::MessageEnd {
                        message: Message::Assistant(_)
                    }
                );
                match &event {
                    AgentEvent::MessageStart {
                        message: Message::User { timestamp, .. },
                    } => {
                        self.acknowledge_steer(*timestamp);
                    }
                    AgentEvent::AgentStart => {
                        self.failure = None;
                        self.turn_outcome = TurnOutcome::Complete;
                    }
                    AgentEvent::MessageEnd {
                        message: Message::Assistant(message),
                    } => self.record_outcome(message.stop_reason, message.error.as_deref()),
                    AgentEvent::AgentEnd { .. } => self.steering_turn = None,
                    _ => {}
                }
                self.transcript.apply(event);
                if ended && self.turn_outcome == TurnOutcome::Failed {
                    self.index_failure_notice();
                }
                self.changed(cx);
            }
            EngineEvent::BrowserRequest(request) => cx.emit(ThreadEvent::BrowserRequest(
                std::cell::RefCell::new(Some(request)),
            )),
            EngineEvent::SandboxApproval(request) => {
                self.approvals
                    .insert(request.activity.id.clone(), request.response);
                self.transcript
                    .apply_marker(&TimelineMarker::SandboxApproval(request.activity));
                cx.emit(ThreadEvent::NeedsAnswer);
                self.changed(cx);
            }
            EngineEvent::Question(question) => {
                self.questions.push_back(question);
                cx.emit(ThreadEvent::NeedsAnswer);
                self.changed(cx);
            }
            EngineEvent::PackageThemes(paths) => {
                crate::theme::add_package_themes(&paths, cx);
            }
            EngineEvent::SelectTheme(name) => {
                if !crate::theme::select_package_theme(&name, cx) {
                    self.transcript
                        .notice(format!("Unknown theme \"{name}\""), NoticeKind::Error);
                    self.changed(cx);
                }
            }
            EngineEvent::ExtensionDrawing(drawing) => {
                self.drawings.apply(drawing);
                self.changed(cx);
            }
            EngineEvent::ExtensionPrompt(text) => self.send(text, cx),
            EngineEvent::Cost(cost) => {
                self.cost = cost;
                cx.emit(ThreadEvent::Updated);
                cx.notify();
            }
            EngineEvent::Choose(choice) => {
                self.choice = Some(choice);
                self.changed(cx);
            }
            EngineEvent::TurnHistory(history) => self.turn_history = history,
            EngineEvent::EditReady(prompt) => {
                self.editing_history = false;
                cx.emit(ThreadEvent::EditDraft(prompt));
                self.changed(cx);
            }
            EngineEvent::EditFailed(error) => {
                self.editing_history = false;
                self.show_error(error, cx);
            }
            EngineEvent::Reloaded {
                history,
                session_id,
            } => {
                self.load_history(&history);
                self.session_saved = session_id.is_some();
                if let (Some(info), Some(id)) = (&mut self.info, &session_id) {
                    info.id = id.clone();
                }
                self.state.session_id = session_id;
                cx.emit(ThreadEvent::StateChanged);
                self.changed(cx);
            }
            EngineEvent::Compaction(activity) => {
                self.status = if matches!(activity.status, CompactionStatus::Running) {
                    ThreadStatus::Running
                } else {
                    ThreadStatus::Idle
                };
                if matches!(
                    activity.status,
                    CompactionStatus::Stopped { .. } | CompactionStatus::Failed { .. }
                ) {
                    self.follow_ups.paused = true;
                }
                self.transcript.compaction_activity(activity);
                if self.status == ThreadStatus::Idle {
                    if self.restart_pending {
                        self.restart(cx);
                    }
                    cx.emit(ThreadEvent::Finished);
                    self.dispatch_next_follow_up(cx);
                }
                self.changed(cx);
            }
            EngineEvent::Activity(marker) => {
                if let TimelineMarker::SandboxApproval(approval) = &marker {
                    self.approvals.remove(&approval.id);
                }
                self.transcript.apply_marker(&marker);
                self.changed(cx);
            }
            EngineEvent::Draft(draft) => cx.emit(ThreadEvent::Draft(draft)),
            EngineEvent::Notice(text) => {
                self.transcript.notice(text, NoticeKind::Info);
                self.changed(cx);
            }
            EngineEvent::TurnStarted(turn) => {
                if self.state.session_id.is_none() {
                    self.state.session_id = self.info.as_ref().map(|info| info.id.clone());
                    cx.emit(ThreadEvent::StateChanged);
                }
                self.status = ThreadStatus::Running;
                self.steering_turn = Some(turn);
                self.changed(cx);
            }
            EngineEvent::SteeringDeferred(message) => {
                self.defer_steering(vec![message], cx);
            }
            EngineEvent::PromptDeferred(prompt) => self.queue_follow_up(prompt, cx),
            EngineEvent::TurnFinished {
                interrupted,
                seconds,
                pending,
            } => {
                self.transcript.settle();
                self.questions.retain(Question::is_pending);
                self.steering_turn = None;
                if interrupted {
                    self.turn_outcome = TurnOutcome::Interrupted;
                    self.failure = None;
                }
                self.turn_started = None;
                match self.turn_outcome {
                    TurnOutcome::Interrupted => self.transcript.interrupted(Some(seconds)),
                    TurnOutcome::Complete => self.transcript.worked(seconds),
                    TurnOutcome::Failed => {}
                }
                self.status = ThreadStatus::Idle;
                if self.turn_outcome != TurnOutcome::Complete {
                    self.follow_ups.paused = true;
                }
                self.state.updated_at = now_ms();
                self.insert_deferred_steers(pending);
                if self.restart_pending {
                    self.restore_pending_steers();
                    self.restart(cx);
                }
                cx.emit(ThreadEvent::StateChanged);
                cx.emit(ThreadEvent::Finished);
                self.dispatch_next_follow_up(cx);
                self.changed(cx);
            }
            EngineEvent::CommandsChanged(commands) => {
                if let Some(info) = &mut self.info {
                    info.commands = commands;
                    self.changed(cx);
                }
            }
            EngineEvent::ModelSelected {
                requested,
                info,
                error,
            } => {
                if self.pending_model.as_ref() == Some(&requested) {
                    self.pending_model = None;
                }
                self.receive_model(info);
                if let Some(error) = error {
                    self.transcript.notice(error, NoticeKind::Error);
                }
                cx.emit(ThreadEvent::StateChanged);
                self.changed(cx);
            }
            EngineEvent::ThinkingChanged(info) => {
                self.state.thinking = Some(info.thinking);
                self.receive_model(info);
                cx.emit(ThreadEvent::StateChanged);
                self.changed(cx);
            }
            EngineEvent::ModelChanged(info) => {
                self.receive_model(info);
                cx.emit(ThreadEvent::StateChanged);
                self.changed(cx);
            }
            EngineEvent::Failed(error) => {
                self.editing_history = false;
                self.transcript.settle();
                self.turn_outcome = TurnOutcome::Failed;
                self.set_error(error.clone());
                self.status = ThreadStatus::Failed(error);
                self.follow_ups.paused = true;
                self.restore_pending_steers();
                if !self.dispatching.is_empty() {
                    self.unsent.append(&mut self.dispatching);
                    cx.emit(ThreadEvent::SendFailed);
                }
                self.prompt_waiting = false;
                self.turn_started = None;
                self.steering_turn = None;
                if let Some(session) = self.session.take() {
                    self.closing_session = Some(session.shut_down());
                }
                self.changed(cx);
            }
        }
    }
}

/// A short title from the first line of a prompt.
fn title_from(prompt: &str) -> String {
    let line = prompt.lines().next().unwrap_or_default().trim();
    let mut title: String = line.chars().take(TITLE_LENGTH).collect();
    if line.chars().count() > TITLE_LENGTH {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;

    #[test]
    fn changing_permissions_closes_an_unwritten_session_without_restarting_it() {
        let app = gpui::TestAppContext::single();
        let directory = tempfile::tempdir().unwrap();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            engine::init(
                micro_session::SessionStore::new(directory.path().to_owned()),
                cx,
            );
            let thread = cx.new(|_| {
                let mut state = ThreadState::new("Previous draft", None);
                state.session_id = Some("unwritten".into());
                state.draft.text = "Keep this draft".into();
                Thread::new(directory.path().to_owned(), state)
            });
            thread.update(cx, |thread, cx| {
                let (session, mut commands) = SessionHandle::command_channel(&engine::handle(cx));
                thread.session = Some(session);
                thread.status = ThreadStatus::Starting;
                thread.set_access(Access::ReadOnly, cx);
                assert!(thread.restart_pending);
                thread.handle(
                    EngineEvent::Ready {
                        info: SessionInfo {
                            id: "unwritten".into(),
                            provider: "test".into(),
                            model_id: "writer".into(),
                            model_name: "Writer".into(),
                            context_window: 128_000,
                            thinking: ThinkingLevel::Off,
                            thinking_levels: vec![ThinkingLevel::Off],
                            sandbox: Access::AskForApproval.sandbox().into(),
                            commands: Vec::new(),
                        },
                        history: History::from_tree(&micro_session::Tree::new()),
                        saved: false,
                    },
                    cx,
                );
                assert_eq!(thread.status, ThreadStatus::Dormant);
                assert!(thread.session.is_none());
                assert!(thread.state.session_id.is_none());
                assert!(thread.transcript.entries.is_empty());
                assert!(!thread.restart_pending);
                assert!(thread.failure.is_none());
                assert_eq!(thread.state.draft.text, "Keep this draft");
                assert_eq!(thread.access(), Some(Access::ReadOnly));
                assert!(matches!(
                    commands.try_recv(),
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
                ));
            });
        });
    }

    #[test]
    fn retries_are_transient_and_accepted_failures_and_interruptions_do_not_finish_as_success() {
        let app = gpui::TestAppContext::single();
        app.update(|cx| {
            let thread = cx.new(|_| Thread::new(PathBuf::new(), ThreadState::new(UNTITLED, None)));
            thread.update(cx, |thread, cx| {
                thread.handle(EngineEvent::Agent(AgentEvent::AgentStart), cx);
                thread.handle(
                    EngineEvent::Agent(AgentEvent::Retry {
                        attempt: 1,
                        max_attempts: 3,
                        delay_ms: 100,
                        adjustment: None,
                    }),
                    cx,
                );
                assert!(thread.failure.is_none());
                assert_eq!(thread.transcript.retry.as_ref().unwrap().attempt, 1);
                let failed = Message::Assistant(micro_types::AssistantMessage {
                    content: Vec::new(),
                    provider: "test".into(),
                    model: "test".into(),
                    usage: Default::default(),
                    charged: None,
                    stop_reason: StopReason::Error,
                    error: Some("Transport failed".into()),
                    timestamp: 0,
                });
                thread.handle(
                    EngineEvent::Agent(AgentEvent::MessageEnd { message: failed }),
                    cx,
                );
                thread.handle(
                    EngineEvent::TurnFinished {
                        interrupted: false,
                        seconds: 1,
                        pending: vec![],
                    },
                    cx,
                );
                assert_eq!(thread.turn_outcome, TurnOutcome::Failed);
                assert_eq!(thread.status, ThreadStatus::Idle);
                assert_eq!(thread.failure.as_ref().unwrap().raw, "Transport failed");
                assert!(thread.unsent.is_empty());
                assert!(thread.transcript.retry.is_none());
                thread.handle(EngineEvent::Agent(AgentEvent::AgentStart), cx);
                thread.handle(
                    EngineEvent::TurnFinished {
                        interrupted: true,
                        seconds: 2,
                        pending: vec![],
                    },
                    cx,
                );
                assert_eq!(thread.turn_outcome, TurnOutcome::Interrupted);
                assert!(thread.failure.is_none());
                assert!(thread
                    .transcript
                    .entries
                    .iter()
                    .all(|entry| !matches!(entry, Entry::Worked { .. })));
                assert!(matches!(
                    thread.transcript.entries.last(),
                    Some(Entry::Interrupted { seconds: Some(2) })
                ));
            });
        });
    }

    #[test]
    fn changing_draft_effort_saves_the_first_request_without_starting_an_agent() {
        let app = gpui::TestAppContext::single();
        let directory = tempfile::tempdir().unwrap();
        app.update(|cx| {
            crate::settings::SettingsStore::init_at(directory.path().join("settings.json"), cx);
            let thread = cx
                .new(|_| Thread::new(PathBuf::from("/project"), ThreadState::new(UNTITLED, None)));
            thread.update(cx, |thread, cx| {
                thread.draft.model = Some(engine::DraftModel {
                    provider: "test".into(),
                    id: "writer".into(),
                    name: "Writer".into(),
                    levels: vec![ThinkingLevel::Off, ThinkingLevel::High],
                });
                thread.draft.default_thinking = Some(ThinkingLevel::Off);
                assert_eq!(thread.model_identity(), Some(("test", "writer")));
                assert_eq!(thread.model_label(), "Writer");
                thread.set_thinking(ThinkingLevel::High, cx);
                assert_eq!(thread.thinking_level(), ThinkingLevel::High);
                assert!(thread.session.is_none());
                let saved: ThreadState =
                    serde_json::from_slice(&serde_json::to_vec(&thread.state).unwrap()).unwrap();
                assert_eq!(
                    Thread::new(thread.project.clone(), saved)
                        .session_config(cx)
                        .thinking,
                    Some(ThinkingLevel::High)
                );
                thread.reset_thinking(ThinkingLevel::Off, cx);
                assert_eq!(thread.session_config(cx).thinking, None);
                assert_eq!(thread.thinking_level(), ThinkingLevel::Off);
            });
        });
    }

    #[test]
    fn choosing_a_catalog_model_resolves_its_effort_before_the_first_message() {
        let app = gpui::TestAppContext::single();
        let folder = tempfile::tempdir().unwrap();
        let catalog = micro_models::Catalog::bundled();
        let model = catalog
            .models()
            .iter()
            .find(|m| m.thinking_levels().len() > 2)
            .unwrap();
        let thread = app.update(|cx| {
            let thread =
                cx.new(|_| Thread::new(folder.path().to_owned(), ThreadState::new(UNTITLED, None)));
            thread.update(cx, |t, cx| {
                t.set_model(model.provider.clone(), model.id.clone(), cx);
                t.refresh_model_metadata(cx);
            });
            thread
        });
        app.run_until_parked();
        app.update(|cx| {
            let thread = thread.read(cx);
            assert_eq!(thread.model_label(), model.name);
            assert_eq!(thread.thinking_levels(), model.thinking_levels());
            assert!(thread.default_thinking().is_some());
            assert!(thread.session.is_none());
            assert!(thread.draft.metadata_request.is_none());
        });
    }

    #[test]
    fn a_pending_model_keeps_its_identity_through_an_older_acknowledgement() {
        let mut thread = Thread::new(PathBuf::new(), ThreadState::new(UNTITLED, None));
        let target = ("target".to_owned(), "model".to_owned());
        thread.state.model = Some(target.clone());
        thread.pending_model = Some(target);
        thread.draft.model = Some(engine::DraftModel {
            provider: "target".into(),
            id: "model".into(),
            name: "Chosen model".into(),
            levels: vec![ThinkingLevel::Low, ThinkingLevel::High],
        });
        thread.state.thinking = Some(ThinkingLevel::Max);
        thread.receive_model(SessionInfo {
            id: "s".into(),
            provider: "older".into(),
            model_id: "older".into(),
            model_name: "Earlier model".into(),
            context_window: 128,
            thinking: ThinkingLevel::Off,
            thinking_levels: vec![ThinkingLevel::Off],
            sandbox: String::new(),
            commands: vec![],
        });
        assert_eq!(thread.model_identity(), Some(("target", "model")));
        assert_eq!(thread.model_label(), "Chosen model");
        assert_eq!(thread.thinking_level(), ThinkingLevel::High);
        assert_eq!(thread.state.thinking, Some(ThinkingLevel::Max));
    }

    #[test]
    fn titles_come_from_the_first_line() {
        assert_eq!(title_from("Fix the build\nmore detail"), "Fix the build");
        let long = "x".repeat(80);
        assert_eq!(title_from(&long).chars().count(), TITLE_LENGTH + 1);
    }
}
