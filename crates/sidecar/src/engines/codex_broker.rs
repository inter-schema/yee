//! codex `app-server` (stdio JSON-RPC 2.0) 상주 브로커 (F-04, ADR-06).
//!
//! 공식 문서: https://developers.openai.com/codex/app-server
//! - initialize → initialized 알림
//! - thread/start → turn/start
//! - turn/steer(중간 지시) / turn/interrupt(즉시 중단) / review/start
//! - item/commandExecution/requestApproval, item/fileChange/requestApproval 승인 왕복
//! - JSON-RPC -32001(busy) 지수 백오프 재시도
//! - PermissionMode / SandboxMode 실집행 + 유휴 EOF 크래시 감지 + 실사용량 파싱

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::error::AppError;
use crate::protocol::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, ApprovalStatus, DiffArtifact, DiffStatus,
    EngineSource, PermissionMode, SandboxMode, StreamEvent, ToolCallRecord, ToolCallStatus,
    WorkerSessionStateStatus,
};

use super::jsonrpc::{rpc_error, JsonRpcClient, Responder};
use super::{EngineBridge, PolicyResolution};

pub struct CodexConnection {
    rpc: Arc<JsonRpcClient>,
    pub workspace_path: PathBuf,
    pub thread_id: String,
    bridge: EngineBridge,
}

pub fn codex_approval_policy(permission: PermissionMode, sandbox: SandboxMode) -> &'static str {
    if sandbox == SandboxMode::ReadOnly || permission == PermissionMode::Plan {
        // 읽기 전용 모드에서는 쓰기/실행 승인을 on-request 로 라우팅해 서버에서 즉시 차단한다.
        return "on-request";
    }
    match permission {
        PermissionMode::Bypass | PermissionMode::DontAsk => "never",
        PermissionMode::AutoAccept | PermissionMode::Default | PermissionMode::Plan => {
            "on-request"
        }
    }
}

impl CodexConnection {
    /// `codex app-server` 를 스폰하고 initialize/initialized + thread/start 를 수행한다.
    pub async fn connect(
        binary_path: PathBuf,
        workspace_path: PathBuf,
        bridge: EngineBridge,
        sandbox: SandboxMode,
    ) -> Result<Arc<Self>, AppError> {
        let endpoint = format!("{}://app-server/stdio", binary_path.display());
        let rpc = JsonRpcClient::spawn(
            &binary_path,
            &["app-server".to_string()],
            &workspace_path,
            endpoint.clone(),
        )?;

        let eof_bridge = bridge.clone();
        let eof_endpoint = endpoint;
        rpc.set_eof_handler(Arc::new(move |detail| {
            eof_bridge.send(StreamEvent::Error {
                session_id: eof_bridge.app_session_id.clone(),
                error: rpc_error(
                    -32099,
                    &eof_endpoint,
                    detail,
                    "Codex app-server 프로세스가 예기치 않게 종료(EOF)되었습니다.",
                ),
                timestamp: eof_bridge.timestamp(),
            });
        }));

        let notification_bridge = bridge.clone();
        rpc.set_notification_handler(Arc::new(move |method, params| {
            extract_codex_usage(&notification_bridge, &method, &params);
            let turn_id = notification_bridge.turn_id();
            for event in map_notification(
                &notification_bridge.app_session_id,
                notification_bridge.source,
                &turn_id,
                &method,
                &params,
            ) {
                notification_bridge.send(event);
            }
        }));

        let request_bridge = bridge.clone();
        rpc.set_request_handler(Arc::new(move |id, method, params, responder| {
            handle_approval_request(request_bridge.clone(), id, method, params, responder);
        }));

        rpc.request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "agy_multi_agent_orchestrator",
                    "title": "Agy Multi-Agent Orchestrator",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        )
        .await?;
        rpc.notify("initialized", json!({})).await?;

        let effective_sandbox = if bridge.is_read_only() {
            SandboxMode::ReadOnly
        } else {
            sandbox
        };
        let sandbox_label = match effective_sandbox {
            SandboxMode::ReadOnly => "read-only",
            SandboxMode::WorkspaceWrite => "workspace-write",
        };
        let approval_policy = codex_approval_policy(bridge.permission_mode(), effective_sandbox);
        let result = rpc
            .request(
                "thread/start",
                json!({
                    "cwd": workspace_path.to_string_lossy(),
                    "approvalPolicy": approval_policy,
                    "sandbox": sandbox_label,
                }),
            )
            .await?;

