use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub enum AgentMode {
    CommandCode,
    AgyCmd,
    AgyCodex,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum EngineSource {
    Agy,
    Cmd,
    Codex,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    Default,
    AutoAccept,
    Plan,
    DontAsk,
    Bypass,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliBinaryId {
    Agy,
    CmdC,
    Codex,
    Git,
}

impl Serialize for CliBinaryId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(match self {
            CliBinaryId::Agy => "agy",
            CliBinaryId::CmdC => "cmdc",
            CliBinaryId::Codex => "codex",
            CliBinaryId::Git => "git",
        })
    }
}

impl<'de> Deserialize<'de> for CliBinaryId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let s = String::deserialize(deserializer)?;
        Ok(match s.as_str() {
            "agy" => CliBinaryId::Agy,
            "cmdc" => CliBinaryId::CmdC,
            "codex" => CliBinaryId::Codex,
            "git" => CliBinaryId::Git,
            _ => {
                return Err(serde::de::Error::unknown_variant(
                    &s,
                    &["agy", "cmdc", "codex", "git"],
                ))
            }
        })
    }
}

impl std::fmt::Display for CliBinaryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CliBinaryId::Agy => write!(f, "agy"),
            CliBinaryId::CmdC => write!(f, "cmdc"),
            CliBinaryId::Codex => write!(f, "codex"),
            CliBinaryId::Git => write!(f, "git"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CliHealthState {
    Healthy,
    Missing,
    Unhealthy,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    pub id: CliBinaryId,
    pub display_name: String,
    pub command: String,
    pub binary_path: Option<String>,
    pub version: Option<String>,
    pub health: CliHealthState,
    pub latency_ms: Option<u64>,
    pub protocol: String,
    pub fix_instruction: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionInput {
    pub mode: AgentMode,
    pub workspace_path: String,
    pub permission_mode: PermissionMode,
    pub sandbox_mode: SandboxMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub session_id: String,
    pub mode: AgentMode,
    pub workspace_path: String,
    pub git_branch: String,
    pub worktree_path: Option<String>,
    pub permission_mode: PermissionMode,
    pub sandbox_mode: SandboxMode,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SendPromptOptions {
    pub permission_mode: PermissionMode,
    pub sandbox_mode: SandboxMode,
    #[serde(default)]
    pub simulate_error_kind: Option<SimulateErrorKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SimulateErrorKind {
    EofRpc,
    RpcBusy,
    Crash,
    Timeout,
    PermissionDenied,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallRecord {
    pub id: String,
    pub source: EngineSource,
    pub tool_name: String,
    pub args_preview: String,
    pub status: ToolCallStatus,
    pub started_at: String,
    pub duration_ms: Option<u64>,
    pub output_preview: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ToolCallStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffArtifact {
    pub id: String,
    pub session_id: String,
    pub source: EngineSource,
    pub file_path: String,
    pub unified_diff: String,
    pub additions: u64,
    pub deletions: u64,
    pub timestamp: String,
    pub status: DiffStatus,
    pub worktree_branch: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DiffStatus {
    Prepared,
    Applied,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub session_id: String,
    pub source: EngineSource,
    pub kind: ApprovalKind,
    pub summary: String,
    pub payload_preview: String,
    pub timestamp: String,
    pub status: ApprovalStatus,
    pub worktree_path: Option<String>,
    pub target_file: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalKind {
    ExecCommand,
    ApplyPatch,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalStatus {
    Pending,
    Allowed,
    Denied,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkerSessionState {
    pub worker_id: String,
    pub engine: EngineSource,
    pub status: WorkerSessionStateStatus,
    pub task_title: String,
    pub protocol_label: String,
    pub started_at: String,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub latest_steering_note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum WorkerSessionStateStatus {
    Idle,
    Starting,
    Running,
    Steered,
    Cancelled,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineTokenMetrics {
    pub engine: EngineSource,
    pub model_name: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub tokens_per_sec: f64,
    pub estimated_cost_usd: f64,
    pub quota_used_percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsageSnapshot {
    pub session_id: String,
    pub mode: AgentMode,
    pub orchestrator: EngineTokenMetrics,
    pub worker: Option<EngineTokenMetrics>,
    pub total_session_cost_usd: f64,
    pub total_quota_limit_usd: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnItem {
    pub id: String,
    pub role: ChatTurnRole,
    pub source: EngineSource,
    pub text: String,
    pub reasoning: String,
    pub timestamp: String,
    pub is_streaming: bool,
    pub tools: Vec<ToolCallRecord>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ChatTurnRole {
    User,
    Orchestrator,
    Worker,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StreamEvent {
    #[serde(rename_all = "camelCase")]
    TextDelta {
        session_id: String,
        source: EngineSource,
        turn_id: String,
        delta: String,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    ReasoningDelta {
        session_id: String,
        source: EngineSource,
        turn_id: String,
        delta: String,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    ToolStarted {
        session_id: String,
        source: EngineSource,
        tool: ToolCallRecord,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    ToolCompleted {
        session_id: String,
        source: EngineSource,
        tool_id: String,
        duration_ms: u64,
        output_preview: String,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    DiffReady {
        session_id: String,
        source: EngineSource,
        artifact: DiffArtifact,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    ApprovalRequired {
        session_id: String,
        approval: ApprovalRequest,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    WorkerSpawned {
        session_id: String,
        worker: WorkerSessionState,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    WorkerEvent {
        session_id: String,
        worker_id: String,
        source: EngineSource,
        stage: String,
        detail: String,
        status: WorkerSessionStateStatus,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    WorkerCompleted {
        session_id: String,
        worker_id: String,
        source: EngineSource,
        summary: String,
        duration_ms: u64,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    TurnCompleted {
        session_id: String,
        turn_id: String,
        source: EngineSource,
        duration_ms: u64,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    UsageUpdated {
        session_id: String,
        usage: TokenUsageSnapshot,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        session_id: String,
        error: crate::error::AppError,
        timestamp: String,
    },
}

impl StreamEvent {
    pub fn session_id(&self) -> &str {
        match self {
            StreamEvent::TextDelta { session_id, .. }
            | StreamEvent::ReasoningDelta { session_id, .. }
            | StreamEvent::ToolStarted { session_id, .. }
            | StreamEvent::ToolCompleted { session_id, .. }
            | StreamEvent::DiffReady { session_id, .. }
            | StreamEvent::ApprovalRequired { session_id, .. }
            | StreamEvent::WorkerSpawned { session_id, .. }
            | StreamEvent::WorkerEvent { session_id, .. }
            | StreamEvent::WorkerCompleted { session_id, .. }
            | StreamEvent::TurnCompleted { session_id, .. }
            | StreamEvent::UsageUpdated { session_id, .. }
            | StreamEvent::Error { session_id, .. } => session_id.as_str(),
        }
    }
}
