use overexile::build::mobalytics;
use serde_json::{json, Value};
use std::{sync::mpsc, thread};

/// Run public guide requests off the compositor thread. If the user changes
/// guides mid-request, only the most recently requested result is delivered.
#[derive(Default)]
pub(super) struct GuideImport {
    active: Option<(String, mpsc::Receiver<Value>)>,
    next: Option<(String, String)>,
}

impl GuideImport {
    pub(super) fn load(&mut self, request: String, url: String) {
        if self.active.is_some() {
            self.next = Some((request, url));
            return;
        }
        let (send, receive) = mpsc::channel();
        self.active = Some((request, receive));
        let _ = thread::Builder::new()
            .name("mobalytics-import".into())
            .spawn(move || {
                let response = match mobalytics::load(&url) {
                    Ok(guide) => json!(guide),
                    Err(error) => json!({"error": error.to_string()}),
                };
                let _ = send.send(response);
            });
    }

    pub(super) fn poll(&mut self) -> Option<String> {
        let (request, receive) = self.active.as_ref()?;
        let mut result = match receive.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                json!({"error":"Could not load the guide. Try again."})
            }
        };
        result["request"] = json!(request);
        self.active = None;
        if let Some((request, url)) = self.next.take() {
            self.load(request, url);
            return None;
        }
        // Leave room for JSON escaping inside the Qt helper's 8 MiB command.
        let mut payload = result.to_string();
        if payload.len() > 3 * 1024 * 1024 {
            payload =
                json!({"request":result["request"],"error":"This guide is too large to import."})
                    .to_string();
        }
        Some(format!(
            "if(location.origin==='https://app.solvedexile.com')window.__overexile?.receiveMobalytics({payload})"
        ))
    }
}
