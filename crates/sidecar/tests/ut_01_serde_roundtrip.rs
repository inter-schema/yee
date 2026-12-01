#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use agy_orchestrator_sidecar::error::AppError;
use agy_orchestrator_sidecar::protocol::{
    AgentMode, ApprovalKind, ApprovalRequest, ApprovalStatus, ChatTurnItem, ChatTurnRole,
    CliBinaryId, CliHealthState, CliStatus, DiffArtifact, DiffStatus, EngineSource,
    EngineTokenMetrics, PermissionMode, SandboxMode, SendPromptOptions, SessionInfo,
    SimulateErrorKind, StreamEvent, TokenUsageSnapshot, ToolCallRecord, ToolCallStatus,
    WorkerSessionState, WorkerSessionStateStatus,
};

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn sample_cli_status() -> CliStatus {
    CliStatus {
        id: CliBinaryId::Agy,
        display_name: "Agy Orchestrator CLI".into(),
        command: "agy --version".into(),
        binary_path: Some("C:\\bin\\agy.exe".into()),
        version: Some("0.14.2".into()),
        health: CliHealthState::Healthy,
        latency_ms: Some(11),
        protocol: "JSON-RPC 2.0 / MCP Host".into(),
        fix_instruction: None,
    }
}

fn sample_session_info() -> SessionInfo {
    SessionInfo {
        session_id: "sess-abc".into(),
        mode: AgentMode::AgyCmd,
        workspace_path: "C:\\workspace".into(),
        git_branch: "main".into(),
        worktree_path: None,
        permission_mode: PermissionMode::Default,
        sandbox_mode: SandboxMode::WorkspaceWrite,
        created_at: now(),
    }
}

fn sample_send_prompt_options() -> SendPromptOptions {
    SendPromptOptions {
        permission_mode: PermissionMode::Default,
        sandbox_mode: SandboxMode::WorkspaceWrite,
        simulate_error_kind: Some(SimulateErrorKind::EofRpc),
    }
}

fn sample_tool_call_record() -> ToolCallRecord {
    ToolCallRecord {
        id: "tool-1".into(),
        source: EngineSource::Cmd,
        tool_name: "fs.read_workspace_file".into(),
        args_preview: r#"{"path":"src-tauri/src/ipc/commands.rs"}"#.into(),
        status: ToolCallStatus::Running,
        started_at: now(),
        duration_ms: Some(310),
        output_preview: Some("Read 118 lines".into()),
    }
}

fn sample_diff_artifact() -> DiffArtifact {
    DiffArtifact {
        id: "diff-1".into(),
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        file_path: "src-tauri/src/ipc/commands.rs".into(),
        unified_diff: "--- a\n+++ b".into(),
        additions: 7,
        deletions: 2,
        timestamp: now(),
        status: DiffStatus::Applied,
        worktree_branch: Some("codex/wt-84a".into()),
    }
}

fn sample_approval_request() -> ApprovalRequest {
    ApprovalRequest {
        id: "appr-1".into(),
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        kind: ApprovalKind::ExecCommand,
        summary: "Execute cargo check".into(),
        payload_preview: "cargo check --workspace".into(),
        timestamp: now(),
        status: ApprovalStatus::Pending,
        worktree_path: None,
        target_file: Some("src-tauri/Cargo.toml".into()),
    }
}

fn sample_worker_session_state() -> WorkerSessionState {
    WorkerSessionState {
        worker_id: "worker-codex-1".into(),
        engine: EngineSource::Codex,
        status: WorkerSessionStateStatus::Running,
        task_title: "Implement EOF-safe stdio supervisor".into(),
        protocol_label: "Codex JSON-RPC Worktree Server".into(),
        started_at: now(),
        worktree_path: Some("C:\\workspace\\.worktrees\\codex-wt-84a".into()),
        worktree_branch: Some("codex/wt-84a-ipc-supervisor".into()),
        latest_steering_note: None,
    }
}

fn sample_token_usage_snapshot() -> TokenUsageSnapshot {
    TokenUsageSnapshot {
        session_id: "sess-abc".into(),
        mode: AgentMode::AgyCodex,
        orchestrator: EngineTokenMetrics {
            engine: EngineSource::Agy,
            model_name: "agy-orchestrator-model".into(),
            input_tokens: 100,
            output_tokens: 50,
            cached_tokens: 10,
            tokens_per_sec: 10.0,
            estimated_cost_usd: 0.001,
            quota_used_percent: 0.5,
        },
        worker: Some(EngineTokenMetrics {
            engine: EngineSource::Codex,
            model_name: "codex-app-server-model".into(),
            input_tokens: 200,
            output_tokens: 70,
            cached_tokens: 20,
            tokens_per_sec: 20.0,
            estimated_cost_usd: 0.002,
            quota_used_percent: 1.0,
        }),
        total_session_cost_usd: 0.003,
        total_quota_limit_usd: 1.0,
        updated_at: now(),
    }
}

