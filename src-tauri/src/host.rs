
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use edgeterm_core::model::AuthPrompt;
use edgeterm_core::remote_edit::{RemoteEditEvent, RemoteEditSink};
use edgeterm_core::session::{EventSink, ProgressSink, TransferProgress};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter};

pub const EVENT_OUTPUT: &str = "session:output";
pub const EVENT_STATE: &str = "session:state";
pub const EVENT_AUTH_PROMPT: &str = "session:auth-prompt";

pub struct TauriHost {
    app: AppHandle,
}

impl TauriHost {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputEvent {
    id: String,
    data: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StateEvent {
    id: String,
    state: String,
    message: Option<String>,
}

impl EventSink for TauriHost {
    fn output(&self, id: &str, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.app.emit(
                EVENT_OUTPUT,
                OutputEvent {
                    id: id.into(),
                    data: B64.encode(bytes),
                },
            );
        }
    }

    fn state(&self, id: &str, state: &str, message: Option<String>) {
        let _ = self.app.emit(
            EVENT_STATE,
            StateEvent {
                id: id.into(),
                state: state.into(),
                message,
            },
        );
    }

    fn auth_prompt(&self, prompt: &AuthPrompt) -> bool {
        self.app.emit(EVENT_AUTH_PROMPT, prompt).is_ok()
    }
}

pub struct TauriProgress(Channel<TransferProgress>);

impl TauriProgress {
    pub fn new(channel: Channel<TransferProgress>) -> Self {
        Self(channel)
    }
}

impl ProgressSink for TauriProgress {
    fn send(&self, progress: TransferProgress) {
        let _ = self.0.send(progress);
    }
}

pub struct TauriRemote(pub AppHandle);

impl TauriRemote {
    pub fn new(app: AppHandle) -> Self {
        Self(app)
    }
}

impl RemoteEditSink for TauriRemote {
    fn remote_edit_event(&self, event: RemoteEditEvent) {
        let _ = self
            .0
            .emit(edgeterm_core::remote_edit::EVENT_REMOTE_EDIT, event);
    }
}
