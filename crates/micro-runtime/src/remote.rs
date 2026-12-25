//! Handing this session to a phone.

pub(crate) mod events;

use micro_remote::AvailableModel;
use micro_remote::Bridge;
use micro_remote::MachinePayload;
use micro_remote::Pairing;
use micro_remote::PushKind;
use micro_remote::PushPayload;
use micro_remote::RelayClient;
use micro_remote::RelayConfig;
use micro_remote::RelayEvent;
use micro_remote::Session as RemoteSessionAccess;
use micro_remote::SessionState;
use micro_remote::SlashCommand;
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::Mutex;

/// Something the phone asked the interface to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromPhone {
    /// Text to submit, exactly as though it had been typed here.
    Submit(String),
    /// Text to put in front of whatever is running.
    Steer(String),
    /// Text to run once whatever is running has finished.
    FollowUp(String),
    /// Stop the turn in flight.
    Abort,
}

/// Something the interface tells whoever is holding the phone's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToPhone {
    /// Whether a turn is running.
    Running(bool),
}

/// Both halves of the phone seam.
pub struct Remote {
    pub incoming: UnboundedReceiver<FromPhone>,
    /// What the interface has to say back.
    pub outgoing: UnboundedSender<ToPhone>,
}

impl Remote {
    /// Says whether a turn is running, when that has changed.
    pub fn report_running(&self, running: bool) {
        let _ = self.outgoing.send(ToPhone::Running(running));
    }
}

/// Where the run is copied to while a phone is watching, filled in by `/remote`.
pub type Mirror = Arc<Mutex<Option<UnboundedSender<Value>>>>;

/// The relay a pairing is made against when nothing names another.
const DEFAULT_RELAY: &str = "https://parley-relay.up.railway.app";

/// The variable that names a relay of one's own.
const RELAY_ENV: &str = "MICRO_REMOTE_RELAY_URL";

/// The commands a phone is offered.
const PHONE_COMMANDS: &[&str] = &[
    "compact", "name", "clear", "new", "cwd", "session", "skills", "thinking", "help",
];

/// What the phone is told about the session, kept current by whoever changes it.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub model: String,
    pub provider: String,
    pub thinking: String,
    pub session_name: String,
    pub cwd: String,
}

impl Snapshot {
    /// Take in what the agent was set to.
    pub fn select(&mut self, change: &micro_agent::SelectionChange) {
        let level = match change {
            micro_agent::SelectionChange::Model { model, .. } => {
                self.model = format!("{}/{}", model.provider, model.id);
                self.provider = model.provider.clone();
                model.thinking
            }
            micro_agent::SelectionChange::Thinking { level } => *level,
        };
        self.thinking = level.as_str().to_string();
    }
}

/// Keep what a paired phone is told about the model and reasoning level in step with the agent, for
/// as long as the agent can be set, and pass each change on to `onward`.
pub async fn follow_selection(
    mut changes: UnboundedReceiver<micro_agent::SelectionChange>,
    snapshot: Arc<Mutex<Snapshot>>,
    onward: UnboundedSender<micro_agent::SelectionChange>,
) {
    while let Some(change) = changes.recv().await {
        snapshot.lock().await.select(&change);
        let _ = onward.send(change);
    }
}

pub struct Seam {
    /// What to tell the interface to do.
    pub to_interface: UnboundedSender<FromPhone>,
    /// Whether a turn is running, kept current by the interface.
    pub running: Arc<AtomicBool>,
}

impl Seam {
    /// Builds the seam, and the half the interface keeps.
    pub fn build() -> (Seam, Remote) {
        let (to_interface, incoming) = tokio::sync::mpsc::unbounded_channel();
        let (outgoing, from_interface) = tokio::sync::mpsc::unbounded_channel();
        let running = Arc::new(AtomicBool::new(false));

        tokio::spawn(watch_running(from_interface, Arc::clone(&running)));

        (
            Seam {
                to_interface,
                running,
            },
            Remote { incoming, outgoing },
        )
    }
}

