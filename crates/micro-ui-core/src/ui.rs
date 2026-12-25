//! UI-neutral request/response channels between runtime/extensions and any frontend.

use serde::Deserialize;
use serde::Serialize;
use serde_json::json;
use serde_json::Value;
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

/// An extension host must answer input callbacks promptly so a stalled host cannot freeze the UI.
const HOST_ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionSpec {
    pub id: String,
    pub question: String,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: Option<String>,
}

/// A structured answer to a [`QuestionSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionAnswer {
    pub id: String,
    pub values: Vec<String>,
    #[serde(default)]
    pub cancelled: bool,
}

/// What is being asked of the interface, and where the answer goes.
#[derive(Debug)]
pub struct UiRequest {
    pub method: String,
    pub title: String,
    pub detail: Option<String>,
    pub options: Vec<String>,
    pub extension: Option<String>,
    pub questions: Vec<QuestionSpec>,
    answer: Option<oneshot::Sender<Value>>,
}

impl UiRequest {
    /// Deliver the UI's answer.
    pub fn answer(&mut self, value: Value) {
        if let Some(sender) = self.answer.take() {
            let _ = sender.send(value);
        }
    }

    pub fn is_pending(&self) -> bool {
        self.answer
            .as_ref()
            .is_some_and(|sender| !sender.is_closed())
    }

    pub fn cancel(&mut self) {
        self.answer(json!({ "cancelled": true }));
    }

    #[doc(hidden)]
    pub fn for_test(
        method: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
        options: Vec<String>,
    ) -> (UiRequest, oneshot::Receiver<Value>) {
        UiRequest::for_test_from(None, method, title, detail, options)
    }

    #[doc(hidden)]
    pub fn for_test_from(
        extension: Option<String>,
        method: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
        options: Vec<String>,
    ) -> (UiRequest, oneshot::Receiver<Value>) {
        let (sender, receiver) = oneshot::channel();
        (
            UiRequest {
                method: method.into(),
                title: title.into(),
                detail,
                options,
                extension,
                questions: Vec::new(),
                answer: Some(sender),
            },
            receiver,
        )
    }
}

impl Drop for UiRequest {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// The end that asks the UI.
#[derive(Debug, Clone)]
pub struct UiAsker(UnboundedSender<UiRequest>);

impl UiAsker {
    pub async fn ask(
        &self,
        method: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
        options: Vec<String>,
    ) -> Value {
        self.ask_from(None, method, title, detail, options).await
    }

    pub async fn ask_from(
        &self,
        extension: Option<String>,
        method: impl Into<String>,
        title: impl Into<String>,
        detail: Option<String>,
        options: Vec<String>,
    ) -> Value {
        self.send(UiRequest {
            method: method.into(),
            title: title.into(),
            detail,
            options,
            extension,
            questions: Vec::new(),
            answer: None,
        })
        .await
    }

    pub async fn ask_questions(&self, questions: Vec<QuestionSpec>) -> Value {
        self.send(UiRequest {
            method: "ask_user".into(),
            title: "Questions".into(),
            detail: None,
            options: Vec::new(),
            extension: None,
            questions,
            answer: None,
        })
        .await
    }

    async fn send(&self, mut request: UiRequest) -> Value {
        let (sender, receiver) = oneshot::channel();
        request.answer = Some(sender);
        if self.0.send(request).is_err() {
            return json!({ "cancelled": true });
        }
        receiver
            .await
            .unwrap_or_else(|_| json!({ "cancelled": true }))
    }
}

/// The end that receives and answers UI requests.
#[derive(Debug)]
pub struct UiRequests(UnboundedReceiver<UiRequest>);

impl UiRequests {
    pub async fn recv(&mut self) -> Option<UiRequest> {
        self.0.recv().await
    }

    pub fn try_recv(&mut self) -> Option<UiRequest> {
        self.0.try_recv().ok()
    }
}

pub fn ui_channel() -> (UiAsker, UiRequests) {
    let (sender, receiver) = unbounded_channel();
    (UiAsker(sender), UiRequests(receiver))
}

#[derive(Debug)]
pub struct TerminalInputAsk {
    pub data: String,
    answer: Option<oneshot::Sender<Value>>,
}

impl TerminalInputAsk {
    pub fn answer(&mut self, value: Value) {
        if let Some(sender) = self.answer.take() {
            let _ = sender.send(value);
        }
    }
}

impl Drop for TerminalInputAsk {
    fn drop(&mut self) {
        if let Some(sender) = self.answer.take() {
            let _ = sender.send(json!({}));
        }
    }
}

#[derive(Debug, Clone)]
pub struct TerminalInputAsker(UnboundedSender<TerminalInputAsk>);

impl TerminalInputAsker {
    pub async fn ask(&self, data: String) -> Value {
        let (sender, receiver) = oneshot::channel();
        let ask = TerminalInputAsk {
            data,
            answer: Some(sender),
        };
        if self.0.send(ask).is_err() {
            return json!({});
        }
        tokio::time::timeout(HOST_ASK_TIMEOUT, receiver)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(|| json!({}))
    }
}

#[derive(Debug)]
pub struct TerminalInputAsks(UnboundedReceiver<TerminalInputAsk>);

impl TerminalInputAsks {
    pub async fn recv(&mut self) -> Option<TerminalInputAsk> {
        self.0.recv().await
    }
}

pub fn terminal_input_channel() -> (TerminalInputAsker, TerminalInputAsks) {
    let (sender, receiver) = unbounded_channel();
    (TerminalInputAsker(sender), TerminalInputAsks(receiver))
}

#[derive(Debug)]
pub struct HostAsk {
    pub event: String,
    pub payload: Value,
    answer: Option<oneshot::Sender<Value>>,
}

impl HostAsk {
    pub fn answer(&mut self, value: Value) {
        if let Some(sender) = self.answer.take() {
            let _ = sender.send(value);
        }
    }
}

impl Drop for HostAsk {
    fn drop(&mut self) {
        self.answer(json!({}));
    }
}

#[derive(Debug, Clone)]
pub struct HostAsker(UnboundedSender<HostAsk>);

impl HostAsker {
    pub async fn ask(&self, event: impl Into<String>, payload: Value) -> Value {
        let (sender, receiver) = oneshot::channel();
        let ask = HostAsk {
            event: event.into(),
            payload,
            answer: Some(sender),
        };
        if self.0.send(ask).is_err() {
            return json!({});
        }
        tokio::time::timeout(HOST_ASK_TIMEOUT, receiver)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(|| json!({}))
    }
}

#[derive(Debug)]
pub struct HostAsks(UnboundedReceiver<HostAsk>);

impl HostAsks {
    pub async fn recv(&mut self) -> Option<HostAsk> {
        self.0.recv().await
    }
}

pub fn host_ask_channel() -> (HostAsker, HostAsks) {
    let (sender, receiver) = unbounded_channel();
    (HostAsker(sender), HostAsks(receiver))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ui_channel_delivers_answers_and_cancels_on_drop() {
        let (asker, mut requests) = ui_channel();
        let asking = tokio::spawn(async move {
            asker
                .ask("select", "Pick", None, vec!["a".into(), "b".into()])
                .await
        });
        let mut req = requests.recv().await.unwrap();
        req.answer(json!({ "value": "a" }));
        assert_eq!(asking.await.unwrap()["value"], "a");

        let (asker2, mut requests2) = ui_channel();
        let dropped = tokio::spawn(async move { asker2.ask("confirm", "?", None, vec![]).await });
        drop(requests2.recv().await.unwrap());
        assert_eq!(dropped.await.unwrap()["cancelled"], true);
    }
}
