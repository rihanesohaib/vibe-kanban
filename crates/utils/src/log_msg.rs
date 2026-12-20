use axum::{extract::ws::Message, response::sse::Event};
use json_patch::Patch;
use serde::{Deserialize, Serialize};

pub const EV_STDOUT: &str = "stdout";
pub const EV_STDERR: &str = "stderr";
pub const EV_JSON_PATCH: &str = "json_patch";
pub const EV_SESSION_ID: &str = "session_id";
pub const EV_MESSAGE_ID: &str = "message_id";
pub const EV_READY: &str = "ready";
pub const EV_FINISHED: &str = "finished";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LogMsg {
    Stdout(String),
    Stderr(String),
    JsonPatch(Patch),
    SessionId(String),
    MessageId(String),
    Ready,
    Finished,
}

impl LogMsg {
    pub fn name(&self) -> &'static str {
        match self {
            LogMsg::Stdout(_) => EV_STDOUT,
            LogMsg::Stderr(_) => EV_STDERR,
            LogMsg::JsonPatch(_) => EV_JSON_PATCH,
            LogMsg::SessionId(_) => EV_SESSION_ID,
            LogMsg::MessageId(_) => EV_MESSAGE_ID,
            LogMsg::Ready => EV_READY,
            LogMsg::Finished => EV_FINISHED,
        }
    }

    pub fn to_sse_event(&self) -> Event {
        match self {
            LogMsg::Stdout(s) => Event::default().event(EV_STDOUT).data(s.clone()),
            LogMsg::Stderr(s) => Event::default().event(EV_STDERR).data(s.clone()),
            LogMsg::JsonPatch(patch) => {
                let data = serde_json::to_string(patch).unwrap_or_else(|_| "[]".to_string());
                Event::default().event(EV_JSON_PATCH).data(data)
            }
            LogMsg::SessionId(s) => Event::default().event(EV_SESSION_ID).data(s.clone()),
            LogMsg::MessageId(s) => Event::default().event(EV_MESSAGE_ID).data(s.clone()),
            LogMsg::Ready => Event::default().event(EV_READY).data(""),
            LogMsg::Finished => Event::default().event(EV_FINISHED).data(""),
        }
    }

    /// Convert LogMsg to WebSocket message with fallback error handling
    ///
    /// This method mirrors the behavior of the original logmsg_to_ws function
    /// but with better error handling than unwrap().
    pub fn to_ws_message_unchecked(&self) -> Message {
        // Finished and Ready use special JSON formats for frontend compatibility
        let json = match self {
            LogMsg::Ready => r#"{"Ready":true}"#.to_string(),
            LogMsg::Finished => r#"{"finished":true}"#.to_string(),
            _ => serde_json::to_string(self)
                .unwrap_or_else(|_| r#"{"error":"serialization_failed"}"#.to_string()),
        };

        Message::Text(json.into())
    }

    /// Rough size accounting for your byte‑budgeted history.
    pub fn approx_bytes(&self) -> usize {
        const OVERHEAD: usize = 8;
        match self {
            LogMsg::Stdout(s) => EV_STDOUT.len() + s.len() + OVERHEAD,
            LogMsg::Stderr(s) => EV_STDERR.len() + s.len() + OVERHEAD,
            LogMsg::JsonPatch(patch) => {
                let json_len = serde_json::to_string(patch).map(|s| s.len()).unwrap_or(2);
                EV_JSON_PATCH.len() + json_len + OVERHEAD
            }
            LogMsg::SessionId(s) => EV_SESSION_ID.len() + s.len() + OVERHEAD,
            LogMsg::MessageId(s) => EV_MESSAGE_ID.len() + s.len() + OVERHEAD,
            LogMsg::Ready => EV_READY.len() + OVERHEAD,
            LogMsg::Finished => EV_FINISHED.len() + OVERHEAD,
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::{
        body::to_bytes,
        extract::ws::Message,
        response::{IntoResponse, sse::Sse},
    };
    use json_patch::Patch;
    use serde_json::{Value, json};

    use super::*;

    fn sample_patch() -> Patch {
        serde_json::from_value(json!([
            {"op": "add", "path": "/entries/0", "value": {"type": "STDOUT", "content": "hi"}}
        ]))
        .unwrap()
    }

    fn ws_text(msg: &LogMsg) -> String {
        match msg.to_ws_message_unchecked() {
            Message::Text(text) => text.as_str().to_string(),
            other => panic!("expected a text websocket frame, got {other:?}"),
        }
    }

    async fn sse_wire(msg: &LogMsg) -> String {
        let event = msg.to_sse_event();
        let response = Sse::new(futures::stream::once(async move {
            Ok::<_, std::convert::Infallible>(event)
        }))
        .into_response();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    fn jsonl_round_trip(msg: LogMsg) -> LogMsg {
        let encoded = serde_json::to_string(&msg).unwrap();
        serde_json::from_str(&encoded).unwrap()
    }

    #[test]
    fn jsonl_stores_ready_and_finished_as_bare_strings() {
        assert_eq!(serde_json::to_string(&LogMsg::Ready).unwrap(), "\"Ready\"");
        assert_eq!(
            serde_json::to_string(&LogMsg::Finished).unwrap(),
            "\"Finished\""
        );

        assert!(matches!(
            serde_json::from_str::<LogMsg>("\"Ready\"").unwrap(),
            LogMsg::Ready
        ));
        assert!(matches!(
            serde_json::from_str::<LogMsg>("\"Finished\"").unwrap(),
            LogMsg::Finished
        ));
    }

    #[test]
    fn jsonl_rejects_the_websocket_ready_and_finished_objects() {
        // Stored logs use serde. The live websocket uses a different object
        // shape so the UI can test `'Ready' in msg` and `finished === true`.
        assert!(serde_json::from_str::<LogMsg>(r#"{"Ready":true}"#).is_err());
        assert!(serde_json::from_str::<LogMsg>(r#"{"finished":true}"#).is_err());
        assert!(serde_json::from_str::<LogMsg>(r#"{"Finished":true}"#).is_err());
        assert!(serde_json::from_str::<LogMsg>("\"ready\"").is_err());
        assert!(serde_json::from_str::<LogMsg>("\"finished\"").is_err());
    }

    #[test]
    fn jsonl_round_trips_payload_variants() {
        match jsonl_round_trip(LogMsg::Stdout("out".into())) {
            LogMsg::Stdout(text) => assert_eq!(text, "out"),
            other => panic!("expected stdout, got {other:?}"),
        }
        match jsonl_round_trip(LogMsg::Stderr("err".into())) {
            LogMsg::Stderr(text) => assert_eq!(text, "err"),
            other => panic!("expected stderr, got {other:?}"),
        }
        match jsonl_round_trip(LogMsg::SessionId("sess".into())) {
            LogMsg::SessionId(id) => assert_eq!(id, "sess"),
            other => panic!("expected session id, got {other:?}"),
        }
        match jsonl_round_trip(LogMsg::MessageId("msg".into())) {
            LogMsg::MessageId(id) => assert_eq!(id, "msg"),
            other => panic!("expected message id, got {other:?}"),
        }

        let patch = sample_patch();
        match jsonl_round_trip(LogMsg::JsonPatch(patch.clone())) {
            LogMsg::JsonPatch(decoded) => assert_eq!(decoded, patch),
            other => panic!("expected json patch, got {other:?}"),
        }
        assert!(matches!(jsonl_round_trip(LogMsg::Ready), LogMsg::Ready));
        assert!(matches!(
            jsonl_round_trip(LogMsg::Finished),
            LogMsg::Finished
        ));
    }

    #[test]
    fn websocket_ready_and_finished_match_the_frontend_contract() {
        let ready = ws_text(&LogMsg::Ready);
        let finished = ws_text(&LogMsg::Finished);

        assert_eq!(ready, r#"{"Ready":true}"#);
        assert_eq!(finished, r#"{"finished":true}"#);

        let ready_json: Value = serde_json::from_str(&ready).unwrap();
        let finished_json: Value = serde_json::from_str(&finished).unwrap();
        assert_eq!(ready_json.get("Ready"), Some(&Value::Bool(true)));
        assert_eq!(finished_json.get("finished"), Some(&Value::Bool(true)));

        // Bare serde strings would not satisfy the UI checks above.
        assert_ne!(ready, serde_json::to_string(&LogMsg::Ready).unwrap());
        assert_ne!(finished, serde_json::to_string(&LogMsg::Finished).unwrap());
        assert!(ready_json.get("finished").is_none());
        assert!(finished_json.get("Ready").is_none());
        assert!(finished_json.get("Finished").is_none());
    }

    #[test]
    fn websocket_payload_variants_keep_the_serde_enum_shape() {
        let stdout: Value = serde_json::from_str(&ws_text(&LogMsg::Stdout("out".into()))).unwrap();
        let stderr: Value = serde_json::from_str(&ws_text(&LogMsg::Stderr("err".into()))).unwrap();
        let session: Value =
            serde_json::from_str(&ws_text(&LogMsg::SessionId("sess".into()))).unwrap();
        let message: Value =
            serde_json::from_str(&ws_text(&LogMsg::MessageId("msg".into()))).unwrap();
        let patch: Value =
            serde_json::from_str(&ws_text(&LogMsg::JsonPatch(sample_patch()))).unwrap();

        assert_eq!(stdout, json!({"Stdout": "out"}));
        assert_eq!(stderr, json!({"Stderr": "err"}));
        assert_eq!(session, json!({"SessionId": "sess"}));
        assert_eq!(message, json!({"MessageId": "msg"}));
        assert_eq!(
            patch,
            json!({"JsonPatch": [{"op": "add", "path": "/entries/0", "value": {"type": "STDOUT", "content": "hi"}}]})
        );
    }

    #[test]
    fn websocket_escapes_quotes_newlines_and_unicode() {
        let payload = "say \"hi\"\nnext line 🔥";
        let encoded = ws_text(&LogMsg::Stdout(payload.into()));
        let decoded: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, json!({"Stdout": payload}));

        let empty: Value = serde_json::from_str(&ws_text(&LogMsg::Stdout(String::new()))).unwrap();
        assert_eq!(empty, json!({"Stdout": ""}));
    }

    #[test]
    fn event_names_match_the_sse_constants() {
        assert_eq!(LogMsg::Stdout("x".into()).name(), EV_STDOUT);
        assert_eq!(LogMsg::Stderr("x".into()).name(), EV_STDERR);
        assert_eq!(LogMsg::JsonPatch(sample_patch()).name(), EV_JSON_PATCH);
        assert_eq!(LogMsg::SessionId("x".into()).name(), EV_SESSION_ID);
        assert_eq!(LogMsg::MessageId("x".into()).name(), EV_MESSAGE_ID);
        assert_eq!(LogMsg::Ready.name(), EV_READY);
        assert_eq!(LogMsg::Finished.name(), EV_FINISHED);

        assert_eq!(EV_STDOUT, "stdout");
        assert_eq!(EV_STDERR, "stderr");
        assert_eq!(EV_JSON_PATCH, "json_patch");
        assert_eq!(EV_SESSION_ID, "session_id");
        assert_eq!(EV_MESSAGE_ID, "message_id");
        assert_eq!(EV_READY, "ready");
        assert_eq!(EV_FINISHED, "finished");
    }

    #[tokio::test]
    async fn sse_payload_events_use_the_named_event_and_keep_newlines() {
        let stdout = sse_wire(&LogMsg::Stdout("hello\nworld".into())).await;
        assert!(
            stdout.starts_with("event: stdout\n"),
            "stdout SSE event name missing: {stdout:?}"
        );
        assert!(stdout.contains("data: hello\n"), "{stdout:?}");
        assert!(stdout.contains("data: world\n"), "{stdout:?}");
        assert!(stdout.ends_with("\n\n"), "{stdout:?}");

        let stderr = sse_wire(&LogMsg::Stderr("boom".into())).await;
        assert_eq!(stderr, "event: stderr\ndata: boom\n\n");

        let session = sse_wire(&LogMsg::SessionId("abc".into())).await;
        assert_eq!(session, "event: session_id\ndata: abc\n\n");

        let message = sse_wire(&LogMsg::MessageId("xyz".into())).await;
        assert_eq!(message, "event: message_id\ndata: xyz\n\n");

        let patch = sse_wire(&LogMsg::JsonPatch(sample_patch())).await;
        assert!(
            patch.starts_with("event: json_patch\n"),
            "json_patch SSE event name missing: {patch:?}"
        );
        assert!(
            patch.contains(
                "data: [{\"op\":\"add\",\"path\":\"/entries/0\",\"value\":{\"type\":\"STDOUT\",\"content\":\"hi\"}}]\n"
            ),
            "{patch:?}"
        );
    }

    #[test]
    fn approx_bytes_grows_with_stdout_and_stderr_length() {
        let short_out = LogMsg::Stdout("a".into()).approx_bytes();
        let long_out = LogMsg::Stdout("abcd".into()).approx_bytes();
        assert_eq!(long_out, short_out + 3);

        let short_err = LogMsg::Stderr("a".into()).approx_bytes();
        let long_err = LogMsg::Stderr("abcd".into()).approx_bytes();
        assert_eq!(long_err, short_err + 3);

        let empty_patch = LogMsg::JsonPatch(Patch(Vec::new())).approx_bytes();
        let filled_patch = LogMsg::JsonPatch(sample_patch()).approx_bytes();
        assert!(filled_patch > empty_patch);

        assert!(LogMsg::Stdout("hello".into()).approx_bytes() > LogMsg::Ready.approx_bytes());
        assert!(LogMsg::Finished.approx_bytes() > 0);
    }
}