async fn watch_running(mut from_interface: UnboundedReceiver<ToPhone>, running: Arc<AtomicBool>) {
    while let Some(ToPhone::Running(is_running)) = from_interface.recv().await {
        running.store(is_running, Ordering::Relaxed);
    }
}

/// Whether this machine has a phone bonded to it yet.
pub fn is_paired(micro_dir: &std::path::Path) -> bool {
    micro_remote::load_pairing(&micro_remote::path_in(micro_dir)).is_some()
}

/// Bonds a phone to this machine, and says what to read out.
pub fn pair(micro_dir: &std::path::Path) -> Result<Vec<String>, String> {
    let relay = std::env::var(RELAY_ENV).unwrap_or_else(|_| DEFAULT_RELAY.to_string());
    pair_with_relay(micro_dir, &relay)
}

fn pair_with_relay(micro_dir: &std::path::Path, relay: &str) -> Result<Vec<String>, String> {
    let path = micro_remote::path_in(micro_dir);
    let pairing = micro_remote::create_pairing(&path, relay).map_err(|error| error.to_string())?;
    pairing_instructions(&pairing)
}

/// The instructions shown while a phone scans a locally generated pairing secret.
fn pairing_instructions(pairing: &Pairing) -> Result<Vec<String>, String> {
    let mut qr = micro_remote::qr_lines(&pairing.uri());
    if qr.is_empty() {
        return Err("could not encode the pairing QR code".to_string());
    }

    let mut lines = vec![
        "Scan this QR code with Parley:".to_string(),
        String::new(),
        "The QR code contains the pairing secret. Do not share it.".to_string(),
        String::new(),
    ];
    lines.append(&mut qr);
    lines.push(String::new());
    lines.push("After scanning it, run /remote to put this session on the phone.".into());
    Ok(lines)
}

/// Everything the bridge is allowed to ask about the session.
struct PhoneView {
    to_interface: UnboundedSender<FromPhone>,
    running: Arc<AtomicBool>,
    snapshot: Arc<Mutex<Snapshot>>,
    session: Arc<Mutex<micro_session::Session>>,
    models: Vec<AvailableModel>,
}

impl RemoteSessionAccess for PhoneView {
    fn submit(&mut self, text: &str, delivery: micro_remote::Delivery) -> Result<(), String> {
        let asked = match delivery {
            micro_remote::Delivery::Prompt => FromPhone::Submit(text.to_string()),
            micro_remote::Delivery::Steer => FromPhone::Steer(text.to_string()),
            micro_remote::Delivery::FollowUp => FromPhone::FollowUp(text.to_string()),
        };
        self.to_interface
            .send(asked)
            .map_err(|_| "this session has closed".to_string())
    }

    fn abort(&mut self) {
        let _ = self.to_interface.send(FromPhone::Abort);
    }

    fn is_idle(&self) -> bool {
        !self.running.load(Ordering::Relaxed)
    }

    /// The branch as the phone rebuilds a transcript from it.
    fn entries(&self) -> Vec<Value> {
        let Ok(session) = self.session.try_lock() else {
            return Vec::new();
        };
        session
            .branch()
            .iter()
            .enumerate()
            .map(|(index, message)| {
                serde_json::json!({
                    "type": "message",
                    "id": format!("entry-{index}"),
                    "message": events::message_json(message),
                })
            })
            .collect()
    }

    fn state(&self) -> SessionState {
        let snapshot = match self.snapshot.try_lock() {
            Ok(snapshot) => snapshot.clone(),
            Err(_) => Snapshot::default(),
        };
        SessionState {
            model: snapshot.model,
            provider: snapshot.provider,
            thinking_level: snapshot.thinking,
            session_name: snapshot.session_name,
            cwd: snapshot.cwd,
            is_streaming: !self.is_idle(),
        }
    }

    fn available_models(&self) -> Vec<AvailableModel> {
        self.models.clone()
    }

