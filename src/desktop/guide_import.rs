use overexile::{build::guides, game::Game};
use serde_json::{json, Value};
use std::{sync::mpsc, thread};

/// Run public guide requests off the compositor thread. If the user changes
/// guides mid-request, only the most recently requested result is delivered.
#[derive(Default)]
pub(super) struct GuideImport {
    active: Option<(Game, String, mpsc::Receiver<Value>)>,
    next: Option<(Game, String, String)>,
}

impl GuideImport {
    pub(super) fn load(&mut self, game: Game, request: String, url: String) {
        if self.active.is_some() {
            self.next = Some((game, request, url));
            return;
        }
        let (send, receive) = mpsc::channel();
        self.active = Some((game, request, receive));
        let _ = thread::Builder::new()
            .name("guide-import".into())
            .spawn(move || {
                let response = match guides::load(game, &url) {
                    Ok(guide) => json!(guide),
                    Err(error) => json!({"error": error.to_string()}),
                };
                let _ = send.send(response);
            });
    }

    pub(super) fn poll(&mut self) -> Option<String> {
        let (game, request, receive) = self.active.as_ref()?;
        let mut result = match receive.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                json!({"error":"Could not load the guide. Try again."})
            }
        };
        result["request"] = json!(request);
        result["game"] = json!(game);
        self.active = None;
        if let Some((game, request, url)) = self.next.take() {
            self.load(game, request, url);
            return None;
        }
        let payload = response_payload(result);
        Some(format!(
            "if(location.origin==='https://app.solvedexile.com')window.__overexile?.receiveMobalytics({payload})"
        ))
    }
}

fn response_payload(mut result: Value) -> String {
    // The two exports contain base64. Quotes and backslashes in the JSON
    // payload take one additional byte when Qt wraps the script as a command.
    // Reserve 256 bytes for the fixed script, command envelope, and newline.
    let fits = |payload: &str| {
        payload.len()
            + payload
                .bytes()
                .filter(|b| matches!(b, b'"' | b'\\'))
                .count()
            <= 8 * 1024 * 1024 - 256
    };
    let mut payload = result.to_string();
    if !fits(&payload) {
        if let Some(object) = result.as_object_mut() {
            if object.remove("fullGuide").is_some() {
                object.insert(
                    "fullGuideError".into(),
                    "The full guide is too large to import. Choose an individual variant.".into(),
                );
                payload = result.to_string();
            }
        }
        if !fits(&payload) {
            return json!({"request":result["request"],"game":result["game"],"error":"This guide is too large to import."})
                .to_string();
        }
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_complete_and_individual_exports_fit_in_the_native_command() {
        let code = "A".repeat(2 * 1024 * 1024);
        let result = json!({"request":"1","variants":[{"name":"Act 1","code":code}],
            "fullGuide":{"name":"Campaign","code":code}});
        let payload = response_payload(result);
        assert!(payload.contains("fullGuide") && payload.contains("variants"));
        assert!(json!({"cmd":"script","script":format!("if(location.origin==='https://app.solvedexile.com')window.__overexile?.receiveMobalytics({payload})")})
            .to_string().len() < 8 * 1024 * 1024);
    }

    #[test]
    fn an_oversized_complete_export_leaves_individual_variants_available() {
        let result = json!({"request":"1","variants":[{"name":"Act 1","code":"A"}],
            "fullGuide":{"name":"Campaign","code":"A".repeat(8 * 1024 * 1024)}});
        let payload: Value = serde_json::from_str(&response_payload(result)).unwrap();
        assert!(payload.get("fullGuide").is_none());
        assert!(payload["fullGuideError"].is_string());
        assert_eq!(payload["variants"][0]["code"], "A");
    }
}
