use micro_session::Session;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Handle that flushes queued session persistence records without owning the writer task.
#[derive(Clone)]
pub struct PersistenceFlusher {
    flush: tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
}

impl PersistenceFlusher {
    /// Wait until the writer has applied all records accepted before this call.
    pub async fn flush(&self) {
        let (ready, waiting) = tokio::sync::oneshot::channel();
        if self.flush.send(ready).is_ok() {
            let _ = waiting.await;
        }
    }
}

/// Drain what the run produced into the session log as it happens, so a crash leaves everything
/// that was already said on disk.
pub struct Persistence {
    task: tokio::task::JoinHandle<()>,
    stop: tokio::sync::oneshot::Sender<()>,
    flush: tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
}

impl Persistence {
    /// Obtain a cloneable handle that can flush queued records before a session swap.
    pub fn flusher(&self) -> PersistenceFlusher {
        PersistenceFlusher {
            flush: self.flush.clone(),
        }
    }

    /// Wait until the writer has applied all records accepted before this call.
    pub async fn flush(&self) {
        let (ready, waiting) = tokio::sync::oneshot::channel();
        if self.flush.send(ready).is_ok() {
            let _ = waiting.await;
        }
    }

    /// Finish writing the records already accepted for this run without waiting for every
    /// background holder of a recorder sender to be dropped.
    pub async fn finish(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

pub fn persist(
    session: Arc<Mutex<Session>>,
    mut recorder: tokio::sync::mpsc::UnboundedReceiver<micro_agent::Record>,
) -> Persistence {
    let (stop, mut stopping) = tokio::sync::oneshot::channel();
    let (flush, mut flushing) =
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<()>>();
    let task = tokio::spawn(async move {
        loop {
            let record = tokio::select! {
                record = recorder.recv() => record,
                Some(ready) = flushing.recv() => {
                    while let Ok(record) = recorder.try_recv() {
                        write_record(&session, record).await;
                    }
                    let _ = ready.send(());
                    continue;
                }
                _ = &mut stopping => {
                    while let Ok(record) = recorder.try_recv() {
                        write_record(&session, record).await;
                    }
                    return;
                }
            };
            let Some(record) = record else {
                return;
            };
            write_record(&session, record).await;
        }
    });
    Persistence { task, stop, flush }
}

pub(super) async fn write_record(session: &Arc<Mutex<Session>>, record: micro_agent::Record) {
    if let Err(error) = append_record(session, record).await {
        eprintln!("warning: cannot write to the session log: {error}");
    }
}

pub(super) async fn append_record(
    session: &Arc<Mutex<Session>>,
    record: micro_agent::Record,
) -> micro_session::Result<()> {
    match &record {
        micro_agent::Record::Message(message) => session.lock().await.append(message).await,
        micro_agent::Record::Custom { kind, data } => {
            session.lock().await.append_custom(kind, data.clone()).await
        }

        micro_agent::Record::Compacted {
            summary,
            kept,
            cost,
        } => {
            session
                .lock()
                .await
                .compacted(summary, *kept, cost.clone())
                .await
        }

        micro_agent::Record::Event { event, blobs } => {
            let mut held = session.lock().await;
            let mut written = Ok(());
            for (_, content) in blobs {
                written = written.and(held.store_blob(content).await.map(|_| ()));
            }
            written.and(held.append_event(event.clone()).await.map(|_| ()))
        }
    }
}