    fn commands(&self) -> Vec<SlashCommand> {
        micro_commands::commands()
            .iter()
            .filter(|command| PHONE_COMMANDS.contains(&command.name))
            .map(|command| SlashCommand {
                name: command.name.to_string(),
                description: command.description.to_string(),
            })
            .collect()
    }

    fn set_model(&mut self, model_id: &str) -> Result<(), String> {
        self.submit(
            &format!("/model {model_id}"),
            micro_remote::Delivery::Prompt,
        )
    }

    fn set_thinking_level(&mut self, level: &str) -> Result<(), String> {
        self.submit(
            &format!("/thinking {level}"),
            micro_remote::Delivery::Prompt,
        )
    }
}

/// Hands this session to a phone.
pub async fn start(
    seam: &Seam,
    mirror: &Mirror,
    session: Arc<Mutex<micro_session::Session>>,
    snapshot: Arc<Mutex<Snapshot>>,
    session_id: String,
    models: Vec<AvailableModel>,
    micro_dir: &std::path::Path,
) -> Result<(), String> {
    let path = micro_remote::path_in(micro_dir);
    let pairing: Pairing =
        micro_remote::load_pairing(&path).ok_or("no phone is paired with this machine")?;
    let secret = pairing
        .secret()
        .ok_or_else(|| format!("the pairing at {} is unreadable", path.display()))?;

    let config = RelayConfig {
        relay_url: pairing.relay_url.clone(),
        pairing_id: pairing.pairing_id.clone(),
        secret: secret.clone(),
        session_id: session_id.clone(),
    };
    let push_key =
        micro_remote::derive_key(&secret, &pairing.pairing_id, micro_remote::Direction::Push);

    micro_remote::register(&config).await?;
    let (events, incoming) = tokio::sync::mpsc::unbounded_channel();
    let client = Arc::new(RelayClient::start(config, events)?);

    let (mirrored, mirrored_rx) = tokio::sync::mpsc::unbounded_channel();
    *mirror.lock().await = Some(mirrored);

    let view = PhoneView {
        to_interface: seam.to_interface.clone(),
        running: Arc::clone(&seam.running),
        snapshot: Arc::clone(&snapshot),
        session,
        models,
    };

    tokio::spawn(serve(
        client,
        incoming,
        mirrored_rx,
        view,
        Bridge::new(session_id.clone()),
        session_id,
        pairing,
        push_key,
        snapshot,
    ));

    Ok(())
}

