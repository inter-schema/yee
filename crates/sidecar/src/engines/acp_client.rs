//! Agent Client Protocol(ACP) v1 stdio 클라이언트 (agy acp / cmdc acp 공용).
//!
//! 프로토콜: NDJSON JSON-RPC 2.0. 클라이언트가 `initialize` → `session/new` 를 수행하고,
//! `session/prompt` 로 턴을 시작한다. 에이전트는 `session/update` 알림으로 스트림을 보내고,
//! `session/request_permission` 요청으로 사용자 승인을 요구한다.
//! 자세한 스키마: https://agentclientprotocol.com/protocol/v1/schema

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::error::AppError;
use crate::protocol::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, ApprovalStatus, DiffArtifact, DiffStatus,
    EngineSource, StreamEvent, ToolCallRecord, ToolCallStatus, WorkerSessionStateStatus,
};

use super::jsonrpc::{rpc_error, JsonRpcClient, Responder};
use super::{resolve_workspace_file, EngineBridge, PolicyResolution};

pub struct AcpConnection {
    rpc: Arc<JsonRpcClient>,
    pub workspace_path: PathBuf,
    pub binary_path: PathBuf,
    bridge: EngineBridge,
}

impl AcpConnection {
    /// `<binary> acp` 를 스폰하고 initialize 핸드셰이크를 완료한다.
    pub async fn connect(
        binary_path: PathBuf,
        workspace_path: PathBuf,
        bridge: EngineBridge,
    ) -> Result<Arc<Self>, AppError> {
        let endpoint = format!("{}://acp/stdio", binary_path.display());
        let rpc = JsonRpcClient::spawn(
            &binary_path,
            &["acp".to_string()],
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
                    "ACP 에이전트 stdio 프로세스가 예기치 않게 종료(EOF)되었습니다.",
                ),
                timestamp: eof_bridge.timestamp(),
            });
        }));

        let notification_bridge = bridge.clone();
        rpc.set_notification_handler(Arc::new(move |method, params| {
            if method != "session/update" {
                return;
            }
            extract_acp_usage(&notification_bridge, &params);
            let turn_id = notification_bridge.turn_id();
            for event in map_session_update(
                &notification_bridge.app_session_id,
                notification_bridge.source,
                &turn_id,
                &params,
            ) {
                notification_bridge.send(event);
            }
        }));

        let request_bridge = bridge.clone();
        rpc.set_request_handler(Arc::new(move |id, method, params, responder| {
            handle_server_request(request_bridge.clone(), id, method, params, responder);
        }));

        rpc.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {
                    "name": "agy-multi-agent-orchestrator",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": false },
                    "terminal": false
                }
            }),
        )
        .await?;

        Ok(Arc::new(Self {
            rpc,
            workspace_path,
            binary_path,
            bridge,
        }))
    }

    pub fn source(&self) -> EngineSource {
        self.bridge.source
    }

    /// session/new: 이 연결에서 새 대화 세션을 연다(Agy 모드는 로컬 MCP 브리지를 주입).
    pub async fn new_session(&self, mcp_servers: Value) -> Result<String, AppError> {
        let result = self
            .rpc
            .request(
                "session/new",
                json!({
                    "cwd": self.workspace_path.to_string_lossy(),
                    "mcpServers": mcp_servers
                }),
            )
            .await?;

        result
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                rpc_error(
                    -32603,
                    self.rpc.endpoint(),
                    "session/new response missing sessionId",
                    "ACP agent returned no session id",
                )
            })
    }

    /// session/load: 재연결 후 기존 세션을 복원한다(에이전트가 지원할 때).
    pub async fn load_session(&self, acp_session_id: &str) -> Result<(), AppError> {
        self.rpc
            .request(
                "session/load",
                json!({
                    "sessionId": acp_session_id,
                    "cwd": self.workspace_path.to_string_lossy(),
                    "mcpServers": []
                }),
            )
            .await?;
        Ok(())
    }

    /// session/prompt: 턴이 끝날 때까지 대기하고 stopReason 을 돌려준다.
    pub async fn prompt(&self, acp_session_id: &str, text: &str) -> Result<String, AppError> {
        let result = self
            .rpc
            .request(
                "session/prompt",
                json!({
                    "sessionId": acp_session_id,
                    "prompt": [{ "type": "text", "text": text }]
                }),
            )
            .await?;
        extract_acp_usage(&self.bridge, &result);
        Ok(result
            .get("stopReason")
            .and_then(Value::as_str)
            .unwrap_or("end_turn")
            .to_string())
    }

    /// session/cancel: 진행 중인 턴을 중단하고 로컬 대기 요청도 즉시 해제한다.
    pub async fn cancel(&self, acp_session_id: &str) -> Result<(), AppError> {
        self.rpc.cancel_pending("session cancelled");
        self.rpc
            .notify("session/cancel", json!({ "sessionId": acp_session_id }))
            .await
    }

    pub fn bridge(&self) -> &EngineBridge {
        &self.bridge
    }
}

