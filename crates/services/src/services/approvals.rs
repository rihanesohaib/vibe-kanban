pub mod executor_approvals;

use std::{collections::HashSet, sync::Arc, time::Duration as StdDuration};

use chrono::{DateTime, Utc};
use dashmap::DashMap;
use futures::{
    StreamExt,
    future::{BoxFuture, FutureExt, Shared},
};
use json_patch::Patch;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{broadcast, oneshot};
use tokio_stream::wrappers::BroadcastStream;
use ts_rs::TS;
use utils::approvals::{ApprovalOutcome, ApprovalRequest, ApprovalResponse};
use uuid::Uuid;

#[derive(Debug)]
struct PendingApproval {
    execution_process_id: Uuid,
    tool_name: String,
    is_question: bool,
    created_at: DateTime<Utc>,
    timeout_at: DateTime<Utc>,
    response_tx: oneshot::Sender<ApprovalOutcome>,
}

pub(crate) type ApprovalWaiter = Shared<BoxFuture<'static, ApprovalOutcome>>;

#[derive(Debug)]
pub struct ToolContext {
    pub tool_name: String,
    pub execution_process_id: Uuid,
}

/// Info about a currently pending approval, sent to the frontend via WebSocket.
#[derive(Clone, Debug, Serialize, Deserialize, TS)]
pub struct ApprovalInfo {
    pub approval_id: String,
    pub tool_name: String,
    pub execution_process_id: Uuid,
    pub is_question: bool,
    pub created_at: DateTime<Utc>,
    pub timeout_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct Approvals {
    pending: Arc<DashMap<String, PendingApproval>>,
    completed: Arc<DashMap<String, ApprovalOutcome>>,
    patches_tx: broadcast::Sender<Patch>,
}

#[derive(Debug, Error)]
pub enum ApprovalError {
    #[error("approval request not found")]
    NotFound,
    #[error("approval request already completed")]
    AlreadyCompleted,
    #[error("no executor session found for session_id: {0}")]
    NoExecutorSession(String),
    #[error("invalid approval status for this tool type")]
    InvalidStatus,
    #[error(transparent)]
    Custom(#[from] anyhow::Error),
}

impl Default for Approvals {
    fn default() -> Self {
        Self::new()
    }
}

impl Approvals {
    pub fn new() -> Self {
        let (patches_tx, _) = broadcast::channel(64);
        Self {
            pending: Arc::new(DashMap::new()),
            completed: Arc::new(DashMap::new()),
            patches_tx,
        }
    }

    pub(crate) async fn create_with_waiter(
        &self,
        request: ApprovalRequest,
        is_question: bool,
    ) -> Result<(ApprovalRequest, ApprovalWaiter), ApprovalError> {
        let (tx, rx) = oneshot::channel();
        let default_timeout = ApprovalOutcome::TimedOut;
        let waiter: ApprovalWaiter = rx
            .map(move |result| result.unwrap_or(default_timeout))
            .boxed()
            .shared();
        let req_id = request.id.clone();

        let info = ApprovalInfo {
            approval_id: req_id.clone(),
            tool_name: request.tool_name.clone(),
            execution_process_id: request.execution_process_id,
            is_question,
            created_at: request.created_at,
            timeout_at: request.timeout_at,
        };

        let pending_approval = PendingApproval {
            execution_process_id: request.execution_process_id,
            tool_name: request.tool_name.clone(),
            is_question,
            created_at: request.created_at,
            timeout_at: request.timeout_at,
            response_tx: tx,
        };

        self.pending.insert(req_id.clone(), pending_approval);

        let _ = self
            .patches_tx
            .send(crate::services::events::patches::approvals_patch::created(
                &info,
            ));

        self.spawn_timeout_watcher(req_id.clone(), request.timeout_at, waiter.clone());
        Ok((request, waiter))
    }

    fn validate_approval_response(
        outcome: &ApprovalOutcome,
        is_question: bool,
    ) -> Result<(), ApprovalError> {
        match outcome {
            ApprovalOutcome::Approved | ApprovalOutcome::Denied { .. } if is_question => {
                Err(ApprovalError::InvalidStatus)
            }
            ApprovalOutcome::Answered { .. } if !is_question => Err(ApprovalError::InvalidStatus),
            _ => Ok(()),
        }
    }