/// Everything the phone says and everything it is told, for as long as the session lasts.
#[allow(clippy::too_many_arguments)]
async fn serve(
    client: Arc<RelayClient>,
    mut incoming: UnboundedReceiver<RelayEvent>,
    mut mirrored: UnboundedReceiver<Value>,
    mut view: PhoneView,
    bridge: Bridge,
    session_id: String,
    pairing: Pairing,
    push_key: [u8; 32],
    snapshot: Arc<Mutex<Snapshot>>,
) {
    let offer = |name: String, cwd: String| MachinePayload::SessionOffer {
        session_id: session_id.clone(),
        session_name: name,
        cwd,
        machine_name: pairing.machine_name.clone(),
    };

    let announce = || {
        let snapshot = snapshot
            .try_lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        let name = match snapshot.session_name.is_empty() {
            true => session_id.clone(),
            false => snapshot.session_name.clone(),
        };
        offer(name, snapshot.cwd.clone())
    };

    loop {
        tokio::select! {
            event = incoming.recv() => {
                let Some(event) = event else { return };
                match event {
                    RelayEvent::State(micro_remote::ConnectionState::Connected) => {
                        client.send(announce());
                    }
                    RelayEvent::Peer { connected: true } => {
                        client.send(announce());
                    }
                    RelayEvent::Peer { connected: false } => {}
                    RelayEvent::State(_) => {}
                    RelayEvent::Payload(payload) => {
                        client.send(bridge.handle(&mut view, payload));
                    }
                }
            }
            event = mirrored.recv() => {
                let Some(event) = event else { return };
                let settled = event.get("type").and_then(Value::as_str) == Some("agent_settled");
                client.send(bridge.mirror(event));


                if settled {
                    let snapshot = snapshot.lock().await.clone();
                    let payload = PushPayload {
                        kind: PushKind::Settled,
                        session_id: session_id.clone(),
                        session_name: match snapshot.session_name.is_empty() {
                            true => session_id.clone(),
                            false => snapshot.session_name,
                        },
                        machine_name: pairing.machine_name.clone(),
                    };

                    let _ = client.push_trigger(&push_key, &payload, Some(&session_id)).await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("micro-remote-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Nothing is paired until someone pairs something.
    #[test]
    fn a_machine_starts_with_no_phone_bonded_to_it() {
        assert!(!is_paired(&scratch("unpaired")));
    }

    #[tokio::test]
    async fn the_seam_delivers_phone_actions_and_tracks_when_a_turn_stops() {
        let (seam, mut remote) = Seam::build();
        seam.to_interface
            .send(FromPhone::Submit("hello".to_string()))
            .expect("the interface is listening");
        assert_eq!(
            timeout(Duration::from_secs(1), remote.incoming.recv())
                .await
                .expect("the action arrived"),
            Some(FromPhone::Submit("hello".to_string()))
        );

        remote.report_running(true);
        timeout(Duration::from_secs(1), async {
            while !seam.running.load(Ordering::Relaxed) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the running state arrived");
        remote.report_running(false);
        timeout(Duration::from_secs(1), async {
            while seam.running.load(Ordering::Relaxed) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the stopped state arrived");
    }

    #[tokio::test]
    async fn the_phone_is_told_the_model_and_level_the_agent_was_set_to() {
        let (changed, changes) = tokio::sync::mpsc::unbounded_channel();
        let (onward, mut passed_on) = tokio::sync::mpsc::unbounded_channel();
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let switched = micro_agent::SelectionChange::Model {
            model: micro_types::Model::anthropic("claude-opus-5")
                .with_thinking(micro_types::ThinkingLevel::High),
            name: "Claude Opus 5".into(),
            context_window: 200_000,
            source: micro_agent::ModelSource::Set,
        };
        let lowered = micro_agent::SelectionChange::Thinking {
            level: micro_types::ThinkingLevel::Low,
        };
        changed.send(switched.clone()).unwrap();
        changed.send(lowered.clone()).unwrap();
        drop(changed);

        follow_selection(changes, Arc::clone(&snapshot), onward).await;

        let phone = snapshot.lock().await.clone();
        assert_eq!(phone.model, "anthropic/claude-opus-5");
        assert_eq!(phone.provider, "anthropic");
        assert_eq!(phone.thinking, "low");
        assert_eq!(passed_on.recv().await, Some(switched));
        assert_eq!(passed_on.recv().await, Some(lowered));
        assert_eq!(passed_on.recv().await, None);
    }

    #[test]
    fn pairing_instructions_include_the_secret_qr_and_explain_how_to_finish() {
        let dir = scratch("pairing-instructions");
        let pairing =
            micro_remote::create_pairing(&micro_remote::path_in(&dir), "https://relay.example")
                .expect("the pairing is stored");
        let lines = pairing_instructions(&pairing).expect("the pairing fits in a QR code");

        assert!(lines.iter().any(|line| line.contains("pairing secret")));
        assert!(lines.iter().any(|line| line.contains('█')));
        assert!(lines.iter().any(|line| line.contains("run /remote")));
    }

    #[test]
    fn pairing_writes_the_secret_locally_without_contacting_the_relay() {
        let dir = scratch("pairing-local");
        let lines = pair_with_relay(&dir, "https://relay.example").expect("pairing succeeds");
        let pairing = micro_remote::load_pairing(&micro_remote::path_in(&dir))
            .expect("the pairing was stored");

        assert_eq!(pairing.relay_url, "https://relay.example");
        assert_eq!(pairing.secret().expect("the secret decodes").len(), 32);
        assert!(lines.iter().any(|line| line.contains('█')));
    }
}
