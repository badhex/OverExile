use overexile::{
    build::guides::{self, Guide, TrackingRequest, Variant},
    game::Game,
};
use serde_json::{json, Value};
use std::{sync::mpsc, thread};

fn guide_result(
    game: Game,
    url: &str,
    guide: Guide,
    tracking: Option<&TrackingRequest>,
) -> anyhow::Result<Value> {
    if let Some(tracking) = tracking {
        let (target, export) = tracking.target.resolve(&guide)?;
        let mut response = json!({"title": guide.title, "target": target});
        if tracking.include_code {
            let (revision, code, summary) = export.export_with_summary(game, &guide.title, url)?;
            response["revision"] = revision.into();
            response["code"] = code.into();
            response["summary"] = summary;
        } else {
            let (revision, summary) = export.revision_summary(game, &guide.title)?;
            response["revision"] = revision.into();
            response["summary"] = summary;
        }
        return Ok(response);
    }
    let annotate = |variant: &Variant| -> anyhow::Result<Value> {
        let (revision, code, summary) = variant.export_with_summary(game, &guide.title, url)?;
        let mut value =
            json!({"name":variant.name, "revision":revision, "code":code, "summary":summary});
        if let Some(id) = &variant.id {
            value["id"] = json!(id);
        }
        Ok(value)
    };
    let mut response = json!({"title":guide.title,"selected":0});
    let mut full_error = guide.full_guide_error.as_deref().map(str::to_owned);
    if let Some(full) = &guide.full_guide {
        match annotate(full) {
            Ok(value) => response["fullGuide"] = value,
            Err(error) => full_error = Some(error.to_string()),
        }
    }
    if let Some(error) = full_error {
        response["fullGuideError"] = error.into();
    }
    let mut variants = Vec::new();
    let mut variant_error = None;
    for (i, variant) in guide.variants.iter().enumerate() {
        match annotate(variant) {
            Ok(value) => {
                if i == guide.selected {
                    response["selected"] = variants.len().into();
                }
                variants.push(value);
            }
            Err(error) => variant_error = Some(error),
        }
    }
    if variants.is_empty() && response.get("fullGuide").is_none() {
        return Err(variant_error.unwrap_or_else(|| {
            anyhow::anyhow!("The source did not provide an importable build.")
        }));
    }
    response["variants"] = variants.into();
    Ok(response)
}

struct Request {
    game: Game,
    id: String,
    url: String,
    tracking: Option<TrackingRequest>,
}

#[derive(Default)]
struct Loader {
    active: Option<(Game, String, mpsc::Receiver<Value>)>,
    next: Option<Request>,
}

impl Loader {
    fn load(&mut self, request: Request) -> Option<Value> {
        if self.active.is_some() {
            if request.tracking.is_some() && self.next.is_some() {
                return Some(
                    json!({"game":request.game,"request":request.id,"error":"A guide request is already queued. Try again."}),
                );
            }
            self.next = Some(request);
        } else {
            self.start(request);
        }
        None
    }

    fn start(&mut self, request: Request) {
        let (send, receive) = mpsc::channel();
        let Request {
            game,
            id,
            url,
            tracking,
        } = request;
        self.active = Some((game, id, receive));
        let _ = thread::Builder::new()
            .name("guide-import".into())
            .spawn(move || {
                let guide = if tracking.is_some() {
                    guides::load_for_tracking(game, &url)
                } else {
                    guides::load(game, &url)
                };
                let result = guide
                    .and_then(|guide| guide_result(game, &url, guide, tracking.as_ref()))
                    .unwrap_or_else(|error| json!({"error": error.to_string()}));
                let _ = send.send(result);
            });
    }

    fn poll(&mut self) -> Option<Value> {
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
        if let Some(request) = self.next.take() {
            let newer_import = request.tracking.is_none();
            self.start(request);
            if newer_import {
                return None;
            }
        }
        Some(result)
    }
}

/// Slow scheduled checks cannot supersede an interactive import or an update.
#[derive(Default)]
pub(super) struct GuideImport {
    import: Loader,
    check: Loader,
    apply: Loader,
}

impl GuideImport {
    pub(super) fn allowed(
        active: Game,
        requested: Game,
        interactive: bool,
        tracking: Option<&TrackingRequest>,
    ) -> bool {
        tracking.is_some_and(|t| !t.include_code) || (active == requested && interactive)
    }

    pub(super) fn load(
        &mut self,
        game: Game,
        id: String,
        url: String,
        tracking: Option<TrackingRequest>,
    ) -> Option<String> {
        let loader = match &tracking {
            None => &mut self.import,
            Some(tracking) if tracking.include_code => &mut self.apply,
            Some(_) => &mut self.check,
        };
        loader
            .load(Request {
                game,
                id,
                url,
                tracking,
            })
            .map(|error| response_script("receiveGuideTracking", error))
    }

    pub(super) fn poll(&mut self) -> Option<String> {
        let (method, result) = if let Some(result) = self.import.poll() {
            ("receiveMobalytics", result)
        } else {
            (
                "receiveGuideTracking",
                self.apply.poll().or_else(|| self.check.poll())?,
            )
        };
        Some(response_script(method, result))
    }
}

