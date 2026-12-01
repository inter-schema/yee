//! ACP 클라이언트, codex app-server 브로커, JSON-RPC 전송 계층.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::error::AppError;
use crate::protocol::{
    ApprovalKind, CliBinaryId, EngineSource, PermissionMode, SandboxMode, StreamEvent,
};

pub mod acp_client;
pub mod approvals;
pub mod codex_broker;
pub mod jsonrpc;

/// 엔진 → 사이드카 이벤트 전달 통로.
pub type EmitFn = Arc<dyn Fn(StreamEvent) + Send + Sync>;

/// 엔진 → 사이드카 실사용량 보고 콜백 (엔진이 실제 토큰 수치를 반환할 때만 호출).
pub type UsageFn = Arc<dyn Fn(EngineSource, String, u64, u64, u64) + Send + Sync>;

/// PermissionMode + SandboxMode 에 따른 승인 판정 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyResolution {
    Allow,
    Deny,
    Ask,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 하나의 앱 세션에 대한 엔진 브리지(워크스페이스 경계 + 정책 집행 + 승인 게이트 + 현재 턴).
#[derive(Clone)]
pub struct EngineBridge {
    pub app_session_id: String,
    pub source: EngineSource,
    pub workspace_path: PathBuf,
    pub emit: EmitFn,
    pub on_usage: Option<UsageFn>,
    pub approvals: Arc<approvals::ApprovalGate>,
    permission_mode: Arc<Mutex<PermissionMode>>,
    sandbox_mode: Arc<Mutex<SandboxMode>>,
    turn_id: Arc<Mutex<String>>,
}

impl EngineBridge {
    pub fn new(
        app_session_id: String,
        source: EngineSource,
        workspace_path: PathBuf,
        emit: EmitFn,
        approvals: Arc<approvals::ApprovalGate>,
        permission_mode: PermissionMode,
        sandbox_mode: SandboxMode,
    ) -> Self {
        Self {
            app_session_id,
            source,
            workspace_path,
            emit,
            on_usage: None,
            approvals,
            permission_mode: Arc::new(Mutex::new(permission_mode)),
            sandbox_mode: Arc::new(Mutex::new(sandbox_mode)),
            turn_id: Arc::new(Mutex::new(String::new())),
        }
    }

    pub fn with_usage_callback(mut self, callback: UsageFn) -> Self {
        self.on_usage = Some(callback);
        self
    }

    pub fn set_policy(&self, permission_mode: PermissionMode, sandbox_mode: SandboxMode) {
        *lock(&self.permission_mode) = permission_mode;
        *lock(&self.sandbox_mode) = sandbox_mode;
    }

    pub fn permission_mode(&self) -> PermissionMode {
        *lock(&self.permission_mode)
    }

    pub fn sandbox_mode(&self) -> SandboxMode {
        *lock(&self.sandbox_mode)
    }

    pub fn is_read_only(&self) -> bool {
        self.sandbox_mode() == SandboxMode::ReadOnly
            || self.permission_mode() == PermissionMode::Plan
    }

    pub fn set_turn(&self, turn_id: &str) {
        *lock(&self.turn_id) = turn_id.to_string();
    }

    pub fn turn_id(&self) -> String {
        lock(&self.turn_id).clone()
    }

    pub fn send(&self, event: StreamEvent) {
        (self.emit)(event);
    }

    pub fn record_usage(
        &self,
        model_name: impl Into<String>,
        input_tokens: u64,
        output_tokens: u64,
        cached_tokens: u64,
    ) {
        if input_tokens == 0 && output_tokens == 0 {
            return;
        }
        if let Some(ref cb) = self.on_usage {
            cb(
                self.source,
                model_name.into(),
                input_tokens,
                output_tokens,
                cached_tokens,
            );
        }
    }

    /// PermissionMode 가 자동 허용(터보/우회)인지 확인한다. (읽기 전용일 때는 절대 자동 허용하지 않는다.)
    pub fn auto_approves(&self) -> bool {
        !self.is_read_only()
            && matches!(
                self.permission_mode(),
                PermissionMode::DontAsk | PermissionMode::Bypass
            )
    }