    #[tracing::instrument(skip(self, id, req))]
    pub async fn respond(
        &self,
        id: &str,
        req: ApprovalResponse,
    ) -> Result<(ApprovalOutcome, ToolContext), ApprovalError> {
        if let Some((_, p)) = self.pending.remove(id) {
            if let Err(e) = Self::validate_approval_response(&req.status, p.is_question) {
                self.pending.insert(id.to_string(), p);
                return Err(e);
            }

            let outcome = req.status.clone();
            self.completed.insert(id.to_string(), outcome.clone());
            let _ = p.response_tx.send(outcome.clone());

            let _ =
                self.patches_tx
                    .send(crate::services::events::patches::approvals_patch::resolved(
                        id,
                    ));

            let tool_ctx = ToolContext {
                tool_name: p.tool_name,
                execution_process_id: p.execution_process_id,
            };

            Ok((outcome, tool_ctx))
        } else if self.completed.contains_key(id) {
            Err(ApprovalError::AlreadyCompleted)
        } else {
            Err(ApprovalError::NotFound)
        }
    }

    #[tracing::instrument(skip(self, id, timeout_at, waiter))]
    fn spawn_timeout_watcher(
        &self,
        id: String,
        timeout_at: chrono::DateTime<chrono::Utc>,
        waiter: ApprovalWaiter,
    ) {
        let pending = self.pending.clone();
        let completed = self.completed.clone();
        let patches_tx = self.patches_tx.clone();

        let timeout_outcome = ApprovalOutcome::TimedOut;

        let now = chrono::Utc::now();
        let to_wait = (timeout_at - now)
            .to_std()
            .unwrap_or_else(|_| StdDuration::from_secs(0));
        let deadline = tokio::time::Instant::now() + to_wait;

        tokio::spawn(async move {
            let outcome = tokio::select! {
                biased;

                resolved = waiter.clone() => resolved,
                _ = tokio::time::sleep_until(deadline) => timeout_outcome,
            };

            let is_timeout = matches!(&outcome, ApprovalOutcome::TimedOut);
            completed.insert(id.clone(), outcome.clone());

            if is_timeout && let Some((_, pending_approval)) = pending.remove(&id) {
                let _ = patches_tx.send(
                    crate::services::events::patches::approvals_patch::resolved(&id),
                );
                if pending_approval.response_tx.send(outcome).is_err() {
                    tracing::debug!("approval '{}' timeout notification receiver dropped", id);
                }
            }
        });
    }

    pub(crate) async fn cancel(&self, id: &str) {
        if let Some((_, _pending_approval)) = self.pending.remove(id) {
            let outcome = ApprovalOutcome::Denied {
                reason: Some("Cancelled".to_string()),
            };
            self.completed.insert(id.to_string(), outcome);
            let _ =
                self.patches_tx
                    .send(crate::services::events::patches::approvals_patch::resolved(
                        id,
                    ));
            tracing::debug!("Cancelled approval '{}'", id);
        }
    }

    pub fn patch_stream(&self) -> futures::stream::BoxStream<'static, Patch> {
        let approvals = self.clone();
        let snapshot =
            crate::services::events::patches::approvals_patch::snapshot(&approvals.pending_infos());

        let live = BroadcastStream::new(self.patches_tx.subscribe()).filter_map(move |result| {
            let approvals = approvals.clone();
            async move {
                match result {
                    Ok(patch) => Some(patch),
                    Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(_)) => {
                        Some(crate::services::events::patches::approvals_patch::snapshot(
                            &approvals.pending_infos(),
                        ))
                    }
                }
            }
        });

        futures::stream::iter([snapshot]).chain(live).boxed()
    }

