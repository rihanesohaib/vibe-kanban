use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use uuid::Uuid;

pub const APPROVAL_TIMEOUT_SECONDS: i64 = 36000; // 10 hours

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ApprovalRequest {
    pub id: String,
    pub tool_name: String,
    pub execution_process_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub timeout_at: DateTime<Utc>,
}

impl ApprovalRequest {
    pub fn new(tool_name: String, execution_process_id: Uuid) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            tool_name,
            execution_process_id,
            created_at: now,
            timeout_at: now + Duration::seconds(APPROVAL_TIMEOUT_SECONDS),
        }
    }
}

/// Status of a tool permission request (approve/deny for tool execution).
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalStatus {
    Pending,
    Approved,
    Denied {
        #[ts(optional)]
        reason: Option<String>,
    },
    TimedOut,
}

/// A question–answer pair. `answer` holds one or more selected labels/values.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct QuestionAnswer {
    pub question: String,
    pub answer: Vec<String>,
}

/// Status of a question answer request.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum QuestionStatus {
    Answered { answers: Vec<QuestionAnswer> },
    TimedOut,
}

// Tracks both approval and question answers requests
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ApprovalOutcome {
    Approved,
    Denied {
        #[ts(optional)]
        reason: Option<String>,
    },
    Answered {
        answers: Vec<QuestionAnswer>,
    },
    TimedOut,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct ApprovalResponse {
    pub execution_process_id: Uuid,
    pub status: ApprovalOutcome,
}

#[cfg(test)]
mod tests {
    use chrono::Duration;
    use serde_json::{Value, json};

    use super::*;

    fn decode_status(value: Value) -> ApprovalStatus {
        serde_json::from_value(value).expect("status json")
    }

    fn decode_outcome(value: Value) -> ApprovalOutcome {
        serde_json::from_value(value).expect("outcome json")
    }

    #[test]
    fn new_request_keeps_the_tool_and_times_out_after_ten_hours() {
        let process_id = Uuid::new_v4();
        let before = Utc::now();
        let request = ApprovalRequest::new("Bash".to_string(), process_id);
        let after = Utc::now();

        assert_eq!(request.tool_name, "Bash");
        assert_eq!(request.execution_process_id, process_id);
        assert!(Uuid::parse_str(&request.id).is_ok());
        assert!(request.created_at >= before && request.created_at <= after);
        assert_eq!(
            request.timeout_at - request.created_at,
            Duration::seconds(APPROVAL_TIMEOUT_SECONDS)
        );
        assert_eq!(APPROVAL_TIMEOUT_SECONDS, 36000);

        let other = ApprovalRequest::new("Bash".to_string(), process_id);
        assert_ne!(request.id, other.id);
    }

    #[test]
    fn approval_status_uses_snake_case_status_tags() {
        assert_eq!(
            serde_json::to_value(ApprovalStatus::Pending).unwrap(),
            json!({"status": "pending"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalStatus::Approved).unwrap(),
            json!({"status": "approved"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalStatus::Denied {
                reason: Some("no".to_string()),
            })
            .unwrap(),
            json!({"status": "denied", "reason": "no"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalStatus::Denied { reason: None }).unwrap(),
            json!({"status": "denied", "reason": null})
        );
        assert_eq!(
            serde_json::to_value(ApprovalStatus::TimedOut).unwrap(),
            json!({"status": "timed_out"})
        );
    }

    #[test]
    fn denied_status_does_not_decode_as_approved() {
        match decode_status(json!({"status": "denied"})) {
            ApprovalStatus::Denied { reason } => assert_eq!(reason, None),
            other => panic!("omitted reason should stay denied, got {other:?}"),
        }
        match decode_status(json!({"status": "denied", "reason": null})) {
            ApprovalStatus::Denied { reason } => assert_eq!(reason, None),
            other => panic!("null reason should stay denied, got {other:?}"),
        }
        match decode_status(json!({"status": "denied", "reason": "blocked"})) {
            ApprovalStatus::Denied { reason } => {
                assert_eq!(reason.as_deref(), Some("blocked"));
            }
            other => panic!("reason should be kept, got {other:?}"),
        }
        match decode_status(json!({"status": "approved"})) {
            ApprovalStatus::Approved => {}
            other => panic!("approved tag should stay approved, got {other:?}"),
        }
    }

    #[test]
    fn approval_status_rejects_unknown_or_wrong_case_tags() {
        for value in [
            json!({}),
            json!({"status": "Approved"}),
            json!({"status": "DENIED"}),
            json!({"status": "timedOut"}),
            json!({"status": "answered", "answers": []}),
            json!({"status": "created"}),
            json!("approved"),
        ] {
            assert!(
                serde_json::from_value::<ApprovalStatus>(value.clone()).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn approval_outcome_uses_snake_case_status_tags() {
        assert_eq!(
            serde_json::to_value(ApprovalOutcome::Approved).unwrap(),
            json!({"status": "approved"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalOutcome::Denied {
                reason: Some("stop".to_string()),
            })
            .unwrap(),
            json!({"status": "denied", "reason": "stop"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalOutcome::Denied { reason: None }).unwrap(),
            json!({"status": "denied", "reason": null})
        );
        assert_eq!(
            serde_json::to_value(ApprovalOutcome::TimedOut).unwrap(),
            json!({"status": "timed_out"})
        );
        assert_eq!(
            serde_json::to_value(ApprovalOutcome::Answered {
                answers: vec![QuestionAnswer {
                    question: "Which file?".to_string(),
                    answer: vec!["a.rs".to_string(), "b.rs".to_string()],
                }],
            })
            .unwrap(),
            json!({
                "status": "answered",
                "answers": [{"question": "Which file?", "answer": ["a.rs", "b.rs"]}]
            })
        );
    }

    #[test]
    fn denied_outcome_does_not_decode_as_approved() {
        match decode_outcome(json!({"status": "denied"})) {
            ApprovalOutcome::Denied { reason } => assert_eq!(reason, None),
            other => panic!("omitted reason should stay denied, got {other:?}"),
        }
        match decode_outcome(json!({"status": "approved", "reason": "ignored?"})) {
            ApprovalOutcome::Approved => {}
            other => panic!("approved tag should stay approved, got {other:?}"),
        }
        match decode_outcome(json!({
            "status": "answered",
            "answers": [{"question": "Q", "answer": []}]
        })) {
            ApprovalOutcome::Answered { answers } => {
                assert_eq!(answers.len(), 1);
                assert_eq!(answers[0].question, "Q");
                assert!(answers[0].answer.is_empty());
            }
            other => panic!("answered tag should stay answered, got {other:?}"),
        }
    }

    #[test]
    fn approval_outcome_rejects_pending_and_wrong_case_tags() {
        for value in [
            json!({"status": "pending"}),
            json!({"status": "Approved"}),
            json!({"status": "answered"}),
            json!({"status": "answered", "answers": "yes"}),
            json!({}),
            json!("denied"),
        ] {
            assert!(
                serde_json::from_value::<ApprovalOutcome>(value.clone()).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn approval_response_requires_process_id_and_outcome() {
        let process_id = Uuid::nil();
        let response = ApprovalResponse {
            execution_process_id: process_id,
            status: ApprovalOutcome::Approved,
        };
        let encoded = serde_json::to_value(&response).unwrap();
        assert_eq!(
            encoded,
            json!({
                "execution_process_id": process_id.to_string(),
                "status": {"status": "approved"}
            })
        );

        let decoded: ApprovalResponse = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded.execution_process_id, process_id);
        match decoded.status {
            ApprovalOutcome::Approved => {}
            other => panic!("response status should stay approved, got {other:?}"),
        }

        for value in [
            json!({"status": {"status": "approved"}}),
            json!({"execution_process_id": "not-a-uuid", "status": {"status": "approved"}}),
            json!({"execution_process_id": process_id.to_string()}),
            json!({
                "execution_process_id": process_id.to_string(),
                "status": {"status": "pending"}
            }),
        ] {
            assert!(
                serde_json::from_value::<ApprovalResponse>(value.clone()).is_err(),
                "accepted {value}"
            );
        }
    }

    #[test]
    fn question_status_round_trips_answers_and_timeout() {
        let answered = QuestionStatus::Answered {
            answers: vec![QuestionAnswer {
                question: "Continue?".to_string(),
                answer: vec!["yes".to_string()],
            }],
        };
        assert_eq!(
            serde_json::to_value(&answered).unwrap(),
            json!({
                "status": "answered",
                "answers": [{"question": "Continue?", "answer": ["yes"]}]
            })
        );
        match serde_json::from_value::<QuestionStatus>(json!({"status": "timed_out"})).unwrap() {
            QuestionStatus::TimedOut => {}
            other => panic!("timed_out should stay timed out, got {other:?}"),
        }
        assert!(serde_json::from_value::<QuestionStatus>(json!({"status": "approved"})).is_err());
        assert!(serde_json::from_value::<QuestionStatus>(json!({"status": "pending"})).is_err());
    }
}