    /// 현재 세션의 PermissionMode + SandboxMode 에 따라 요청된 승인 종류를 실제로 집행한다.
    pub fn resolve_approval_policy(&self, kind: ApprovalKind) -> PolicyResolution {
        if self.is_read_only() {
            return PolicyResolution::Deny;
        }
        match self.permission_mode() {
            PermissionMode::Bypass | PermissionMode::DontAsk => PolicyResolution::Allow,
            PermissionMode::AutoAccept => match kind {
                ApprovalKind::ApplyPatch => PolicyResolution::Allow,
                ApprovalKind::ExecCommand | ApprovalKind::Unknown => PolicyResolution::Ask,
            },
            PermissionMode::Plan => PolicyResolution::Deny,
            PermissionMode::Default => PolicyResolution::Ask,
        }
    }

    pub fn timestamp(&self) -> String {
        chrono::Utc::now().to_rfc3339()
    }
}

/// 에이전트가 요청한 파일 경로를 세션 워크스페이스 루트 내부로 엄격히 격리한다.
/// - 심볼릭 링크와 `..` 경로를 모두 해석한 뒤 루트 밖이면 거부한다.
/// - 일반 파일이 아니거나 존재하지 않으면 오류를 반환한다.
pub fn resolve_workspace_file(
    workspace_root: &Path,
    requested_path: &str,
    policy_mode: PermissionMode,
) -> Result<PathBuf, AppError> {
    let trimmed = requested_path.trim();
    if trimmed.is_empty() {
        return Err(AppError::PermissionDenied {
            action: "fs/read_text_file".into(),
            policy_mode,
            message: "빈 파일 경로는 읽을 수 없습니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    let canonical_root = std::fs::canonicalize(workspace_root).map_err(|err| AppError::Unknown {
        raw_detail: format!("failed to canonicalize workspace: {err}"),
        message: "워크스페이스 루트 경로를 확인할 수 없습니다.".into(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    })?;

    let req = Path::new(trimmed);
    let candidate = if req.is_absolute() {
        req.to_path_buf()
    } else {
        workspace_root.join(req)
    };

    let canonical_target = std::fs::canonicalize(&candidate).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::PermissionDenied {
                action: "fs/read_text_file".into(),
                policy_mode,
                message: format!("접근할 수 없거나 존재하지 않는 경로입니다: {trimmed}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            }
        } else {
            AppError::PermissionDenied {
                action: "fs/read_text_file".into(),
                policy_mode,
                message: format!("경로 확인이 거부되었습니다: {err}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            }
        }
    })?;

    if !canonical_target.starts_with(&canonical_root) {
        return Err(AppError::PermissionDenied {
            action: "fs/read_text_file".into(),
            policy_mode,
            message: format!("워크스페이스 바깥 경로 읽기가 차단되었습니다: {trimmed}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    if !canonical_target.is_file() {
        return Err(AppError::PermissionDenied {
            action: "fs/read_text_file".into(),
            policy_mode,
            message: format!("일반 파일만 읽을 수 있습니다: {trimmed}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }

    Ok(canonical_target)
}

fn binary_id_for_name(name: &str) -> CliBinaryId {
    match name {
        "cmdc" | "cmd" => CliBinaryId::CmdC,
        "codex" => CliBinaryId::Codex,
        "git" => CliBinaryId::Git,
        _ => CliBinaryId::Agy,
    }
}

/// 실행 파일 탐색: PATH 우선, 없으면 알려진 사용자 설치 경로를 확인한다.
pub fn resolve_binary(name: &str) -> Result<PathBuf, AppError> {
    if let Some(path) = crate::process::preflight::resolve_cli_path(name) {
        return Ok(path);
    }

    Err(AppError::BinaryNotFound {
        binary: binary_id_for_name(name),
        searched_paths: vec![format!("PATH:{name}")],
        fix_command: format!("install {name} and ensure it is on PATH"),
        message: format!("{name} binary not found"),
        timestamp: chrono::Utc::now().to_rfc3339(),
    })
}

/// 하위 CLI 의 작업 디렉터리가 실제 존재하는지 확인한다.
pub fn ensure_workspace(path: &str) -> Result<PathBuf, AppError> {
    let candidate = Path::new(path);
    if !candidate.is_dir() {
        return Err(AppError::Unknown {
            raw_detail: format!("workspace is not a directory: {path}"),
            message: "워크스페이스 경로가 존재하는 폴더가 아닙니다.".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }
    Ok(candidate.to_path_buf())
}