    /// Check which execution processes have pending approvals.
    /// Returns a set of execution_process_ids that have at least one pending approval.
    pub fn get_pending_execution_process_ids(
        &self,
        execution_process_ids: &[Uuid],
    ) -> HashSet<Uuid> {
        let id_set: HashSet<_> = execution_process_ids.iter().collect();
        self.pending
            .iter()
            .filter_map(|entry| {
                let ep_id = entry.value().execution_process_id;
                if id_set.contains(&ep_id) {
                    Some(ep_id)
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn pending_infos(&self) -> Vec<ApprovalInfo> {
        self.pending
            .iter()
            .map(|entry| {
                let p = entry.value();
                ApprovalInfo {
                    approval_id: entry.key().clone(),
                    tool_name: p.tool_name.clone(),
                    execution_process_id: p.execution_process_id,
                    is_question: p.is_question,
                    created_at: p.created_at,
                    timeout_at: p.timeout_at,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration as StdDuration;

    use chrono::{Duration, Utc};
    use utils::approvals::{ApprovalRequest, QuestionAnswer};

    use super::*;

    fn tool_request(tool_name: &str) -> ApprovalRequest {
        ApprovalRequest::new(tool_name.to_string(), Uuid::new_v4())
    }

    fn response(process_id: Uuid, status: ApprovalOutcome) -> ApprovalResponse {
        ApprovalResponse {
            execution_process_id: process_id,
            status,
        }
    }

    async fn wait_outcome(waiter: ApprovalWaiter) -> ApprovalOutcome {
        tokio::time::timeout(StdDuration::from_secs(2), waiter)
            .await
            .expect("approval waiter finished")
    }

    #[tokio::test]
    async fn approve_completes_a_tool_request() {
        let approvals = Approvals::new();
        let request = tool_request("Bash");
        let process_id = request.execution_process_id;
        let (created, waiter) = approvals
            .create_with_waiter(request, false)
            .await
            .expect("create approval");

        let (outcome, context) = approvals
            .respond(&created.id, response(process_id, ApprovalOutcome::Approved))
            .await
            .expect("approve");

        match outcome {
            ApprovalOutcome::Approved => {}
            other => panic!("expected approved, got {other:?}"),
        }
        assert_eq!(context.tool_name, "Bash");
        assert_eq!(context.execution_process_id, process_id);
        match wait_outcome(waiter).await {
            ApprovalOutcome::Approved => {}
            other => panic!("waiter should see approved, got {other:?}"),
        }
        assert!(approvals.pending_infos().is_empty());
    }

    #[tokio::test]
    async fn deny_keeps_the_reason_and_wakes_the_waiter() {
        let approvals = Approvals::new();
        let request = tool_request("Write");
        let process_id = request.execution_process_id;
        let (created, waiter) = approvals
            .create_with_waiter(request, false)
            .await
            .expect("create approval");

        let (outcome, _) = approvals
            .respond(
                &created.id,
                response(
                    process_id,
                    ApprovalOutcome::Denied {
                        reason: Some("too broad".to_string()),
                    },
                ),
            )
            .await
            .expect("deny");

        match outcome {
            ApprovalOutcome::Denied { reason } => {
                assert_eq!(reason.as_deref(), Some("too broad"));
            }
            other => panic!("expected denied, got {other:?}"),
        }
        match wait_outcome(waiter).await {
            ApprovalOutcome::Denied { reason } => {
                assert_eq!(reason.as_deref(), Some("too broad"));
            }
            other => panic!("waiter should see denied, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn unknown_id_is_not_found_and_second_response_is_already_completed() {
        let approvals = Approvals::new();
        let request = tool_request("Bash");
        let process_id = request.execution_process_id;
        let (created, _waiter) = approvals
            .create_with_waiter(request, false)
            .await
            .expect("create approval");

        let missing = approvals
            .respond(
                "missing-id",
                response(process_id, ApprovalOutcome::Approved),
            )
            .await
            .expect_err("unknown id");
        assert!(matches!(missing, ApprovalError::NotFound));

        approvals
            .respond(&created.id, response(process_id, ApprovalOutcome::Approved))
            .await
            .expect("first response");

        let again = approvals
            .respond(
                &created.id,
                response(
                    process_id,
                    ApprovalOutcome::Denied {
                        reason: Some("late".to_string()),
                    },
                ),
            )
            .await
            .expect_err("second response");
        assert!(matches!(again, ApprovalError::AlreadyCompleted));
    }

    #[tokio::test]
    async fn answering_a_tool_request_is_rejected_and_leaves_it_pending() {
        let approvals = Approvals::new();
        let request = tool_request("Bash");
        let process_id = request.execution_process_id;
        let (created, waiter) = approvals
            .create_with_waiter(request, false)
            .await
            .expect("create approval");

        let err = approvals
            .respond(
                &created.id,
                response(
                    process_id,
                    ApprovalOutcome::Answered {
                        answers: vec![QuestionAnswer {
                            question: "Run?".to_string(),
                            answer: vec!["yes".to_string()],
                        }],
                    },
                ),
            )
            .await
            .expect_err("answer is invalid for a tool request");
        assert!(matches!(err, ApprovalError::InvalidStatus));
        assert_eq!(approvals.pending_infos().len(), 1);

        approvals
            .respond(&created.id, response(process_id, ApprovalOutcome::Approved))
            .await
            .expect("approve after rejected answer");
        match wait_outcome(waiter).await {
            ApprovalOutcome::Approved => {}
            other => panic!("waiter should see approved, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn approving_or_denying_a_question_is_rejected_and_leaves_it_pending() {
        let approvals = Approvals::new();
        let request = tool_request("AskUser");
        let process_id = request.execution_process_id;
        let (created, waiter) = approvals
            .create_with_waiter(request, true)
            .await
            .expect("create question");

        for status in [
            ApprovalOutcome::Approved,
            ApprovalOutcome::Denied {
                reason: Some("no".to_string()),
            },
        ] {
            let err = approvals
                .respond(&created.id, response(process_id, status))
                .await
                .expect_err("permission reply is invalid for a question");
            assert!(matches!(err, ApprovalError::InvalidStatus));
            assert_eq!(approvals.pending_infos().len(), 1);
        }

        let answers = vec![QuestionAnswer {
            question: "Which branch?".to_string(),
            answer: vec!["main".to_string()],
        }];
        approvals
            .respond(
                &created.id,
                response(
                    process_id,
                    ApprovalOutcome::Answered {
                        answers: answers.clone(),
                    },
                ),
            )
            .await
            .expect("answer question");
        match wait_outcome(waiter).await {
            ApprovalOutcome::Answered { answers: got } => {
                assert_eq!(got.len(), 1);
                assert_eq!(got[0].question, "Which branch?");
                assert_eq!(got[0].answer, vec!["main".to_string()]);
            }
            other => panic!("waiter should see answers, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_deadline_in_the_past_times_out_the_waiter() {
        let approvals = Approvals::new();
        let process_id = Uuid::new_v4();
        let now = Utc::now();
        let request = ApprovalRequest {
            id: Uuid::new_v4().to_string(),
            tool_name: "Bash".to_string(),
            execution_process_id: process_id,
            created_at: now - Duration::seconds(2),
            timeout_at: now - Duration::milliseconds(1),
        };
        let (created, waiter) = approvals
            .create_with_waiter(request, false)
            .await
            .expect("create approval");

        match wait_outcome(waiter).await {
            ApprovalOutcome::TimedOut => {}
            other => panic!("expected timeout, got {other:?}"),
        }

        let err = approvals
            .respond(&created.id, response(process_id, ApprovalOutcome::Approved))
            .await
            .expect_err("timed out request is finished");
        assert!(matches!(err, ApprovalError::AlreadyCompleted));
        assert!(approvals.pending_infos().is_empty());
    }

    #[tokio::test]
    async fn pending_lookup_returns_only_requested_execution_processes() {
        let approvals = Approvals::new();
        let first = tool_request("Bash");
        let second = tool_request("Write");
        let first_process = first.execution_process_id;
        let second_process = second.execution_process_id;
        let other_process = Uuid::new_v4();

        let (_first_created, _first_waiter) = approvals
            .create_with_waiter(first, false)
            .await
            .expect("first approval");
        let (_second_created, _second_waiter) = approvals
            .create_with_waiter(second, true)
            .await
            .expect("second approval");

        let found = approvals.get_pending_execution_process_ids(&[first_process, other_process]);
        assert!(found.contains(&first_process));
        assert!(!found.contains(&second_process));
        assert!(!found.contains(&other_process));

        let infos = approvals.pending_infos();
        assert_eq!(infos.len(), 2);
        assert!(infos.iter().any(|info| {
            info.execution_process_id == first_process
                && !info.is_question
                && info.tool_name == "Bash"
        }));
        assert!(infos.iter().any(|info| {
            info.execution_process_id == second_process
                && info.is_question
                && info.tool_name == "Write"
        }));
    }
}