        let thread_id = result
            .get("thread")
            .and_then(|thread| thread.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                rpc_error(
                    -32603,
                    rpc.endpoint(),
                    "thread/start response missing thread.id",
                    "Codex app-server returned no thread id",
                )
            })?;

        Ok(Arc::new(Self {
            rpc,
            workspace_path,
            thread_id,
            bridge,
        }))
    }

    /// turn/start: 새 턴을 시작하고 turn id 를 반환한다(진행은 알림으로 스트리밍).
    pub async fn start_turn(&self, text: &str, sandbox: SandboxMode) -> Result<String, AppError> {
        let effective_sandbox = if self.bridge.is_read_only() {
            SandboxMode::ReadOnly
        } else {
            sandbox
        };
        let sandbox_policy = match effective_sandbox {
            SandboxMode::ReadOnly => json!({ "type": "readOnly" }),
            SandboxMode::WorkspaceWrite => json!({
                "type": "workspaceWrite",
                "writableRoots": [self.workspace_path.to_string_lossy()],
                "networkAccess": true
            }),
        };
        let approval_policy =
            codex_approval_policy(self.bridge.permission_mode(), effective_sandbox);

        let result = self
            .rpc
            .request(
                "turn/start",
                json!({
                    "threadId": self.thread_id,
                    "input": [{ "type": "text", "text": text }],
                    "cwd": self.workspace_path.to_string_lossy(),
                    "approvalPolicy": approval_policy,
                    "sandboxPolicy": sandbox_policy
                }),
            )
            .await?;

        result
            .get("turn")
            .and_then(|turn| turn.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                rpc_error(
                    -32603,
                    self.rpc.endpoint(),
                    "turn/start response missing turn.id",
                    "Codex app-server returned no turn id",
                )
            })
    }

    /// turn/steer: 진행 중인 턴에 추가 지시를 주입한다.
    pub async fn steer(&self, turn_id: &str, instruction: &str) -> Result<(), AppError> {
        self.rpc
            .request(
                "turn/steer",
                json!({
                    "threadId": self.thread_id,
                    "input": [{ "type": "text", "text": instruction }],
                    "expectedTurnId": turn_id
                }),
            )
            .await?;
        Ok(())
    }

    /// turn/interrupt: 진행 중인 턴을 즉시 중단하고 대기 중인 RPC도 해제한다.
    pub async fn interrupt(&self, turn_id: &str) -> Result<(), AppError> {
        self.rpc.cancel_pending("codex turn interrupted");
        self.rpc
            .request(
                "turn/interrupt",
                json!({ "threadId": self.thread_id, "turnId": turn_id }),
            )
            .await?;
        Ok(())
    }

    /// review/start: 현재 스레드의 변경 사항을 리뷰한다.
    pub async fn review(&self) -> Result<(), AppError> {
        self.rpc
            .request(
                "review/start",
                json!({
                    "threadId": self.thread_id,
                    "delivery": "inline",
                    "target": { "type": "uncommittedChanges" }
                }),
            )
            .await?;
        Ok(())
    }

    pub fn cancel_pending_rpc(&self, reason: &str) {
        self.rpc.cancel_pending(reason);
    }

    pub fn bridge(&self) -> &EngineBridge {
        &self.bridge
    }
}