fn sample_chat_turn_item() -> ChatTurnItem {
    ChatTurnItem {
        id: "turn-1".into(),
        role: ChatTurnRole::User,
        source: EngineSource::Agy,
        text: "Audit src-tauri".into(),
        reasoning: "".into(),
        timestamp: now(),
        is_streaming: false,
        tools: vec![sample_tool_call_record()],
    }
}

fn sample_stream_event_text_delta() -> StreamEvent {
    StreamEvent::TextDelta {
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        turn_id: "turn-1".into(),
        delta: "Located missing specta macro".into(),
        timestamp: now(),
    }
}

fn sample_stream_event_reasoning_delta() -> StreamEvent {
    StreamEvent::ReasoningDelta {
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        turn_id: "turn-1".into(),
        delta: "Reasoning about ACP framing".into(),
        timestamp: now(),
    }
}

fn sample_stream_event_tool_started() -> StreamEvent {
    StreamEvent::ToolStarted {
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        tool: sample_tool_call_record(),
        timestamp: now(),
    }
}

fn sample_stream_event_tool_completed() -> StreamEvent {
    StreamEvent::ToolCompleted {
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        tool_id: "tool-1".into(),
        duration_ms: 310,
        output_preview: "Read 118 lines".into(),
        timestamp: now(),
    }
}

fn sample_stream_event_diff_ready() -> StreamEvent {
    StreamEvent::DiffReady {
        session_id: "sess-abc".into(),
        source: EngineSource::Cmd,
        artifact: sample_diff_artifact(),
        timestamp: now(),
    }
}

fn sample_stream_event_approval_required() -> StreamEvent {
    StreamEvent::ApprovalRequired {
        session_id: "sess-abc".into(),
        approval: sample_approval_request(),
        timestamp: now(),
    }
}

fn sample_stream_event_worker_spawned() -> StreamEvent {
    StreamEvent::WorkerSpawned {
        session_id: "sess-abc".into(),
        worker: sample_worker_session_state(),
        timestamp: now(),
    }
}

fn sample_stream_event_worker_event() -> StreamEvent {
    StreamEvent::WorkerEvent {
        session_id: "sess-abc".into(),
        worker_id: "worker-codex-1".into(),
        source: EngineSource::Codex,
        stage: "review/start".into(),
        detail: "Starting code review".into(),
        status: WorkerSessionStateStatus::Running,
        timestamp: now(),
    }
}

fn sample_stream_event_worker_completed() -> StreamEvent {
    StreamEvent::WorkerCompleted {
        session_id: "sess-abc".into(),
        worker_id: "worker-codex-1".into(),
        source: EngineSource::Codex,
        summary: "Review completed".into(),
        duration_ms: 1200,
        timestamp: now(),
    }
}

fn sample_stream_event_turn_completed() -> StreamEvent {
    StreamEvent::TurnCompleted {
        session_id: "sess-abc".into(),
        turn_id: "turn-1".into(),
        source: EngineSource::Cmd,
        duration_ms: 2000,
        timestamp: now(),
    }
}

fn sample_stream_event_usage_updated() -> StreamEvent {
    StreamEvent::UsageUpdated {
        session_id: "sess-abc".into(),
        usage: sample_token_usage_snapshot(),
        timestamp: now(),
    }
}

fn sample_stream_event_error() -> StreamEvent {
    StreamEvent::Error {
        session_id: "sess-abc".into(),
        error: AppError::RpcError {
            code: -32099,
            endpoint: "cmd://acp/stdio".into(),
            detail: "Unexpected EOF".into(),
            message: "Worker stdio transport encountered unexpected EOF".into(),
            timestamp: now(),
        },
        timestamp: now(),
    }
}

fn roundtrip_json<T: serde::Serialize + serde::de::DeserializeOwned + std::fmt::Debug>(
    value: &T,
) -> T {
    let json = serde_json::to_string(value).expect("serialization failed");
    serde_json::from_str(&json).expect("deserialization failed")
}

