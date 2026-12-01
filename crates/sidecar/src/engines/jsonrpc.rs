//! NDJSON(Newline-Delimited JSON) 기반 JSON-RPC 2.0 stdio 전송 계층.
//!
//! cmdc/agy 의 ACP(`acp` 서브커맨드)와 codex `app-server` 모두
//! "한 줄 = 한 메시지" 형태의 JSON-RPC 2.0 을 stdio 로 주고받는다.
//! 이 모듈은 다음을 담당한다.
//!
//! - 자식 프로세스 스폰(CREATE_NO_WINDOW) + stdin/stdout/stderr 파이프
//! - 요청 id 발급/타임아웃 기반 응답 대기(oneshot) + 취소 시 즉시 대기 해제
//! - 서버 → 클라이언트 요청(승인 등) 을 핸들러로 위임하고, 핸들러가 응답을 보낼 수 있게 함
//! - 서버 → 클라이언트 알림을 핸들러로 위임
//! - 유휴/활성 상태 모두에서 예기치 못한 EOF/크래시 발생 시 즉시 -32099 오류 통지

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::oneshot;

use crate::error::AppError;
use crate::process::win_job::hidden_command;

pub const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(900);

/// std::sync::Mutex 는 poison 될 수 있으므로, 값만 회수해 계속 진행한다(패닉 금지 정책).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub fn rpc_error(
    code: i32,
    endpoint: &str,
    detail: impl Into<String>,
    message: impl Into<String>,
) -> AppError {
    AppError::RpcError {
        code,
        endpoint: endpoint.to_string(),
        detail: detail.into(),
        message: message.into(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    }
}

/// 서버가 시작한 요청에 대한 응답 통로. 핸들러가 비동기 작업 후 직접 응답할 수 있다.
#[derive(Clone)]
pub struct Responder {
    stdin: Arc<tokio::sync::Mutex<ChildStdin>>,
}

impl Responder {
    async fn send_value(&self, value: Value) -> Result<(), AppError> {
        let mut line = serde_json::to_vec(&value).map_err(|e| AppError::Unknown {
            raw_detail: format!("json encode failed: {e}"),
            message: "failed to encode JSON-RPC payload".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(&line)
            .await
            .map_err(|e| AppError::Unknown {
                raw_detail: format!("stdin write failed: {e}"),
                message: "JSON-RPC transport is closed".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;
        stdin.flush().await.map_err(|e| AppError::Unknown {
            raw_detail: format!("stdin flush failed: {e}"),
            message: "JSON-RPC transport is closed".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })
    }

    pub async fn result(&self, id: Value, result: Value) {
        let _ = self
            .send_value(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
            .await;
    }

    pub async fn error(&self, id: Value, code: i32, message: &str) {
        let _ = self
            .send_value(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message }
            }))
            .await;
    }
}

pub type NotificationHandler = Arc<dyn Fn(String, Value) + Send + Sync>;
pub type RequestHandler = Arc<dyn Fn(Value, String, Value, Responder) + Send + Sync>;
pub type EofHandler = Arc<dyn Fn(String) + Send + Sync>;
type PendingMap = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, AppError>>>>>;

/// JSON-RPC 2.0 stdio 클라이언트.
pub struct JsonRpcClient {
    child: Mutex<Option<Child>>,
    stdin: Arc<tokio::sync::Mutex<ChildStdin>>,
    next_id: AtomicI64,
    pending: PendingMap,
    notification_handler: Arc<Mutex<Option<NotificationHandler>>>,
    request_handler: Arc<Mutex<Option<RequestHandler>>>,
    eof_handler: Arc<Mutex<Option<EofHandler>>>,
    intentional_close: Arc<AtomicBool>,
    endpoint: String,
}

impl JsonRpcClient {
    /// 자식 프로세스를 스폰하고 stdout 리더를 백그라운드로 시작한다.
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        endpoint: impl Into<String>,
    ) -> Result<Arc<Self>, AppError> {
        let mut cmd = hidden_command(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| AppError::ProcessCrashed {
            process_name: program.display().to_string(),
            exit_code: -1,
            stderr_tail: e.to_string(),
            message: format!("failed to spawn {}: {e}", program.display()),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;

        let stdin = child.stdin.take().ok_or_else(|| AppError::ProcessCrashed {
            process_name: program.display().to_string(),
            exit_code: -1,
            stderr_tail: String::new(),
            message: "child process has no stdin pipe".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::ProcessCrashed {
                process_name: program.display().to_string(),
                exit_code: -1,
                stderr_tail: String::new(),
                message: "child process has no stdout pipe".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;

        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "agy_orchestrator::engine", "stderr: {line}");
                }
            });
        }

        let endpoint = endpoint.into();
        let stdin = Arc::new(tokio::sync::Mutex::new(stdin));
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let notification_handler: Arc<Mutex<Option<NotificationHandler>>> =
            Arc::new(Mutex::new(None));
        let request_handler: Arc<Mutex<Option<RequestHandler>>> = Arc::new(Mutex::new(None));
        let eof_handler: Arc<Mutex<Option<EofHandler>>> = Arc::new(Mutex::new(None));
        let intentional_close = Arc::new(AtomicBool::new(false));

        let client = Arc::new(Self {
            child: Mutex::new(Some(child)),
            stdin: Arc::clone(&stdin),
            next_id: AtomicI64::new(1),
            pending: Arc::clone(&pending),
            notification_handler: Arc::clone(&notification_handler),
            request_handler: Arc::clone(&request_handler),
            eof_handler: Arc::clone(&eof_handler),
            intentional_close: Arc::clone(&intentional_close),
            endpoint: endpoint.clone(),
        });

        let responder = Responder {
            stdin: Arc::clone(&stdin),
        };
        tokio::spawn(read_loop(
            stdout,
            pending,
            notification_handler,
            request_handler,
            eof_handler,
            intentional_close,
            responder,
            endpoint,
        ));

        Ok(client)
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub fn set_notification_handler(&self, handler: NotificationHandler) {
        *lock(&self.notification_handler) = Some(handler);
    }

    pub fn set_request_handler(&self, handler: RequestHandler) {
        *lock(&self.request_handler) = Some(handler);
    }

    pub fn set_eof_handler(&self, handler: EofHandler) {
        *lock(&self.eof_handler) = Some(handler);
    }

    /// 진행 중인 모든 대기 요청을 취소 오류로 즉시 해제한다(취소 시 유령 완료 방지).
    pub fn cancel_pending(&self, reason: &str) {
        let drained: Vec<_> = lock(&self.pending).drain().map(|(_, tx)| tx).collect();
        for tx in drained {
            let _ = tx.send(Err(AppError::Cancelled {
                target_id: self.endpoint.clone(),
                reason: reason.to_string(),
                message: "요청이 사용자에 의해 취소되었습니다.".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            }));
        }
    }

    async fn write_message(&self, value: &Value) -> Result<(), AppError> {
        let mut line = serde_json::to_vec(value).map_err(|e| AppError::Unknown {
            raw_detail: format!("json encode failed: {e}"),
            message: "failed to encode JSON-RPC request".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;
        line.push(b'\n');
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(&line)
            .await
            .map_err(|e| AppError::Unknown {
                raw_detail: format!("stdin write failed: {e}"),
                message: "JSON-RPC transport is closed".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;
        stdin.flush().await.map_err(|e| AppError::Unknown {
            raw_detail: format!("stdin flush failed: {e}"),
            message: "JSON-RPC transport is closed".into(),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, AppError> {
        self.request_with_timeout(method, params, DEFAULT_RPC_TIMEOUT)
            .await
    }

    pub async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });

        if let Err(err) = self.write_message(&payload).await {
            lock(&self.pending).remove(&id);
            return Err(err);
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(rpc_error(
                -32099,
                &self.endpoint,
                "response channel dropped",
                "JSON-RPC transport closed before response arrived",
            )),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(AppError::Timeout {
                    operation: format!("{method} ({})", self.endpoint),
                    timeout_ms: timeout.as_millis() as u64,
                    message: format!("에이전트 응답({method}) 시간이 초과되었습니다."),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                })
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), AppError> {
        self.write_message(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
        .await
    }
}

impl Drop for JsonRpcClient {
    fn drop(&mut self) {
        self.intentional_close.store(true, Ordering::SeqCst);
        self.cancel_pending("client dropped");
        if let Some(mut child) = lock(&self.child).take() {
            let _ = child.start_kill();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn read_loop(
    stdout: tokio::process::ChildStdout,
    pending: PendingMap,
    notification_handler: Arc<Mutex<Option<NotificationHandler>>>,
    request_handler: Arc<Mutex<Option<RequestHandler>>>,
    eof_handler: Arc<Mutex<Option<EofHandler>>>,
    intentional_close: Arc<AtomicBool>,
    responder: Responder,
    endpoint: String,
) {
    let mut lines = BufReader::new(stdout).lines();

    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let message: Value = match serde_json::from_str(trimmed) {
                    Ok(value) => value,
                    Err(err) => {
                        tracing::warn!(target: "agy_orchestrator::engine", "non-JSON line: {err}: {trimmed}");
                        continue;
                    }
                };
                dispatch(
                    message,
                    &pending,
                    &notification_handler,
                    &request_handler,
                    &responder,
                );
            }
            Ok(None) => {
                let detail = "unexpected EOF on stdout".to_string();
                fail_pending(&pending, &endpoint, &detail);
                if !intentional_close.load(Ordering::SeqCst) {
                    if let Some(handler) = lock(&eof_handler).clone() {
                        handler(detail);
                    }
                }
                return;
            }
            Err(err) => {
                let detail = format!("stdout read failed: {err}");
                fail_pending(&pending, &endpoint, &detail);
                if !intentional_close.load(Ordering::SeqCst) {
                    if let Some(handler) = lock(&eof_handler).clone() {
                        handler(detail);
                    }
                }
                return;
            }
        }
    }
}

fn dispatch(
    message: Value,
    pending: &PendingMap,
    notification_handler: &Arc<Mutex<Option<NotificationHandler>>>,
    request_handler: &Arc<Mutex<Option<RequestHandler>>>,
    responder: &Responder,
) {
    let method = message
        .get("method")
        .and_then(Value::as_str)
        .map(str::to_string);
    let id = message.get("id").cloned();

    if let (Some(method), Some(id)) = (method.as_deref(), id.clone()) {
        // 서버 → 클라이언트 요청
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let handler = lock(request_handler).clone();
        match handler {
            Some(handle) => handle(id, method.to_string(), params, responder.clone()),
            None => {
                let responder = responder.clone();
                tokio::spawn(async move {
                    responder
                        .error(id, -32601, "method not supported by client")
                        .await;
                });
            }
        }
        return;
    }

    if let Some(method) = method {
        // 서버 → 클라이언트 알림
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        if let Some(handle) = lock(notification_handler).clone() {
            handle(method, params);
        }
        return;
    }

    // 응답 처리
    if let Some(raw_id) = id {
        let Some(request_id) = raw_id.as_i64() else {
            return;
        };
        let sender = lock(pending).remove(&request_id);
        let Some(sender) = sender else {
            return;
        };
        if let Some(error) = message.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(-32603) as i32;
            let detail = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown RPC error")
                .to_string();
            let _ = sender.send(Err(AppError::RpcError {
                code,
                endpoint: "jsonrpc".into(),
                detail: detail.clone(),
                message: detail,
                timestamp: chrono::Utc::now().to_rfc3339(),
            }));
        } else {
            let result = message.get("result").cloned().unwrap_or(Value::Null);
            let _ = sender.send(Ok(result));
        }
    }
}

fn fail_pending(pending: &PendingMap, endpoint: &str, detail: &str) {
    let drained: Vec<_> = lock(pending).drain().map(|(_, sender)| sender).collect();
    if drained.is_empty() {
        return;
    }
    for sender in drained {
        let _ = sender.send(Err(rpc_error(
            -32099,
            endpoint,
            detail,
            "engine stdio transport encountered an unexpected EOF",
        )));
    }
}
