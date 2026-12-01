//! 오케스트레이터 런타임 상태 (Tauri 의존성 완전 제거).
//!
//! - SessionCell 의 orchestrator(ACP) 와 worker(Codex/CmdC) 슬롯 분리
//! - PermissionMode / SandboxMode 정책 실시간 전파 및 강제
//! - Worktree 추적 및 세션 종료/전체 종료 시 자동 정리
//! - 턴 태스크 중단 핸들 + 취소 셋으로 중복 TurnCompleted 방지
//! - 승인 스냅샷 재동기화 및 실측 토큰 사용량만 발행

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::sync::{broadcast, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

use crate::engines::acp_client::AcpConnection;
use crate::engines::approvals::ApprovalGate;
use crate::engines::codex_broker::CodexConnection;
use crate::engines::{ensure_workspace, resolve_binary, EmitFn, EngineBridge, UsageFn};
use crate::error::AppError;
use crate::mcp::bridge_server::{self, BridgeBackend, BridgeFuture, McpBridgeRunner};
use crate::process::worktree;
use crate::protocol::{
    AgentMode, ApprovalDecision, ApprovalKind, ApprovalRequest, ApprovalStatus, CreateSessionInput,
    EngineSource, EngineTokenMetrics, PermissionMode, SandboxMode, SendPromptOptions, SessionInfo,
    SimulateErrorKind, StreamEvent, TokenUsageSnapshot, WorkerSessionState,
    WorkerSessionStateStatus,
};

struct AcpHandle {
    connection: Arc<AcpConnection>,
    acp_session_id: String,
}

enum WorkerEngine {
    Codex(Arc<CodexConnection>),
    CmdAcp(AcpHandle),
}

#[derive(Default)]
struct WorkerCapture {
    source: Option<EngineSource>,
    text: String,
    done: bool,
}

#[derive(Clone, Default)]
struct RecordedUsage {
    orchestrator: Option<EngineTokenMetrics>,
    worker: Option<EngineTokenMetrics>,
}

/// 앱 세션 하나의 런타임 상태.
/// orchestrator 와 worker 를 독립 슬롯으로 분리해 동시 생존·스트리밍·중단·정리를 보장한다.
pub struct SessionCell {
    pub info: SessionInfo,
    permission_mode: StdMutex<PermissionMode>,
    sandbox_mode: StdMutex<SandboxMode>,
    orchestrator: Mutex<Option<AcpHandle>>,
    worker_engine: Mutex<Option<WorkerEngine>>,
    worker_state: Mutex<Option<WorkerSessionState>>,
    worktrees: Mutex<Vec<(PathBuf, PathBuf, String)>>,
    orchestrator_turn: Mutex<Option<String>>,
    worker_turn: Mutex<Option<String>>,
    active_turn_task: Mutex<Option<JoinHandle<()>>>,
    cancelled_turns: StdMutex<HashSet<String>>,
    capture: StdMutex<WorkerCapture>,
    capture_notify: Notify,
    usage: StdMutex<RecordedUsage>,
}

impl SessionCell {
    fn new(info: SessionInfo) -> Self {
        let perm = info.permission_mode;
        let sandbox = info.sandbox_mode;
        Self {
            info,
            permission_mode: StdMutex::new(perm),
            sandbox_mode: StdMutex::new(sandbox),
            orchestrator: Mutex::new(None),
            worker_engine: Mutex::new(None),
            worker_state: Mutex::new(None),
            worktrees: Mutex::new(Vec::new()),
            orchestrator_turn: Mutex::new(None),
            worker_turn: Mutex::new(None),
            active_turn_task: Mutex::new(None),
            cancelled_turns: StdMutex::new(HashSet::new()),
            capture: StdMutex::new(WorkerCapture::default()),
            capture_notify: Notify::new(),
            usage: StdMutex::new(RecordedUsage::default()),
        }
    }

    fn policy(&self) -> (PermissionMode, SandboxMode) {
        let perm = match self.permission_mode.lock() {
            Ok(g) => *g,
            Err(p) => *p.into_inner(),
        };
        let sandbox = match self.sandbox_mode.lock() {
            Ok(g) => *g,
            Err(p) => *p.into_inner(),
        };
        (perm, sandbox)
    }

    fn set_policy(&self, perm: PermissionMode, sandbox: SandboxMode) {
        match self.permission_mode.lock() {
            Ok(mut g) => *g = perm,
            Err(p) => *p.into_inner() = perm,
        }
        match self.sandbox_mode.lock() {
            Ok(mut g) => *g = sandbox,
            Err(p) => *p.into_inner() = sandbox,
        }
    }

    fn record_usage(&self, is_worker: bool, metrics: EngineTokenMetrics) {
        let mut guard = match self.usage.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if is_worker {
            guard.worker = Some(metrics);
        } else {
            guard.orchestrator = Some(metrics);
        }
    }

    fn clear_turn_usage(&self) {
        let mut guard = match self.usage.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.orchestrator = None;
        guard.worker = None;
    }

    fn take_usage(&self) -> RecordedUsage {
        let mut guard = match self.usage.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        std::mem::take(&mut *guard)
    }

    fn mark_turn_cancelled(&self, turn_id: &str) {
        if turn_id.is_empty() {
            return;
        }
        let mut guard = match self.cancelled_turns.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.insert(turn_id.to_string());
    }

    fn is_turn_cancelled(&self, turn_id: &str) -> bool {
        if turn_id.is_empty() {
            return false;
        }
        let guard = match self.cancelled_turns.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.contains(turn_id)
    }

    async fn set_orchestrator_turn(&self, turn_id: String) {
        *self.orchestrator_turn.lock().await = Some(turn_id);
    }

    async fn orchestrator_turn(&self) -> Option<String> {
        self.orchestrator_turn.lock().await.clone()
    }

    async fn set_worker_turn(&self, turn_id: String) {
        *self.worker_turn.lock().await = Some(turn_id);
    }

    async fn worker_turn(&self) -> Option<String> {
        self.worker_turn.lock().await.clone()
    }

    fn begin_worker_capture(&self, source: EngineSource) {
        let mut guard = match self.capture.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.source = Some(source);
        guard.text.clear();
        guard.done = false;
    }

    fn observe(&self, event: &StreamEvent) {
        let mut notify = false;
        {
            let mut guard = match self.capture.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            let expected = guard.source;
            match event {
                StreamEvent::TextDelta { source, delta, .. } if Some(*source) == expected => {
                    guard.text.push_str(delta);
                }
                StreamEvent::TurnCompleted { source, .. } if Some(*source) == expected => {
                    guard.done = true;
                    notify = true;
                }
                _ => {}
            }
        }
        if notify {
            self.capture_notify.notify_waiters();
        }
    }

    async fn wait_worker_capture(&self, operation: &str) -> Result<String, AppError> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(900);
        loop {
            {
                let guard = match self.capture.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if guard.done {
                    return Ok(guard.text.clone());
                }
            }

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(AppError::Timeout {
                    operation: operation.into(),
                    timeout_ms: 900_000,
                    message: format!("{operation} 작업이 제한 시간(15분) 안에 끝나지 않았습니다."),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
            }
            let wait = remaining.min(Duration::from_millis(200));
            let _ = tokio::time::timeout(wait, self.capture_notify.notified()).await;
        }
    }

    async fn cleanup_worktrees(&self) {
        let items: Vec<_> = {
            let mut guard = self.worktrees.lock().await;
            std::mem::take(&mut *guard)
        };
        for (root, wt_path, branch) in items {
            let branch_opt = (!branch.is_empty()).then_some(branch.as_str());
            if let Err(err) =
                worktree::remove_worktree_with_branch(&root, &wt_path, branch_opt).await
            {
                tracing::warn!(
                    target: "agy_sidecar::worktree",
                    "failed to remove worktree {}: {err}",
                    wt_path.display()
                );
            }
        }
    }
}

pub struct OrchestratorState {
    events_tx: broadcast::Sender<StreamEvent>,
    sessions: RwLock<HashMap<String, Arc<SessionCell>>>,
    pub approvals: Arc<ApprovalGate>,
    bridge_port: u16,
    bridge: StdMutex<Option<McpBridgeRunner>>,
    bridge_slot: Arc<OnceLock<Weak<OrchestratorState>>>,
}

impl OrchestratorState {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(2048);
        let bridge_slot = Arc::new(OnceLock::new());
        let backend: Arc<dyn BridgeBackend> = Arc::new(StateBridge {
            state: Arc::clone(&bridge_slot),
        });
        let (bridge, bridge_port) = match bridge_server::bind(backend) {
            Ok(runner) => {
                let port = runner.port();
                (Some(runner), port)
            }
            Err(err) => {
                tracing::warn!(target: "agy_sidecar::mcp", "MCP bridge bind failed: {err}");
                (None, 0)
            }
        };

        Self {
            events_tx,
            sessions: RwLock::new(HashMap::new()),
            approvals: Arc::new(ApprovalGate::new()),
            bridge_port,
            bridge: StdMutex::new(bridge),
            bridge_slot,
        }
    }

    /// Arc 생성 직후 1회 호출: 로컬 MCP 브리지 러너를 Tokio 런타임에 올린다.
    pub fn attach(self: &Arc<Self>) {
        let _ = self.bridge_slot.set(Arc::downgrade(self));
        let runner = match self.bridge.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(runner) = runner {
            tokio::spawn(runner.run());
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<StreamEvent> {
        self.events_tx.subscribe()
    }

    pub fn pending_approval_events(&self, session_id: Option<&str>) -> Vec<StreamEvent> {
        let now = chrono::Utc::now().to_rfc3339();
        self.approvals
            .pending_requests(session_id)
            .into_iter()
            .map(|approval| StreamEvent::ApprovalRequired {
                session_id: approval.session_id.clone(),
                approval,
                timestamp: now.clone(),
            })
            .collect()
    }

    pub fn bridge_port(&self) -> u16 {
        self.bridge_port
    }

    pub fn bridge_url(&self, session_id: &str) -> Option<String> {
        (self.bridge_port != 0)
            .then(|| format!("http://127.0.0.1:{}/s/{}/mcp", self.bridge_port, session_id))
    }

    pub fn emit(&self, event: StreamEvent) {
        let _ = self.events_tx.send(event);
    }

    fn emit_fn(&self) -> EmitFn {
        let tx = self.events_tx.clone();
        Arc::new(move |event: StreamEvent| {
            let _ = tx.send(event);
        })
    }

    fn emit_for(&self, cell: &Arc<SessionCell>) -> EmitFn {
        let tx = self.events_tx.clone();
        let cell = Arc::clone(cell);
        Arc::new(move |event: StreamEvent| {
            cell.observe(&event);
            let _ = tx.send(event);
        })
    }

    fn usage_fn(cell: &Arc<SessionCell>, is_worker: bool) -> UsageFn {
        let cell = Arc::clone(cell);
        Arc::new(move |engine, model_name, input_tokens, output_tokens, cached_tokens| {
            cell.record_usage(
                is_worker,
                EngineTokenMetrics {
                    engine,
                    model_name,
                    input_tokens,
                    output_tokens,
                    cached_tokens,
                    tokens_per_sec: 0.0,
                    estimated_cost_usd: 0.0,
                    quota_used_percent: 0.0,
                },
            );
        })
    }

    async fn cell(&self, session_id: &str) -> Result<Arc<SessionCell>, AppError> {
        self.sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppError::Unknown {
                raw_detail: format!("session not found: {session_id}"),
                message: "세션을 찾을 수 없습니다. 워크스페이스를 다시 선택하세요.".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })
    }

    pub async fn list_sessions(&self) -> Vec<SessionInfo> {
        self.sessions
            .read()
            .await
            .values()
            .map(|c| c.info.clone())
            .collect()
    }

    pub async fn create_session(&self, input: CreateSessionInput) -> Result<SessionInfo, AppError> {
        let workspace = ensure_workspace(&input.workspace_path)?;

        let mut hasher = <sha2::Sha256 as sha2::Digest>::new();
        sha2::Digest::update(
            &mut hasher,
            chrono::Utc::now()
                .timestamp_nanos_opt()
                .unwrap_or_default()
                .to_le_bytes(),
        );
        sha2::Digest::update(&mut hasher, uuid::Uuid::new_v4().as_bytes());
        let id = format!("sess-{}", hex::encode(sha2::Digest::finalize(hasher)));

        let session = SessionInfo {
            session_id: id.clone(),
            mode: input.mode,
            workspace_path: workspace.to_string_lossy().into_owned(),
            git_branch: detect_git_branch(&workspace).await,
            worktree_path: None,
            permission_mode: input.permission_mode,
            sandbox_mode: input.sandbox_mode,
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        self.sessions
            .write()
            .await
            .insert(id, Arc::new(SessionCell::new(session.clone())));
        Ok(session)
    }

    async fn teardown_cell(&self, cell: Arc<SessionCell>) {
        self.approvals.deny_session(&cell.info.session_id);
        if let Some(handle) = cell.active_turn_task.lock().await.take() {
            handle.abort();
        }
        *cell.worker_engine.lock().await = None;
        *cell.orchestrator.lock().await = None;
        cell.cleanup_worktrees().await;
    }

    pub async fn close_session(&self, session_id: String) -> Result<(), AppError> {
        let removed = self.sessions.write().await.remove(&session_id);
        if let Some(cell) = removed {
            self.teardown_cell(cell).await;
        }
        Ok(())
    }

    pub async fn close_all_sessions(&self) {
        let drained: Vec<Arc<SessionCell>> = {
            let mut guard = self.sessions.write().await;
            guard.drain().map(|(_, cell)| cell).collect()
        };
        self.approvals.deny_all();
        for cell in drained {
            self.teardown_cell(cell).await;
        }
    }

    pub async fn send_prompt(
        self: &Arc<Self>,
        session_id: String,
        prompt: String,
        options: SendPromptOptions,
    ) -> Result<String, AppError> {
        let cell = self.cell(&session_id).await?;
        let turn_id = format!("turn-{}", uuid::Uuid::new_v4());
        cell.set_orchestrator_turn(turn_id.clone()).await;
        cell.set_policy(options.permission_mode, options.sandbox_mode);
        cell.clear_turn_usage();

        // 현재 살아있는 브리지에도 최신 권한·샌드박스 정책 즉시 반영
        if let Some(orch) = cell.orchestrator.lock().await.as_ref() {
            orch.connection
                .bridge()
                .set_policy(options.permission_mode, options.sandbox_mode);
        }
        if let Some(worker) = cell.worker_engine.lock().await.as_ref() {
            match worker {
                WorkerEngine::Codex(conn) => {
                    conn.bridge()
                        .set_policy(options.permission_mode, options.sandbox_mode);
                }
                WorkerEngine::CmdAcp(handle) => {
                    handle
                        .connection
                        .bridge()
                        .set_policy(options.permission_mode, options.sandbox_mode);
                }
            }
        }

        if let Some(kind) = options.simulate_error_kind.clone() {
            self.emit_simulated_fault(&session_id, kind);
            return Ok(turn_id);
        }

        // 이전 턴 태스크가 남아 있으면 정리 후 새 턴 시작
        if let Some(prev) = cell.active_turn_task.lock().await.take() {
            prev.abort();
        }

        let state = Arc::clone(self);
        let failed_session = session_id;
        let task_cell = Arc::clone(&cell);
        let task_turn_id = turn_id.clone();
        let handle = tokio::spawn(async move {
            if let Err(err) = state.run_turn(Arc::clone(&task_cell), prompt, options).await {
                if !task_cell.is_turn_cancelled(&task_turn_id) {
                    state.emit(StreamEvent::Error {
                        session_id: failed_session,
                        error: err,
                        timestamp: chrono::Utc::now().to_rfc3339(),
                    });
                }
            }
        });
        *cell.active_turn_task.lock().await = Some(handle);
        Ok(turn_id)
    }

    fn emit_simulated_fault(&self, session_id: &str, kind: SimulateErrorKind) {
        let now = chrono::Utc::now().to_rfc3339();
        match kind {
            SimulateErrorKind::PermissionDenied => {
                self.emit(StreamEvent::ApprovalRequired {
                    session_id: session_id.to_string(),
                    approval: ApprovalRequest {
                        id: format!("appr-{}", uuid::Uuid::new_v4()),
                        session_id: session_id.to_string(),
                        source: EngineSource::Codex,
                        kind: ApprovalKind::ExecCommand,
                        summary: "Simulated approval request: cargo test".into(),
                        payload_preview: "cargo test --manifest-path crates/sidecar/Cargo.toml"
                            .into(),
                        timestamp: now.clone(),
                        status: ApprovalStatus::Pending,
                        worktree_path: None,
                        target_file: Some("crates/sidecar/Cargo.toml".into()),
                    },
                    timestamp: now,
                });
            }
            SimulateErrorKind::EofRpc => self.emit(StreamEvent::Error {
                session_id: session_id.to_string(),
                error: AppError::RpcError {
                    code: -32099,
                    endpoint: "cmd://acp/stdio".into(),
                    detail: "Unexpected EOF".into(),
                    message: "워커 stdio 전송이 예기치 않게 종료(EOF)되었습니다.".into(),
                    timestamp: now.clone(),
                },
                timestamp: now,
            }),
            SimulateErrorKind::RpcBusy => self.emit(StreamEvent::Error {
                session_id: session_id.to_string(),
                error: AppError::RpcError {
                    code: -32001,
                    endpoint: "codex://app-server".into(),
                    detail: "Server overloaded".into(),
                    message: "Codex app-server가 과부하(-32001) 상태입니다.".into(),
                    timestamp: now.clone(),
                },
                timestamp: now,
            }),
            SimulateErrorKind::Crash => self.emit(StreamEvent::Error {
                session_id: session_id.to_string(),
                error: AppError::ProcessCrashed {
                    process_name: "cmdc".into(),
                    exit_code: 101,
                    stderr_tail: "simulated crash".into(),
                    message: "워커 프로세스가 비정상 종료(exit 101)되었습니다.".into(),
                    timestamp: now.clone(),
                },
                timestamp: now,
            }),
            SimulateErrorKind::Timeout => self.emit(StreamEvent::Error {
                session_id: session_id.to_string(),
                error: AppError::Timeout {
                    operation: "send_prompt".into(),
                    timeout_ms: 5_000,
                    message: "프롬프트 응답 시간이 초과되었습니다.".into(),
                    timestamp: now.clone(),
                },
                timestamp: now,
            }),
        }
    }

    async fn run_turn(
        &self,
        cell: Arc<SessionCell>,
        prompt: String,
        _options: SendPromptOptions,
    ) -> Result<(), AppError> {
        let started = Instant::now();
        let turn_id = cell.orchestrator_turn().await.unwrap_or_default();
        let session_id = cell.info.session_id.clone();

        match cell.info.mode {
            AgentMode::CommandCode => {
                let (connection, acp_session_id) = self
                    .ensure_orchestrator_acp(&cell, EngineSource::Cmd, "cmdc")
                    .await?;
                connection.bridge().set_turn(&turn_id);
                let stop_reason = connection.prompt(&acp_session_id, &prompt).await?;
                if cell.is_turn_cancelled(&turn_id) {
                    return Ok(());
                }
                if stop_reason != "cancelled" {
                    self.emit_usage(&cell).await;
                }
                self.emit(StreamEvent::TurnCompleted {
                    session_id,
                    turn_id,
                    source: EngineSource::Cmd,
                    duration_ms: started.elapsed().as_millis() as u64,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
                Ok(())
            }
            AgentMode::AgyCmd => {
                let (connection, acp_session_id) = self
                    .ensure_orchestrator_acp(&cell, EngineSource::Agy, "agy")
                    .await?;
                connection.bridge().set_turn(&turn_id);
                self.emit_bridge_status(
                    &cell,
                    "MCP 브리지 연결됨: agy가 cmdc_run_task / codex_run_task 도구로 워커에 위임할 수 있습니다.",
                )
                .await;
                let stop_reason = connection.prompt(&acp_session_id, &prompt).await?;
                if cell.is_turn_cancelled(&turn_id) {
                    return Ok(());
                }
                if stop_reason != "cancelled" {
                    self.emit_usage(&cell).await;
                }
                self.emit(StreamEvent::TurnCompleted {
                    session_id,
                    turn_id,
                    source: EngineSource::Agy,
                    duration_ms: started.elapsed().as_millis() as u64,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
                Ok(())
            }
            AgentMode::AgyCodex => {
                let (connection, acp_session_id) = self
                    .ensure_orchestrator_acp(&cell, EngineSource::Agy, "agy")
                    .await?;
                connection.bridge().set_turn(&turn_id);
                self.emit_bridge_status(
                    &cell,
                    "MCP 브리지 연결됨: agy가 codex_run_task 도구로 격리된 Git Worktree Codex 워커에 턴을 위임합니다.",
                )
                .await;
                let stop_reason = connection.prompt(&acp_session_id, &prompt).await?;
                if cell.is_turn_cancelled(&turn_id) {
                    return Ok(());
                }
                if stop_reason != "cancelled" {
                    self.emit_usage(&cell).await;
                }
                self.emit(StreamEvent::TurnCompleted {
                    session_id,
                    turn_id,
                    source: EngineSource::Agy,
                    duration_ms: started.elapsed().as_millis() as u64,
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
                Ok(())
            }
        }
    }

    async fn ensure_orchestrator_acp(
        &self,
        cell: &Arc<SessionCell>,
        source: EngineSource,
        binary_name: &str,
    ) -> Result<(Arc<AcpConnection>, String), AppError> {
        let mut guard = cell.orchestrator.lock().await;
        if let Some(handle) = guard.as_ref() {
            if handle.connection.source() == source {
                return Ok((
                    Arc::clone(&handle.connection),
                    handle.acp_session_id.clone(),
                ));
            }
        }
        *guard = None;

        let binary = resolve_binary(binary_name)?;
        let workspace = PathBuf::from(&cell.info.workspace_path);
        let (perm, sandbox) = cell.policy();
        let bridge = EngineBridge::new(
            cell.info.session_id.clone(),
            source,
            workspace.clone(),
            self.emit_fn(),
            Arc::clone(&self.approvals),
            perm,
            sandbox,
        )
        .with_usage_callback(Self::usage_fn(cell, false));
        let connection = AcpConnection::connect(binary, workspace, bridge).await?;
        let mcp_servers = match self.bridge_url(&cell.info.session_id) {
            Some(url) if source == EngineSource::Agy => json!([{
                "type": "http",
                "name": "agy-studio-bridge",
                "url": url,
                "headers": []
            }]),
            _ => json!([]),
        };
        let acp_session_id = connection.new_session(mcp_servers).await?;
        *guard = Some(AcpHandle {
            connection: Arc::clone(&connection),
            acp_session_id: acp_session_id.clone(),
        });
        Ok((connection, acp_session_id))
    }

    async fn ensure_codex_worker(
        &self,
        cell: &Arc<SessionCell>,
        sandbox: SandboxMode,
    ) -> Result<Arc<CodexConnection>, AppError> {
        let mut guard = cell.worker_engine.lock().await;
        if let Some(WorkerEngine::Codex(connection)) = guard.as_ref() {
            return Ok(Arc::clone(connection));
        }
        *guard = None;

        let binary = resolve_binary("codex")?;
        let workspace = PathBuf::from(&cell.info.workspace_path);
        let (perm, cell_sandbox) = cell.policy();
        let effective_sandbox = if perm == PermissionMode::Plan || cell_sandbox == SandboxMode::ReadOnly {
            SandboxMode::ReadOnly
        } else {
            sandbox
        };

        let (worker_path, branch) = if effective_sandbox == SandboxMode::WorkspaceWrite {
            let short: String = cell.info.session_id.chars().rev().take(8).collect();
            match worktree::prepare_worktree(&workspace, &short).await {
                Ok((path, branch)) if path != workspace => {
                    cell.worktrees
                        .lock()
                        .await
                        .push((workspace.clone(), path.clone(), branch.clone()));
                    (path, branch)
                }
                _ => (workspace.clone(), String::new()),
            }
        } else {
            (workspace.clone(), String::new())
        };

        let bridge = EngineBridge::new(
            cell.info.session_id.clone(),
            EngineSource::Codex,
            worker_path.clone(),
            self.emit_for(cell),
            Arc::clone(&self.approvals),
            perm,
            effective_sandbox,
        )
        .with_usage_callback(Self::usage_fn(cell, true));
        let connection =
            CodexConnection::connect(binary, worker_path.clone(), bridge, effective_sandbox).await?;

        let worker = WorkerSessionState {
            worker_id: format!("codex-{}", connection.thread_id),
            engine: EngineSource::Codex,
            status: WorkerSessionStateStatus::Running,
            task_title: "Codex app-server worker".into(),
            protocol_label: "Codex app-server JSON-RPC 2.0".into(),
            started_at: chrono::Utc::now().to_rfc3339(),
            worktree_path: if worker_path == workspace {
                None
            } else {
                Some(worker_path.to_string_lossy().into_owned())
            },
            worktree_branch: if branch.is_empty() {
                None
            } else {
                Some(branch)
            },
            latest_steering_note: None,
        };
        *cell.worker_state.lock().await = Some(worker.clone());

        self.emit(StreamEvent::WorkerSpawned {
            session_id: cell.info.session_id.clone(),
            worker,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });

        *guard = Some(WorkerEngine::Codex(Arc::clone(&connection)));
        Ok(connection)
    }

    async fn ensure_cmdc_worker(
        &self,
        cell: &Arc<SessionCell>,
    ) -> Result<(Arc<AcpConnection>, String), AppError> {
        let mut guard = cell.worker_engine.lock().await;
        if let Some(WorkerEngine::CmdAcp(handle)) = guard.as_ref() {
            return Ok((
                Arc::clone(&handle.connection),
                handle.acp_session_id.clone(),
            ));
        }
        *guard = None;

        let binary = resolve_binary("cmdc")?;
        let workspace = PathBuf::from(&cell.info.workspace_path);
        let (perm, sandbox) = cell.policy();
        let bridge = EngineBridge::new(
            cell.info.session_id.clone(),
            EngineSource::Cmd,
            workspace.clone(),
            self.emit_for(cell),
            Arc::clone(&self.approvals),
            perm,
            sandbox,
        )
        .with_usage_callback(Self::usage_fn(cell, true));
        let connection = AcpConnection::connect(binary, workspace, bridge).await?;
        let acp_session_id = connection.new_session(json!([])).await?;

        let worker = WorkerSessionState {
            worker_id: format!("cmdc-{acp_session_id}"),
            engine: EngineSource::Cmd,
            status: WorkerSessionStateStatus::Running,
            task_title: "Command Code ACP sub-agent".into(),
            protocol_label: "ACP stdio (cmdc)".into(),
            started_at: chrono::Utc::now().to_rfc3339(),
            worktree_path: None,
            worktree_branch: None,
            latest_steering_note: None,
        };
        *cell.worker_state.lock().await = Some(worker.clone());

        self.emit(StreamEvent::WorkerSpawned {
            session_id: cell.info.session_id.clone(),
            worker,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });

        *guard = Some(WorkerEngine::CmdAcp(AcpHandle {
            connection: Arc::clone(&connection),
            acp_session_id: acp_session_id.clone(),
        }));
        Ok((connection, acp_session_id))
    }

    async fn emit_bridge_status(&self, cell: &Arc<SessionCell>, detail: &str) {
        self.emit(StreamEvent::WorkerEvent {
            session_id: cell.info.session_id.clone(),
            worker_id: String::new(),
            source: EngineSource::Agy,
            stage: "bridge".into(),
            detail: detail.into(),
            status: WorkerSessionStateStatus::Idle,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    async fn codex_run_task(&self, session_id: &str, task: &str) -> Result<String, AppError> {
        let cell = self.cell(session_id).await?;
        let (_, sandbox) = cell.policy();
        let connection = self.ensure_codex_worker(&cell, sandbox).await?;

        let turn_id = format!("turn-{}", uuid::Uuid::new_v4());
        connection.bridge().set_turn(&turn_id);
        cell.set_worker_turn(turn_id).await;
        cell.begin_worker_capture(EngineSource::Codex);
        connection.start_turn(task, sandbox).await?;
        let text = cell.wait_worker_capture("codex worker turn").await?;

        // 실제 Git Worktree 가 사용된 경우 실제 `git diff HEAD` 를 추출해 DiffReady 로 방출한다.
        let workspace = PathBuf::from(&cell.info.workspace_path);
        if connection.workspace_path != workspace {
            if let Ok(mut artifact) =
                worktree::diff_worktree(&workspace, &connection.workspace_path).await
            {
                if !artifact.unified_diff.trim().is_empty() {
                    artifact.session_id = cell.info.session_id.clone();
                    self.emit(StreamEvent::DiffReady {
                        session_id: cell.info.session_id.clone(),
                        source: EngineSource::Codex,
                        artifact,
                        timestamp: chrono::Utc::now().to_rfc3339(),
                    });
                }
            }
        }

        Ok(text)
    }

    async fn cmdc_run_task(&self, session_id: &str, task: &str) -> Result<String, AppError> {
        let started = Instant::now();
        let cell = self.cell(session_id).await?;
        let (connection, acp_session_id) = self.ensure_cmdc_worker(&cell).await?;
        let turn_id = format!("turn-{}", uuid::Uuid::new_v4());
        connection.bridge().set_turn(&turn_id);
        cell.set_worker_turn(turn_id.clone()).await;
        cell.begin_worker_capture(EngineSource::Cmd);
        let _stop = connection.prompt(&acp_session_id, task).await?;
        self.emit(StreamEvent::TurnCompleted {
            session_id: cell.info.session_id.clone(),
            turn_id,
            source: EngineSource::Cmd,
            duration_ms: started.elapsed().as_millis() as u64,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
        let captured = {
            let guard = match cell.capture.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.text.clone()
        };
        Ok(captured)
    }

    async fn codex_steer_task(
        &self,
        session_id: &str,
        instruction: &str,
    ) -> Result<String, AppError> {
        let cell = self.cell(session_id).await?;
        let turn_id = cell.worker_turn().await.unwrap_or_default();
        let guard = cell.worker_engine.lock().await;
        let engine = guard.as_ref().ok_or_else(|| AppError::Unknown {
            raw_detail: "codex worker is not running".into(),
            message: "실행 중인 Codex 워커가 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;

        match engine {
            WorkerEngine::Codex(connection) => connection.steer(&turn_id, instruction).await?,
            WorkerEngine::CmdAcp(_) => {
                return Err(AppError::Unknown {
                    raw_detail: "no codex worker for steering".into(),
                    message: "Steer 가능한 Codex 워커가 없습니다.".into(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                })
            }
        }
        Ok("steering instruction delivered to the Codex worker".into())
    }

    async fn codex_cancel_task(&self, session_id: &str) -> Result<String, AppError> {
        let cell = self.cell(session_id).await?;
        let turn_id = cell.worker_turn().await.unwrap_or_default();
        let guard = cell.worker_engine.lock().await;
        let engine = guard.as_ref().ok_or_else(|| AppError::Unknown {
            raw_detail: "codex worker is not running".into(),
            message: "실행 중인 Codex 워커가 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;

        match engine {
            WorkerEngine::Codex(connection) => connection.interrupt(&turn_id).await?,
            WorkerEngine::CmdAcp(handle) => {
                handle.connection.cancel(&handle.acp_session_id).await?
            }
        }
        Ok("worker turn interrupted".into())
    }

    /// 실측 사용량이 보고된 경우에만 UsageUpdated 를 발행한다 (가짜 0 스냅샷 발행 금지).
    async fn emit_usage(&self, cell: &Arc<SessionCell>) {
        let recorded = cell.take_usage();
        let has_orchestrator = recorded.orchestrator.is_some();
        let Some(orchestrator) = recorded.orchestrator.or_else(|| {
            recorded.worker.as_ref().map(|w| EngineTokenMetrics {
                engine: w.engine,
                model_name: w.model_name.clone(),
                input_tokens: 0,
                output_tokens: 0,
                cached_tokens: 0,
                tokens_per_sec: w.tokens_per_sec,
                estimated_cost_usd: 0.0,
                quota_used_percent: 0.0,
            })
        }) else {
            return;
        };

                let worker_only = if has_orchestrator {
            recorded.worker
        } else {
            None
        };

        let total_cost = orchestrator.estimated_cost_usd
            + worker_only
                .as_ref()
                .map(|w| w.estimated_cost_usd)
                .unwrap_or(0.0);

        let usage = TokenUsageSnapshot {
            session_id: cell.info.session_id.clone(),
            mode: cell.info.mode,
            orchestrator,
            worker: worker_only,
            total_session_cost_usd: total_cost,
            total_quota_limit_usd: 0.0,
            updated_at: chrono::Utc::now().to_rfc3339(),
        };
        self.emit(StreamEvent::UsageUpdated {
            session_id: cell.info.session_id.clone(),
            usage,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    pub async fn steer_worker(
        &self,
        worker_id: String,
        instruction: String,
    ) -> Result<(), AppError> {
        let cell = self.find_by_worker(&worker_id).await?;
        let turn_id = cell.worker_turn().await.unwrap_or_default();
        let guard = cell.worker_engine.lock().await;
        let engine = guard.as_ref().ok_or_else(|| AppError::Unknown {
            raw_detail: "worker has no engine".into(),
            message: "실행 중인 워커 엔진이 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;

        match engine {
            WorkerEngine::Codex(connection) => connection.steer(&turn_id, &instruction).await?,
            WorkerEngine::CmdAcp(_) => {
                return Err(AppError::Unknown {
                    raw_detail: "ACP workers do not expose live steering".into(),
                    message: "이 워커 엔진은 Live Steer를 지원하지 않습니다.".into(),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                })
            }
        }

        if let Some(worker) = cell.worker_state.lock().await.as_mut() {
            worker.status = WorkerSessionStateStatus::Steered;
            worker.latest_steering_note = Some(instruction.clone());
        }
        self.emit(StreamEvent::WorkerEvent {
            session_id: cell.info.session_id.clone(),
            worker_id,
            source: EngineSource::Codex,
            stage: "steered".into(),
            detail: instruction,
            status: WorkerSessionStateStatus::Steered,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
        Ok(())
    }

    pub async fn cancel_turn(&self, target_id: String) -> Result<(), AppError> {
        let cell = self.find_by_target(&target_id).await?;
        let orch_turn = cell.orchestrator_turn().await.unwrap_or_default();
        let worker_turn = cell.worker_turn().await.unwrap_or_default();

        // 먼저 취소 표식과 대기 태스크 abort 로 추후 중복 완료 이벤트를 원천 차단한다.
        cell.mark_turn_cancelled(&orch_turn);
        cell.mark_turn_cancelled(&worker_turn);
        if let Some(handle) = cell.active_turn_task.lock().await.take() {
            handle.abort();
        }

        if let Some(worker) = cell.worker_engine.lock().await.as_ref() {
            match worker {
                WorkerEngine::Codex(connection) => {
                    connection.cancel_pending_rpc("turn cancelled");
                    let _ = connection.interrupt(&worker_turn).await;
                }
                WorkerEngine::CmdAcp(handle) => {
                    let _ = handle.connection.cancel(&handle.acp_session_id).await;
                }
            }
        }

        if let Some(orch) = cell.orchestrator.lock().await.as_ref() {
            let _ = orch.connection.cancel(&orch.acp_session_id).await;
        }

        self.approvals.deny_session(&cell.info.session_id);

        if let Some(worker) = cell.worker_state.lock().await.as_mut() {
            worker.status = WorkerSessionStateStatus::Cancelled;
        }
        self.emit(StreamEvent::WorkerEvent {
            session_id: cell.info.session_id.clone(),
            worker_id: target_id,
            source: match cell.info.mode {
                AgentMode::CommandCode | AgentMode::AgyCmd => EngineSource::Cmd,
                AgentMode::AgyCodex => EngineSource::Codex,
            },
            stage: "cancelled".into(),
            detail: "cancelled by user".into(),
            status: WorkerSessionStateStatus::Cancelled,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
        self.emit(StreamEvent::TurnCompleted {
            session_id: cell.info.session_id.clone(),
            turn_id: orch_turn,
            source: EngineSource::Agy,
            duration_ms: 0,
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
        Ok(())
    }

    pub async fn resolve_approval(
        &self,
        approval_id: String,
        decision: ApprovalDecision,
    ) -> Result<(), AppError> {
        if self.approvals.resolve(&approval_id, decision) {
            return Ok(());
        }
        Err(AppError::Unknown {
            raw_detail: format!("no pending approval: {approval_id}"),
            message: "대기 중인 승인 요청이 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })
    }

    async fn find_by_worker(&self, worker_id: &str) -> Result<Arc<SessionCell>, AppError> {
        for cell in self.sessions.read().await.values() {
            if let Some(worker) = cell.worker_state.lock().await.as_ref() {
                if worker.worker_id == worker_id {
                    return Ok(Arc::clone(cell));
                }
            }
        }
        Err(AppError::Unknown {
            raw_detail: format!("worker not found: {worker_id}"),
            message: "워커를 찾을 수 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })
    }

    async fn find_by_target(&self, target_id: &str) -> Result<Arc<SessionCell>, AppError> {
        let sessions = self.sessions.read().await;
        if let Some(cell) = sessions.get(target_id) {
            return Ok(Arc::clone(cell));
        }
        for cell in sessions.values() {
            if let Some(worker) = cell.worker_state.lock().await.as_ref() {
                if worker.worker_id == target_id {
                    return Ok(Arc::clone(cell));
                }
            }
        }
        Err(AppError::Unknown {
            raw_detail: format!("cancel target not found: {target_id}"),
            message: "중단할 세션/워커를 찾을 수 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })
    }
}

impl Default for OrchestratorState {
    fn default() -> Self {
        Self::new()
    }
}

async fn detect_git_branch(workspace: &PathBuf) -> String {
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        crate::process::win_job::hidden_command("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(workspace)
            .output(),
    )
    .await;

    match output {
        Ok(Ok(out)) if out.status.success() => {
            let branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if branch.is_empty() {
                "main".into()
            } else {
                branch
            }
        }
        _ => "main".into(),
    }
}

struct StateBridge {
    state: Arc<OnceLock<Weak<OrchestratorState>>>,
}

impl StateBridge {
    fn upgrade(&self) -> Result<Arc<OrchestratorState>, String> {
        self.state
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| "orchestrator state is unavailable".to_string())
    }
}

impl BridgeBackend for StateBridge {
    fn run_codex_task(&self, session_id: &str, task: &str) -> BridgeFuture<'_, String> {
        let state = self.upgrade();
        let session_id = session_id.to_string();
        let task = task.to_string();
        Box::pin(async move {
            let state = state?;
            state
                .codex_run_task(&session_id, &task)
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn steer_codex_task(&self, session_id: &str, instruction: &str) -> BridgeFuture<'_, String> {
        let state = self.upgrade();
        let session_id = session_id.to_string();
        let instruction = instruction.to_string();
        Box::pin(async move {
            let state = state?;
            state
                .codex_steer_task(&session_id, &instruction)
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn cancel_codex_task(&self, session_id: &str) -> BridgeFuture<'_, String> {
        let state = self.upgrade();
        let session_id = session_id.to_string();
        Box::pin(async move {
            let state = state?;
            state
                .codex_cancel_task(&session_id)
                .await
                .map_err(|err| err.to_string())
        })
    }

    fn run_cmdc_task(&self, session_id: &str, task: &str) -> BridgeFuture<'_, String> {
        let state = self.upgrade();
        let session_id = session_id.to_string();
        let task = task.to_string();
        Box::pin(async move {
            let state = state?;
            state
                .cmdc_run_task(&session_id, &task)
                .await
                .map_err(|err| err.to_string())
        })
    }
}

pub fn default_permission_mode() -> PermissionMode {
    PermissionMode::Default
}