fn response_script(method: &str, result: Value) -> String {
    let payload = response_payload(result);
    format!("if(location.origin==='https://app.solvedexile.com')window.__overexile?.{method}({payload})")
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
    // Optional history must never crowd out a valid full or single-stage export.
    if !fits(&payload) {
        if let Some(object) = result.as_object_mut() {
            object.remove("summary");
            if let Some(full) = object.get_mut("fullGuide").and_then(Value::as_object_mut) {
                full.remove("summary");
            }
            if let Some(variants) = object.get_mut("variants").and_then(Value::as_array_mut) {
                for variant in variants.iter_mut().filter_map(Value::as_object_mut) {
                    variant.remove("summary");
                }
            }
            payload = result.to_string();
        }
    }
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
    use overexile::build::guides::GuideTarget;

    fn tracking(include_code: bool) -> TrackingRequest {
        TrackingRequest {
            target: GuideTarget::Preferred,
            include_code,
        }
    }

    #[test]
    fn checks_can_run_across_games_while_human_exports_require_the_active_planner() {
        for (active, other) in [(Game::Poe1, Game::Poe2), (Game::Poe2, Game::Poe1)] {
            for visible in [false, true] {
                assert!(GuideImport::allowed(
                    active,
                    other,
                    visible,
                    Some(&tracking(false))
                ));
                assert!(GuideImport::allowed(
                    active,
                    active,
                    visible,
                    Some(&tracking(false))
                ));
                for action in [None, Some(tracking(true))] {
                    assert!(!GuideImport::allowed(
                        active,
                        other,
                        visible,
                        action.as_ref()
                    ));
                    assert_eq!(
                        GuideImport::allowed(active, active, visible, action.as_ref()),
                        visible
                    );
                }
            }
        }
    }

    #[test]
    fn importer_check_and_apply_agree_on_the_export_revision() {
        use base64::{engine::general_purpose::URL_SAFE, Engine};
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder
            .write_all(include_bytes!("../../tests/fixtures/full-guide.xml"))
            .unwrap();
        let code = URL_SAFE.encode(encoder.finish().unwrap());
        let guide = || Guide {
            title: "Campaign".into(),
            full_guide: Some(Variant {
                id: None,
                name: "Campaign".into(),
                code: code.clone(),
            }),
            full_guide_error: None,
            variants: vec![Variant {
                id: Some("early".into()),
                name: "Acts".into(),
                code: code.clone(),
            }],
            selected: 0,
        };
        let url = "https://pobb.in/campaign";
        let imported = guide_result(Game::Poe2, url, guide(), None).unwrap();
        assert_eq!(imported["variants"][0]["id"], "early");
        let full = guide_result(Game::Poe2, url, guide(), Some(&tracking(false))).unwrap();
        assert_eq!(full["target"]["kind"], "full");
        assert_eq!(full["revision"], imported["fullGuide"]["revision"]);
        assert_eq!(full["summary"]["version"], 1);
        assert_eq!(full["summary"], imported["fullGuide"]["summary"]);
        assert!(full.get("code").is_none());
        let mut request = TrackingRequest {
            target: GuideTarget::Variant {
                id: Some("early".into()),
                name: Some("Previous name".into()),
            },
            include_code: false,
        };
        let checked = guide_result(Game::Poe2, url, guide(), Some(&request)).unwrap();
        assert_eq!(
            checked["target"],
            json!({"kind":"variant","id":"early","name":"Acts"})
        );
        assert_eq!(checked["revision"], imported["variants"][0]["revision"]);
        assert!(checked.get("code").is_none() && checked.get("variants").is_none());
        request.include_code = true;
        let apply = guide_result(Game::Poe2, url, guide(), Some(&request)).unwrap();
        assert_eq!(apply["code"], imported["variants"][0]["code"]);
        assert_eq!(apply["revision"], checked["revision"]);
        assert_eq!(apply["summary"], checked["summary"]);
        assert_eq!(apply["summary"], imported["variants"][0]["summary"]);
        let applied_full = guide_result(Game::Poe2, url, guide(), Some(&tracking(true))).unwrap();
        assert_eq!(applied_full["code"], imported["fullGuide"]["code"]);
        for entry in [
            &imported["fullGuide"],
            &imported["variants"][0],
            &apply,
            &applied_full,
        ] {
            let compressed = URL_SAFE.decode(entry["code"].as_str().unwrap()).unwrap();
            let doc =
                xmltree::Element::parse(flate2::read::ZlibDecoder::new(compressed.as_slice()))
                    .unwrap();
            assert!(doc
                .get_child("Notes")
                .unwrap()
                .get_text()
                .unwrap()
                .starts_with(&format!("{url}\n\nFull guide memo")));
            let skills = doc.get_child("Skills").unwrap();
            for set in skills
                .children
                .iter()
                .filter_map(xmltree::XMLNode::as_element)
            {
                let group = set.get_child("Skill").unwrap();
                let socket = group
                    .children
                    .iter()
                    .filter_map(xmltree::XMLNode::as_element)
                    .nth(1)
                    .unwrap();
                assert_eq!(socket.attributes["nameSpec"], "Multishot I");
                assert_eq!(
                    socket.attributes["gemId"],
                    "Metadata/Items/Gems/SupportGemScattershot"
                );
                assert_eq!(socket.attributes["skillId"], "SupportMultishotPlayer");
            }
        }
    }

    #[test]
    fn a_background_check_cannot_drop_an_import_or_explicit_apply() {
        fn active(loader: &mut Loader, game: Game, id: &str) -> mpsc::Sender<Value> {
            let (send, receive) = mpsc::channel();
            loader.active = Some((game, id.into(), receive));
            send
        }
        let mut workers = GuideImport::default();
        let check = active(&mut workers.check, Game::Poe1, "check1");
        let import = active(&mut workers.import, Game::Poe2, "human");
        let apply = active(&mut workers.apply, Game::Poe2, "apply");
        assert!(workers
            .load(
                Game::Poe1,
                "check2".into(),
                "invalid".into(),
                Some(tracking(false))
            )
            .is_none());
        let busy = workers
            .load(
                Game::Poe1,
                "check3".into(),
                "invalid".into(),
                Some(tracking(false)),
            )
            .unwrap();
        assert!(
            busy.contains("receiveGuideTracking")
                && busy.contains("check3")
                && busy.contains("error")
        );
        for sender in [check, apply, import] {
            sender.send(json!({})).unwrap();
        }
        let human = workers.poll().unwrap();
        assert!(human.contains("receiveMobalytics") && human.contains(r#""request":"human""#));
        let clicked = workers.poll().unwrap();
        assert!(
            clicked.contains("receiveGuideTracking") && clicked.contains(r#""request":"apply""#)
        );
        let polled = workers.poll().unwrap();
        assert!(polled.contains(r#""request":"check1""#) && polled.contains(r#""game":"poe1""#));
        assert_eq!(workers.check.active.as_ref().unwrap().1, "check2");
    }

    #[test]
    fn a_new_interactive_import_still_supersedes_an_older_interactive_import() {
        let mut workers = GuideImport::default();
        let (send, receive) = mpsc::channel();
        workers.import.active = Some((Game::Poe2, "old".into(), receive));
        assert!(workers
            .load(Game::Poe2, "new".into(), "invalid".into(), None)
            .is_none());
        send.send(json!({})).unwrap();
        assert!(workers.poll().is_none());
        assert_eq!(workers.import.active.as_ref().unwrap().1, "new");
    }

    #[test]
    fn adding_a_source_at_the_export_limit_keeps_other_choices_available() {
        use base64::{engine::general_purpose::URL_SAFE, Engine};
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let code = |notes: &str| {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            write!(
                encoder,
                "<PathOfBuilding2><Build/><Notes>{notes}</Notes></PathOfBuilding2>"
            )
            .unwrap();
            URL_SAFE.encode(encoder.finish().unwrap())
        };
        let near_limit = code(&"x".repeat(8 * 1024 * 1024 - 128));
        let small = code("Equip the staff.");
        let url = format!("https://pobb.in/example?variant={}", "a".repeat(256));
        let guide = |full: &str, individual: &str| Guide {
            title: "Guide".into(),
            full_guide_error: None,
            selected: 0,
            full_guide: Some(Variant {
                id: None,
                name: "Guide".into(),
                code: full.into(),
            }),
            variants: vec![Variant {
                id: None,
                name: "Acts".into(),
                code: individual.into(),
            }],
        };
        let variants = guide_result(Game::Poe2, &url, guide(&near_limit, &small), None).unwrap();
        assert!(variants["fullGuideError"]
            .as_str()
            .unwrap()
            .contains("8 MiB"));
        assert!(variants.get("fullGuide").is_none() && variants["variants"][0]["code"].is_string());
        let full = guide_result(Game::Poe2, &url, guide(&small, &near_limit), None).unwrap();
        assert!(
            full["fullGuide"]["code"].is_string()
                && full["variants"].as_array().unwrap().is_empty()
        );
    }

    #[test]
    fn an_oversized_update_returns_a_correlated_error_without_code() {
        let result = json!({"game":"poe1","request":"apply","code":"A".repeat(8*1024*1024)});
        let payload: Value = serde_json::from_str(&response_payload(result)).unwrap();
        assert_eq!(
            payload,
            json!({"game":"poe1","request":"apply","error":"This guide is too large to import."})
        );
    }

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
    fn summaries_never_displace_a_valid_export() {
        let result = json!({"fullGuide":{"code":"ok","summary":{"title":"A".repeat(8*1024*1024)}}});
        let payload: Value = serde_json::from_str(&response_payload(result)).unwrap();
        assert_eq!(payload["fullGuide"]["code"], "ok");
        assert!(payload["fullGuide"].get("summary").is_none());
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