fn extract_acp_usage(bridge: &EngineBridge, payload: &Value) {
    let usage = payload
        .get("usage")
        .or_else(|| payload.get("update").and_then(|u| u.get("usage")));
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
        .get("cachedReadTokens")
        .or_else(|| usage.get("cachedTokens"))
        .or_else(|| usage.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let model = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(match bridge.source {
            EngineSource::Agy => "agy-acp",
            EngineSource::Cmd => "cmdc-acp",
            EngineSource::Codex => "codex",
        });
    bridge.record_usage(model, input, output, cached);
}

fn handle_server_request(
    bridge: EngineBridge,
    id: Value,
    method: String,
    params: Value,
    responder: Responder,
) {
    match method.as_str() {
        "session/request_permission" => {
            let approval_id = format!("appr-{}", uuid::Uuid::new_v4());
            let tool_call = params.get("toolCall").cloned().unwrap_or(Value::Null);
            let title = tool_call
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("도구 실행 권한 요청")
                .to_string();
            let kind = match tool_call.get("kind").and_then(Value::as_str) {
                Some("execute") => ApprovalKind::ExecCommand,
                Some("edit") | Some("delete") | Some("move") | Some("write") => {
                    ApprovalKind::ApplyPatch
                }
                _ => ApprovalKind::Unknown,
            };
            let payload_preview = serde_json::to_string(&tool_call).unwrap_or_default();
            let target_file = tool_call
                .get("locations")
                .and_then(Value::as_array)
                .and_then(|locations| locations.first())
                .and_then(|loc| loc.get("path"))
                .and_then(Value::as_str)
                .map(str::to_string);

            let options = params
                .get("options")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let allow_option = pick_option(&options, true);
            let deny_option = pick_option(&options, false);

            match bridge.resolve_approval_policy(kind) {
                PolicyResolution::Deny => {
                    let policy_mode = bridge.permission_mode();
                    bridge.send(StreamEvent::Error {
                        session_id: bridge.app_session_id.clone(),
                        error: AppError::PermissionDenied {
                            action: title.clone(),
                            policy_mode,
                            message: format!(
                                "읽기 전용(plan/strict) 모드에서 차단되었습니다: {title}"
                            ),
                            timestamp: bridge.timestamp(),
                        },
                        timestamp: bridge.timestamp(),
                    });
                    tokio::spawn(async move {
                        let outcome = match deny_option {
                            Some(option_id) => json!({
                                "outcome": { "outcome": "selected", "optionId": option_id }
                            }),
                            None => json!({ "outcome": { "outcome": "cancelled" } }),
                        };
                        responder.result(id, outcome).await;
                    });
                    return;
                }
                PolicyResolution::Allow => {
                    bridge.send(StreamEvent::WorkerEvent {
                        session_id: bridge.app_session_id.clone(),
                        worker_id: String::new(),
                        source: bridge.source,
                        stage: "auto_approved".into(),
                        detail: format!("권한 정책에 의해 자동 승인됨: {title}"),
                        status: WorkerSessionStateStatus::Running,
                        timestamp: bridge.timestamp(),
                    });
                    tokio::spawn(async move {
                        let outcome = match allow_option {
                            Some(option_id) => json!({
                                "outcome": { "outcome": "selected", "optionId": option_id }
                            }),
                            None => json!({ "outcome": { "outcome": "cancelled" } }),
                        };
                        responder.result(id, outcome).await;
                    });
                    return;
                }
                PolicyResolution::Ask => {}
            }

            let approval = ApprovalRequest {
                id: approval_id,
                session_id: bridge.app_session_id.clone(),
                source: bridge.source,
                kind,
                summary: title,
                payload_preview,
                timestamp: bridge.timestamp(),
                status: ApprovalStatus::Pending,
                worktree_path: Some(bridge.workspace_path.to_string_lossy().into_owned()),
                target_file,
            };

            let observer = bridge.approvals.register(approval.clone());
            bridge.send(StreamEvent::ApprovalRequired {
                session_id: bridge.app_session_id.clone(),
                approval,
                timestamp: bridge.timestamp(),
            });

            tokio::spawn(async move {
                // 사용자가 응답하지 않고 세션이 닫히면 Deny 로 마감된다.
                let decision = observer.await.unwrap_or(ApprovalDecision::Deny);
                let outcome = match decision {
                    ApprovalDecision::Allow => match allow_option {
                        Some(option_id) => json!({
                            "outcome": { "outcome": "selected", "optionId": option_id }
                        }),
                        None => json!({ "outcome": { "outcome": "cancelled" } }),
                    },
                    ApprovalDecision::Deny => match deny_option {
                        Some(option_id) => json!({
                            "outcome": { "outcome": "selected", "optionId": option_id }
                        }),
                        None => json!({ "outcome": { "outcome": "cancelled" } }),
                    },
                };
                responder.result(id, outcome).await;
            });
        }
        "fs/read_text_file" => {
            let requested = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            match resolve_workspace_file(
                &bridge.workspace_path,
                requested,
                bridge.permission_mode(),
            ) {
                Ok(confined) => match std::fs::read_to_string(&confined) {
                    Ok(content) => {
                        tokio::spawn(async move {
                            responder.result(id, json!({ "content": content })).await;
                        });
                    }
                    Err(err) => {
                        tokio::spawn(async move {
                            responder
                                .error(id, -32603, &format!("failed to read file: {err}"))
                                .await;
                        });
                    }
                },
                Err(err) => {
                    let msg = err.user_message().to_string();
                    bridge.send(StreamEvent::Error {
                        session_id: bridge.app_session_id.clone(),
                        error: err,
                        timestamp: bridge.timestamp(),
                    });
                    tokio::spawn(async move {
                        responder.error(id, -32602, &msg).await;
                    });
                }
            }
        }
        _ => {
            tokio::spawn(async move {
                responder.error(id, -32601, "method not supported").await;
            });
        }
    }
}

fn pick_option(options: &[Value], allow: bool) -> Option<String> {
    options
        .iter()
        .find(|option| {
            let kind = option
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if allow {
                kind.starts_with("allow")
            } else {
                kind.starts_with("reject")
            }
        })
        .and_then(|option| option.get("optionId").and_then(Value::as_str))
        .map(str::to_string)
}

/// `session/update` 알림을 StreamEvent 목록으로 변환한다(순수 함수, 테스트 가능).
pub fn map_session_update(
    session_id: &str,
    source: EngineSource,
    turn_id: &str,
    params: &Value,
) -> Vec<StreamEvent> {
    let timestamp = chrono::Utc::now().to_rfc3339();
    let update = params.get("update").cloned().unwrap_or(Value::Null);
    let update_kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or_default();

    match update_kind {
        "agent_message_chunk" => content_text(update.get("content"))
            .map(|delta| {
                vec![StreamEvent::TextDelta {
                    session_id: session_id.into(),
                    source,
                    turn_id: turn_id.into(),
                    delta,
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        "agent_thought_chunk" => content_text(update.get("content"))
            .map(|delta| {
                vec![StreamEvent::ReasoningDelta {
                    session_id: session_id.into(),
                    source,
                    turn_id: turn_id.into(),
                    delta,
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        "tool_call" | "tool_call_update" => {
            let tool_id = update
                .get("toolCallId")
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let title = update
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("tool call")
                .to_string();
            let status_raw = update
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending");
            let status = map_tool_status(status_raw);

            let mut events = Vec::new();
            if update_kind == "tool_call" {
                events.push(StreamEvent::ToolStarted {
                    session_id: session_id.into(),
                    source,
                    tool: ToolCallRecord {
                        id: tool_id.clone(),
                        source,
                        tool_name: title,
                        args_preview: update
                            .get("rawInput")
                            .map(|raw| raw.to_string())
                            .unwrap_or_default(),
                        status,
                        started_at: timestamp.clone(),
                        duration_ms: None,
                        output_preview: None,
                    },
                    timestamp: timestamp.clone(),
                });
            }

            if matches!(status, ToolCallStatus::Completed | ToolCallStatus::Failed) {
                events.push(StreamEvent::ToolCompleted {
                    session_id: session_id.into(),
                    source,
                    tool_id,
                    duration_ms: 0,
                    output_preview: tool_output_preview(&update),
                    timestamp: timestamp.clone(),
                });
            }

            if let Some(diff) = diff_from_update(session_id, source, &update, &timestamp) {
                events.push(diff);
            }
            events
        }
        "plan" => update
            .get("entries")
            .map(|entries| {
                vec![StreamEvent::ReasoningDelta {
                    session_id: session_id.into(),
                    source,
                    turn_id: turn_id.into(),
                    delta: format!("\n[plan] {}\n", entries),
                    timestamp,
                }]
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn content_text(content: Option<&Value>) -> Option<String> {
    let content = content?;
    if let Some(text) = content.get("text").and_then(Value::as_str) {
        return Some(text.to_string());
    }
    content.as_array().and_then(|items| {
        let joined: String = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if joined.is_empty() {
            None
        } else {
            Some(joined)
        }
    })
}

fn map_tool_status(status: &str) -> ToolCallStatus {
    match status {
        "completed" => ToolCallStatus::Completed,
        "failed" => ToolCallStatus::Failed,
        "cancelled" => ToolCallStatus::Cancelled,
        _ => ToolCallStatus::Running,
    }
}

fn tool_output_preview(update: &Value) -> String {
    let content = update.get("content");
    if let Some(text) = content
        .and_then(|value| value.get("text"))
        .and_then(Value::as_str)
    {
        return text.to_string();
    }
    if let Some(items) = content.and_then(Value::as_array) {
        let joined: String = items
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .collect();
        if !joined.is_empty() {
            return joined;
        }
    }
    update
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("completed")
        .to_string()
}

/// 줄 번호 위치 정보 없이 합성된 가짜 `@@ -1,N +1,M @@` 패치 헤더를 생성하지 않는다.
/// 실제 unified diff 가 전달된 경우 그대로 사용하고, 그렇지 않으면 명시적인 전/후 텍스트 비교 형식을 만든다.
pub fn format_non_patch_comparison(path: &str, old_text: &str, new_text: &str) -> String {
    if new_text.starts_with("diff --git") || new_text.starts_with("@@ ") {
        return new_text.to_string();
    }
    let removed = old_text
        .lines()
        .map(|line| format!("- {line}\n"))
        .collect::<String>();
    let added = new_text
        .lines()
        .map(|line| format!("+ {line}\n"))
        .collect::<String>();
    format!("=== Text Comparison (line offsets unavailable): {path} ===\n[Before]\n{removed}[After]\n{added}")
}

fn diff_from_update(
    session_id: &str,
    source: EngineSource,
    update: &Value,
    timestamp: &str,
) -> Option<StreamEvent> {
    let items = update.get("content")?.as_array()?;
    for item in items {
        if item.get("type").and_then(Value::as_str) != Some("diff") {
            continue;
        }
        let path = item
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("workspace");
        let old_text = item.get("oldText").and_then(Value::as_str).unwrap_or("");
        let new_text = item.get("newText").and_then(Value::as_str).unwrap_or("");
        let unified_diff = format_non_patch_comparison(path, old_text, new_text);
        return Some(StreamEvent::DiffReady {
            session_id: session_id.into(),
            source,
            artifact: DiffArtifact {
                id: format!("diff-{}", uuid::Uuid::new_v4()),
                session_id: session_id.into(),
                source,
                file_path: path.to_string(),
                unified_diff,
                additions: new_text.lines().count() as u64,
                deletions: old_text.lines().count() as u64,
                timestamp: timestamp.to_string(),
                status: DiffStatus::Applied,
                worktree_branch: None,
            },
            timestamp: timestamp.to_string(),
        });
    }
    None
}
