use std::sync::Arc;
use std::time::Duration;

use edgeterm_core::model::{OpenSessionOutcome, SessionKind, SessionProfile};
use edgeterm_core::session::{EventSink, TransferProgress};

struct Events {
    output: crossbeam_channel::Sender<Vec<u8>>,
}

impl EventSink for Events {
    fn output(&self, _id: &str, bytes: &[u8]) {
        let _ = self.output.send(bytes.to_vec());
    }

    fn state(&self, _id: &str, _state: &str, _message: Option<String>) {}

    fn auth_prompt(&self, _prompt: &edgeterm_core::model::AuthPrompt) -> bool {
        false
    }
}

struct NoRemote;

impl edgeterm_core::remote_edit::RemoteEditSink for NoRemote {
    fn remote_edit_event(&self, _event: edgeterm_core::remote_edit::RemoteEditEvent) {}
}

#[test]
fn local_shell_opens_writes_and_closes_through_app_service() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (tx, rx) = crossbeam_channel::unbounded();
        let service = Arc::new(edgeterm_core::AppService::new(
            Arc::new(Events { output: tx }),
            Arc::new(NoRemote),
        ));
        let profile = SessionProfile {
            name: "gui-test-shell".into(),
            kind: SessionKind::Local,
            shell: Some(if cfg!(windows) {
                "cmd.exe".into()
            } else {
                "/bin/sh".into()
            }),
            ..Default::default()
        };
        let outcome = service
            .open_session(profile, "gui-local-test".into(), None, 100, 30)
            .await
            .expect("open local shell");
        assert!(matches!(outcome, OpenSessionOutcome::Connected { .. }));
        service.resize("gui-local-test", 100, 30).expect("resize");
        let marker = "EDGETERM_GUI_OK_42";
        let command = if cfg!(windows) {
            format!("echo {marker}\r")
        } else {
            format!("echo {marker}\n")
        };
        service
            .write_text("gui-local-test", &command)
            .expect("write");

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut output = Vec::new();
        while std::time::Instant::now() < deadline {
            if let Ok(bytes) = rx.recv_timeout(Duration::from_millis(100)) {
                output.extend(bytes);
                if String::from_utf8_lossy(&output).contains(marker) {
                    break;
                }
            }
        }
        let text = String::from_utf8_lossy(&output);
        assert!(text.contains(marker), "shell did not echo marker: {text:?}");
        service
            .close_session("gui-local-test", true)
            .expect("close");
    });
}

#[test]
fn closing_before_registration_discards_the_late_local_session() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (tx, _rx) = crossbeam_channel::unbounded();
        let service = Arc::new(edgeterm_core::AppService::new(
            Arc::new(Events { output: tx }),
            Arc::new(NoRemote),
        ));
        let profile = SessionProfile {
            name: "gui-close-race".into(),
            kind: SessionKind::Local,
            shell: Some(if cfg!(windows) {
                "cmd.exe".into()
            } else {
                "/bin/sh".into()
            }),
            ..Default::default()
        };
        let opening = {
            let service = service.clone();
            tokio::spawn(async move {
                service
                    .open_session(profile, "gui-close-race".into(), None, 80, 24)
                    .await
            })
        };
        service
            .close_session("gui-close-race", true)
            .expect("close while opening");
        let result = opening.await.expect("open task");
        assert!(result.is_err(), "late connection must be discarded");
        assert!(service.sessions.list().is_empty());
    });
}

#[allow(dead_code)]
fn assert_progress_is_send_sync(sink: Arc<dyn edgeterm_core::session::ProgressSink>) {
    sink.send(TransferProgress {
        transferred: 0,
        total: 0,
    });
}