fn extract_codex_usage(bridge: &EngineBridge, method: &str, params: &Value) {
    let usage = match method {
        "thread/tokenUsage/updated" => params
            .get("tokenUsage")
            .and_then(|u| u.get("last").or_else(|| u.get("total")))
            .or_else(|| params.get("usage")),
        "turn/completed" => params
            .get("turn")
            .and_then(|t| t.get("usage"))
            .or_else(|| params.get("usage")),
        _ => None,
    };
    let Some(usage) = usage else {
        return;
    };
    let input = usage
        .get("inputTokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output = usage
        .get("outputTokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cached = usage
        .get("cachedInputTokens")
        .or_else(|| usage.get("cached_input_tokens"))
        .or_else(|| usage.get("cachedTokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let model = params
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("codex-app-server");
    bridge.record_usage(model, input, output, cached);
}

fn handle_approval_request(
    bridge: EngineBridge,
    id: Value,
    method: String,
    params: Value,
    responder: Responder,
) {
    let (kind, summary) = match method.as_str() {
        "item/commandExecution/requestApproval" | "execCommandApproval" => (
            ApprovalKind::ExecCommand,
            params
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("명령 실행 승인 요청")
                .to_string(),
        ),
        "item/fileChange/requestApproval" | "applyPatchApproval" => (
            ApprovalKind::ApplyPatch,
            params
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("파일 패치 적용 승인 요청")
                .to_string(),
        ),
        _ => {
            tokio::spawn(async move {
                responder
                    .error(id, -32601, "unsupported server request")
                    .await;
            });
            return;
        }
    };

    let legacy = matches!(
        method.as_str(),
        "execCommandApproval" | "applyPatchApproval"
    );

    match bridge.resolve_approval_policy(kind) {
        PolicyResolution::Deny => {
            let policy_mode = bridge.permission_mode();
            bridge.send(StreamEvent::Error {
                session_id: bridge.app_session_id.clone(),
                error: AppError::PermissionDenied {
                    action: summary.clone(),
                    policy_mode,
                    message: format!("읽기 전용(plan/strict) 모드에서 차단되었습니다: {summary}"),
                    timestamp: bridge.timestamp(),
                },
                timestamp: bridge.timestamp(),
            });
            tokio::spawn(async move {
                let payload = if legacy {
                    json!({ "decision": { "denied": { "rejection": "read-only policy" } } })
                } else {
                    json!({ "decision": "decline" })
                };
                responder.result(id, payload).await;
            });
            return;
        }
        PolicyResolution::Allow => {
            bridge.send(StreamEvent::WorkerEvent {
                session_id: bridge.app_session_id.clone(),
                worker_id: String::new(),
                source: bridge.source,
                stage: "auto_approved".into(),
                detail: format!("권한 정책에 의해 자동 승인됨: {summary}"),
                status: WorkerSessionStateStatus::Running,
                timestamp: bridge.timestamp(),
            });
            tokio::spawn(async move {
                let payload = if legacy {
                    json!({ "decision": "approved" })
                } else {
                    json!({ "decision": "accept" })
                };
                responder.result(id, payload).await;
            });
            return;
        }
        PolicyResolution::Ask => {}
    }

    let approval_id = format!("appr-{}", uuid::Uuid::new_v4());
    let approval = ApprovalRequest {
        id: approval_id,
        session_id: bridge.app_session_id.clone(),
        source: bridge.source,
        kind,
        summary,
        payload_preview: params.to_string(),
        timestamp: bridge.timestamp(),
        status: ApprovalStatus::Pending,
        worktree_path: Some(bridge.workspace_path.to_string_lossy().into_owned()),
        target_file: params
            .get("grantRoot")
            .and_then(Value::as_str)
            .map(str::to_string),
    };

    let observer = bridge.approvals.register(approval.clone());
    bridge.send(StreamEvent::ApprovalRequired {
        session_id: bridge.app_session_id.clone(),
        approval,
        timestamp: bridge.timestamp(),
    });

    tokio::spawn(async move {
        let decision = observer.await.unwrap_or(ApprovalDecision::Deny);
        let payload = match (legacy, decision) {
            (false, ApprovalDecision::Allow) => json!({ "decision": "accept" }),
            (false, ApprovalDecision::Deny) => json!({ "decision": "decline" }),
            (true, ApprovalDecision::Allow) => json!({ "decision": "approved" }),
            (true, ApprovalDecision::Deny) => json!({
                "decision": { "denied": { "rejection": "user denied" } }
            }),
        };
        responder.result(id, payload).await;
    });
}

/// 대화 메시지/추론/계획 항목은 도구 카드가 아니므로 제외한다.
fn is_conversation_item(item: &Value) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some("userMessage")
            | Some("agentMessage")
            | Some("reasoning")
            | Some("plan")
            | Some("enteredReviewMode")
            | Some("exitedReviewMode")
    )
}

/// app-server 알림을 StreamEvent 로 변환한다(순수 함수).
pub fn map_notification(
    session_id: &str,
    source: EngineSource,
    fallback_turn_id: &str,
    method: &str,
    params: &Value,
) -> Vec<StreamEvent> {
    let timestamp = chrono::Utc::now().to_rfc3339();
    let turn_id = params
        .get("turnId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| fallback_turn_id.to_string());

    match method {
        "item/agentMessage/delta" => params
            .get("delta")
            .and_then(Value::as_str)
            .map(|delta| {
                vec![StreamEvent::TextDelta {
                    session_id: session_id.into(),
                    source,
                    turn_id: turn_id.clone(),
                    delta: delta.to_string(),
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => params
            .get("delta")
            .and_then(Value::as_str)
            .map(|delta| {
                vec![StreamEvent::ReasoningDelta {
                    session_id: session_id.into(),
                    source,
                    turn_id,
                    delta: delta.to_string(),
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        "item/started" => {
            let item = params.get("item").cloned().unwrap_or(Value::Null);
            if is_conversation_item(&item) {
                return Vec::new();
            }
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("item")
                .to_string();
            let item_type = item
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("item")
                .to_string();
            vec![StreamEvent::ToolStarted {
                session_id: session_id.into(),
                source,
                tool: ToolCallRecord {
                    id,
                    source,
                    tool_name: item_type,
                    args_preview: item.to_string(),
                    status: ToolCallStatus::Running,
                    started_at: timestamp.clone(),
                    duration_ms: None,
                    output_preview: None,
                },
                timestamp,
            }]
        }
        "item/completed" => {
            let item = params.get("item").cloned().unwrap_or(Value::Null);
            if is_conversation_item(&item) {
                return Vec::new();
            }
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("item")
                .to_string();
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let output = item
                .get("aggregatedOutput")
                .and_then(Value::as_str)
                .or_else(|| item.get("text").and_then(Value::as_str))
                .unwrap_or(status)
                .to_string();
            vec![StreamEvent::ToolCompleted {
                session_id: session_id.into(),
                source,
                tool_id: id,
                duration_ms: 0,
                output_preview: output,
                timestamp,
            }]
        }
        "turn/diff/updated" => params
            .get("diff")
            .and_then(Value::as_str)
            .map(|diff| {
                vec![StreamEvent::DiffReady {
                    session_id: session_id.into(),
                    source,
                    artifact: DiffArtifact {
                        id: format!("diff-{}", uuid::Uuid::new_v4()),
                        session_id: session_id.into(),
                        source,
                        file_path: "turn".into(),
                        unified_diff: diff.to_string(),
                        additions: diff
                            .lines()
                            .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
                            .count() as u64,
                        deletions: diff
                            .lines()
                            .filter(|line| line.starts_with('-') && !line.starts_with("---"))
                            .count() as u64,
                        timestamp: timestamp.clone(),
                        status: DiffStatus::Prepared,
                        worktree_branch: None,
                    },
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        "turn/completed" => {
            let turn = params.get("turn").cloned().unwrap_or(Value::Null);
            let id = turn
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(turn_id.as_str())
                .to_string();
            vec![StreamEvent::TurnCompleted {
                session_id: session_id.into(),
                turn_id: id,
                source,
                duration_ms: 0,
                timestamp,
            }]
        }
        _ => Vec::new(),
    }
}

/// -32001(busy) 지수 백오프 재시도 (200ms → 400ms → 800ms, 최대 3회).
pub async fn retry_on_busy<F, Fut, T>(
    endpoint: &str,
    operation: &str,
    mut attempt_fn: F,
    max_attempts: usize,
) -> Result<T, AppError>
where
    F: FnMut(usize) -> Fut,
    Fut: std::future::Future<Output = Result<T, AppError>>,
{
    let mut attempt = 0;
    loop {
        attempt += 1;
        match attempt_fn(attempt).await {
            Ok(value) => return Ok(value),
            Err(err) => {
                tracing::debug!(
                    target: "agy_orchestrator::codex",
                    "{operation} via {endpoint} failed (attempt {attempt}): {err}"
                );
                let busy = matches!(&err, AppError::RpcError { code: -32001, .. });
                if !busy || attempt >= max_attempts {
                    return Err(err);
                }
                let backoff_ms = 200_u64 * 2_u64.pow((attempt - 1) as u32);
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
        }
    }
}

/// turn/steer 요청 포맷(테스트/문서용).
pub fn steer_request(worker_id: &str, instruction: &str) -> serde_json::Value {
    json!({
        "method": "turn/steer",
        "params": {
            "threadId": worker_id,
            "input": [{ "type": "text", "text": instruction }]
        },
        "id": uuid::Uuid::new_v4().to_string()
    })
}

/// turn/interrupt 요청 포맷(테스트/문서용).
pub fn interrupt_request(worker_id: &str) -> serde_json::Value {
    json!({
        "method": "turn/interrupt",
        "params": { "threadId": worker_id },
        "id": uuid::Uuid::new_v4().to_string()
    })
}