#[test]
fn ut_01_app_error_all_variants_roundtrip() {
    let error = AppError::BinaryNotFound {
        binary: CliBinaryId::Codex,
        searched_paths: vec!["C:\\codex\\codex.exe".into()],
        fix_command: "winget install OpenAI.CodexCLI".into(),
        message: "Codex binary not found".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::BinaryNotFound { .. }));

    let error = AppError::ProcessCrashed {
        process_name: "codex.exe".into(),
        exit_code: 101,
        stderr_tail: "thread panicked".into(),
        message: "Process exited with code 101".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::ProcessCrashed { .. }));

    let error = AppError::RpcError {
        code: -32099,
        endpoint: "cmd://acp/stdio".into(),
        detail: "Unexpected EOF".into(),
        message: "EOF on stdio".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::RpcError { .. }));

    let error = AppError::Timeout {
        operation: "send_prompt".into(),
        timeout_ms: 5000,
        message: "send_prompt timed out".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::Timeout { .. }));

    let error = AppError::Cancelled {
        target_id: "turn-1".into(),
        reason: "user cancel".into(),
        message: "Turn cancelled".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::Cancelled { .. }));

    let error = AppError::PermissionDenied {
        action: "apply_patch".into(),
        policy_mode: PermissionMode::Default,
        message: "Permission denied".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::PermissionDenied { .. }));

    let error = AppError::Unknown {
        raw_detail: "unrecognized".into(),
        message: "Unknown error".into(),
        timestamp: now(),
    };
    let r = roundtrip_json(&error);
    assert!(matches!(r, AppError::Unknown { .. }));
}

#[test]
fn ut_01_stream_event_all_variants_roundtrip() {
    let events: Vec<StreamEvent> = vec![
        sample_stream_event_text_delta(),
        sample_stream_event_reasoning_delta(),
        sample_stream_event_tool_started(),
        sample_stream_event_tool_completed(),
        sample_stream_event_diff_ready(),
        sample_stream_event_approval_required(),
        sample_stream_event_worker_spawned(),
        sample_stream_event_worker_event(),
        sample_stream_event_worker_completed(),
        sample_stream_event_turn_completed(),
        sample_stream_event_usage_updated(),
        sample_stream_event_error(),
    ];
    for event in &events {
        let r = roundtrip_json(event);
        let serialized = serde_json::to_string(event).expect("serialization failed");
        let reserialized = serde_json::to_string(&r).expect("reserialization failed");
        assert_eq!(serialized, reserialized);
    }
}

#[test]
fn ut_01_dto_types_roundtrip() {
    let cli = sample_cli_status();
    let r = roundtrip_json(&cli);
    assert_eq!(r.id, cli.id);

    let session = sample_session_info();
    let r = roundtrip_json(&session);
    assert_eq!(r.session_id, session.session_id);

    let options = sample_send_prompt_options();
    let r = roundtrip_json(&options);
    assert!(matches!(
        r.simulate_error_kind,
        Some(SimulateErrorKind::EofRpc)
    ));

    let tool = sample_tool_call_record();
    let r = roundtrip_json(&tool);
    assert_eq!(r.id, tool.id);

    let artifact = sample_diff_artifact();
    let r = roundtrip_json(&artifact);
    assert_eq!(r.id, artifact.id);

    let approval = sample_approval_request();
    let r = roundtrip_json(&approval);
    assert_eq!(r.id, approval.id);

    let worker = sample_worker_session_state();
    let r = roundtrip_json(&worker);
    assert_eq!(r.worker_id, worker.worker_id);

    let usage = sample_token_usage_snapshot();
    let r = roundtrip_json(&usage);
    assert_eq!(r.session_id, usage.session_id);

    let turn = sample_chat_turn_item();
    let r = roundtrip_json(&turn);
    assert_eq!(r.id, turn.id);
}

#[test]
fn ut_01_agent_mode_kebab_roundtrip() {
    let mode = AgentMode::CommandCode;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"command-code\"");
    let r: AgentMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);

    let mode = AgentMode::AgyCmd;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"agy-cmd\"");
    let r: AgentMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);

    let mode = AgentMode::AgyCodex;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"agy-codex\"");
    let r: AgentMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);
}

#[test]
fn ut_01_permission_mode_kebab_roundtrip() {
    let mode = PermissionMode::Default;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"default\"");
    let r: PermissionMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);

    let mode = PermissionMode::Bypass;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"bypass\"");
    let r: PermissionMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);
}

#[test]
fn ut_01_sandbox_mode_kebab_roundtrip() {
    let mode = SandboxMode::ReadOnly;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"read-only\"");
    let r: SandboxMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);

    let mode = SandboxMode::WorkspaceWrite;
    let json = serde_json::to_string(&mode).expect("serialization failed");
    assert_eq!(json, "\"workspace-write\"");
    let r: SandboxMode = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, mode);
}

#[test]
fn ut_01_engine_source_lowercase_roundtrip() {
    let source = EngineSource::Agy;
    let json = serde_json::to_string(&source).expect("serialization failed");
    assert_eq!(json, "\"agy\"");
    let r: EngineSource = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, source);

    let source = EngineSource::Cmd;
    let json = serde_json::to_string(&source).expect("serialization failed");
    assert_eq!(json, "\"cmd\"");
    let r: EngineSource = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, source);

    let source = EngineSource::Codex;
    let json = serde_json::to_string(&source).expect("serialization failed");
    assert_eq!(json, "\"codex\"");
    let r: EngineSource = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(r, source);
}
