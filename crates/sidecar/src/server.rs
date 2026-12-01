//! 루프백 HTTP JSON-RPC 2.0 + Server-Sent Events 제어 서버.
//!
//! 보안 계약:
//! - 127.0.0.1:<port> 에만 바인딩한다.
//! - 모든 엔드포인트(/rpc, /events, /health)는 `Authorization: Bearer <token>` 검증을 강제한다.
//! - 와일드카드 CORS 헤더를 절대 발급하지 않는다.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_LENGTH, CONTENT_TYPE};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Frame, Incoming, SizeHint};

pub const MAX_RPC_BODY_BYTES: usize = 10 * 1024 * 1024;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{broadcast, mpsc, Notify};

use crate::error::AppError;
use crate::protocol::{ApprovalDecision, CreateSessionInput, SendPromptOptions};
use crate::state::OrchestratorState;

/// 기동 직후 stdout 첫 줄에 출력하는 핸드셰이크 페이로드.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidecarHandshake {
    pub port: u16,
    pub token: String,
    pub bridge_port: u16,
    pub version: String,
}

/// 256비트 난수 세션 토큰 생성(64 hex 문자).
pub fn generate_session_token() -> String {
    let mut hasher = Sha256::new();
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    hasher.update(uuid::Uuid::new_v4().as_bytes());
    hasher.update(
        chrono::Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .to_le_bytes(),
    );
    hex::encode(hasher.finalize())
}

/// 고정 시간 바이트 비교(타이밍 누출 방지).
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_authorized(req: &Request<Incoming>, expected_token: &str) -> bool {
    let Some(raw) = req.headers().get(AUTHORIZATION) else {
        return false;
    };
    let Ok(header_str) = raw.to_str() else {
        return false;
    };
    let Some(presented) = header_str.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(presented.as_bytes(), expected_token.as_bytes())
}

enum ResponseBody {
    Full(Full<Bytes>),
    Stream(mpsc::Receiver<Bytes>),
}

impl Body for ResponseBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match &mut *self {
            ResponseBody::Full(full) => Pin::new(full).poll_frame(cx),
            ResponseBody::Stream(rx) => match rx.poll_recv(cx) {
                Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
        }
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            ResponseBody::Full(full) => full.size_hint(),
            ResponseBody::Stream(_) => SizeHint::default(),
        }
    }
}

fn json_response(status: StatusCode, body: &Value) -> Response<ResponseBody> {
    let bytes = Bytes::from(body.to_string());
    let len = bytes.len();
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json; charset=utf-8")
        .header(CONTENT_LENGTH, len)
        .header(CACHE_CONTROL, "no-store")
        .body(ResponseBody::Full(Full::new(bytes)))
        .unwrap_or_else(|_| Response::new(ResponseBody::Full(Full::new(Bytes::new()))))
}

#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionIdParam {
    session_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendPromptParams {
    session_id: String,
    prompt: String,
    options: SendPromptOptions,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SteerWorkerParams {
    worker_id: String,
    instruction: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelTurnParams {
    target_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResolveApprovalParams {
    approval_id: String,
    decision: ApprovalDecision,
}

pub struct SidecarServer {
    port: u16,
    token: String,
    listener: std::net::TcpListener,
    state: Arc<OrchestratorState>,
    shutdown: Arc<Notify>,
}

impl SidecarServer {
    pub fn bind(port: u16, token: String, state: Arc<OrchestratorState>) -> Result<Self, AppError> {
        let listener = std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port)))
            .map_err(|e| AppError::Unknown {
                raw_detail: format!("control server bind failed on port {port}: {e}"),
                message: format!("사이드카 제어 포트 바인딩에 실패했습니다: {e}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;

        listener
            .set_nonblocking(true)
            .map_err(|e| AppError::Unknown {
                raw_detail: format!("set_nonblocking failed: {e}"),
                message: format!("사이드카 소켓 non-blocking 설정에 실패했습니다: {e}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?;

        let actual_port = listener
            .local_addr()
            .map(|addr| addr.port())
            .unwrap_or(port);
        Ok(Self {
            port: actual_port,
            token,
            listener,
            state,
            shutdown: Arc::new(Notify::new()),
        })
    }

    pub fn handshake(&self) -> SidecarHandshake {
        SidecarHandshake {
            port: self.port,
            token: self.token.clone(),
            bridge_port: self.state.bridge_port(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    pub fn shutdown_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.shutdown)
    }

    pub async fn run(self) {
        let listener = match tokio::net::TcpListener::from_std(self.listener) {
            Ok(listener) => listener,
            Err(err) => {
                tracing::error!(target: "agy_sidecar::server", "invalid listener: {err}");
                return;
            }
        };

        let token = Arc::new(self.token);
        let state = self.state;
        let shutdown = self.shutdown;

        loop {
            tokio::select! {
                _ = shutdown.notified() => {
                    state.close_all_sessions().await;
                    break;
                }
                accepted = listener.accept() => {
                    let (stream, _peer) = match accepted {
                        Ok(pair) => pair,
                        Err(err) => {
                            tracing::warn!(target: "agy_sidecar::server", "accept failed: {err}");
                            continue;
                        }
                    };
                    let token = Arc::clone(&token);
                    let state = Arc::clone(&state);
                    let shutdown = Arc::clone(&shutdown);
                    tokio::spawn(async move {
                        let io = TokioIo::new(stream);
                        let svc = hyper::service::service_fn(move |req| {
                            let token = Arc::clone(&token);
                            let state = Arc::clone(&state);
                            let shutdown = Arc::clone(&shutdown);
                            async move {
                                Ok::<_, Infallible>(handle_request(req, &token, &state, &shutdown).await)
                            }
                        });
                        if let Err(err) = hyper::server::conn::http1::Builder::new()
                            .serve_connection(io, svc)
                            .await
                        {
                            tracing::debug!(target: "agy_sidecar::server", "conn closed: {err}");
                        }
                    });
                }
            }
        }
    }
}

async fn handle_request(
    req: Request<Incoming>,
    expected_token: &str,
    state: &Arc<OrchestratorState>,
    shutdown: &Arc<Notify>,
) -> Response<ResponseBody> {
    if !is_authorized(&req, expected_token) {
        return json_response(
            StatusCode::UNAUTHORIZED,
            &json!({ "error": "Unauthorized: missing or invalid Bearer token" }),
        );
    }

    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);

    match (method, path.as_str()) {
        (Method::GET, "/health") => {
            let sessions = state.list_sessions().await;
            json_response(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "version": env!("CARGO_PKG_VERSION"),
                    "bridgePort": state.bridge_port(),
                    "activeSessions": sessions.len(),
                }),
            )
        }
        (Method::GET, "/events") => handle_sse(state, query),
        (Method::POST, "/rpc") => handle_rpc(req, state, shutdown).await,
        _ => json_response(
            StatusCode::NOT_FOUND,
            &json!({ "error": format!("route not found: {path}") }),
        ),
    }
}

fn extract_query_param(query: Option<&str>, key: &str) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        let mut parts = pair.splitn(2, '=');
        if parts.next() == Some(key) {
            if let Some(val) = parts.next() {
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn build_pending_approval_frames(
    state: &Arc<OrchestratorState>,
    filter_session: Option<&str>,
) -> Vec<Bytes> {
    let mut frames = Vec::new();
    for event in state.pending_approval_events(filter_session) {
        if let Ok(serialized) = serde_json::to_string(&event) {
            frames.push(Bytes::from(format!("data: {serialized}\n\n")));
        }
    }
    frames
}

fn handle_sse(state: &Arc<OrchestratorState>, query: Option<String>) -> Response<ResponseBody> {
    let filter_session = extract_query_param(query.as_deref(), "sessionId");
    let mut rx = state.subscribe();
    let (tx, body_rx) = mpsc::channel::<Bytes>(128);
    let state_for_sse = Arc::clone(state);

    tokio::spawn(async move {
        if tx
            .send(Bytes::from_static(b": connected\n\n"))
            .await
            .is_err()
        {
            return;
        }
        // 재접속/초기 구독 시 이미 대기 중인 승인 요청 스냅샷을 즉시 재동기화한다.
        for frame in build_pending_approval_frames(&state_for_sse, filter_session.as_deref()) {
            if tx.send(frame).await.is_err() {
                return;
            }
        }

        let mut keepalive = tokio::time::interval(Duration::from_secs(15));
        loop {
            tokio::select! {
                _ = keepalive.tick() => {
                    if tx.send(Bytes::from_static(b": keepalive\n\n")).await.is_err() {
                        break;
                    }
                }
                recv = rx.recv() => {
                    match recv {
                        Ok(event) => {
                            if let Some(ref target) = filter_session {
                                if event.session_id() != target.as_str() {
                                    continue;
                                }
                            }
                            if let Ok(serialized) = serde_json::to_string(&event) {
                                let frame = format!("data: {serialized}\n\n");
                                if tx.send(Bytes::from(frame)).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            tracing::warn!(target: "agy_sidecar::sse", "SSE lagged by {skipped} events; resyncing pending approvals");
                            for frame in build_pending_approval_frames(
                                &state_for_sse,
                                filter_session.as_deref(),
                            ) {
                                if tx.send(frame).await.is_err() {
                                    return;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(CACHE_CONTROL, "no-cache")
        .body(ResponseBody::Stream(body_rx))
        .unwrap_or_else(|_| Response::new(ResponseBody::Full(Full::new(Bytes::new()))))
}

async fn handle_rpc(
    req: Request<Incoming>,
    state: &Arc<OrchestratorState>,
    shutdown: &Arc<Notify>,
) -> Response<ResponseBody> {
    if let Some(len_val) = req.headers().get(CONTENT_LENGTH) {
        if let Ok(len_str) = len_val.to_str() {
            if let Ok(declared_len) = len_str.trim().parse::<usize>() {
                if declared_len > MAX_RPC_BODY_BYTES {
                    return json_response(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        &rpc_error(
                            Value::Null,
                            -32600,
                            &format!(
                                "request body exceeds maximum allowed size ({MAX_RPC_BODY_BYTES} bytes)"
                            ),
                            None,
                        ),
                    );
                }
            }
        }
    }

    let collected = match Limited::new(req.into_body(), MAX_RPC_BODY_BYTES)
        .collect()
        .await
    {
        Ok(c) => c.to_bytes(),
        Err(err) => {
            if err.downcast_ref::<LengthLimitError>().is_some() {
                return json_response(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    &rpc_error(
                        Value::Null,
                        -32600,
                        &format!(
                            "request body exceeds maximum allowed size ({MAX_RPC_BODY_BYTES} bytes)"
                        ),
                        None,
                    ),
                );
            }
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(
                    Value::Null,
                    -32700,
                    &format!("failed to read body: {err}"),
                    None,
                ),
            );
        }
    };

    let parsed: JsonRpcRequest = match serde_json::from_slice(&collected) {
        Ok(req) => req,
        Err(err) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &rpc_error(
                    Value::Null,
                    -32700,
                    &format!("invalid JSON-RPC payload: {err}"),
                    None,
                ),
            );
        }
    };

    let id = parsed.id.unwrap_or(Value::Null);
    if parsed.jsonrpc != "2.0" {
        return json_response(
            StatusCode::BAD_REQUEST,
            &rpc_error(id, -32600, "jsonrpc must be '2.0'", None),
        );
    }

    let result = dispatch_rpc(state, shutdown, &parsed.method, parsed.params).await;
    match result {
        Ok(value) => json_response(
            StatusCode::OK,
            &json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": value,
            }),
        ),
        Err(err) => {
            let data = serde_json::to_value(&err).ok();
            json_response(
                StatusCode::OK,
                &rpc_error(id, err.jsonrpc_code(), err.user_message(), data),
            )
        }
    }
}

fn rpc_error(id: Value, code: i32, message: &str, data: Option<Value>) -> Value {
    let mut err_obj = json!({
        "code": code,
        "message": message,
    });
    if let (Some(map), Some(extra)) = (err_obj.as_object_mut(), data) {
        map.insert("data".into(), extra);
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": err_obj,
    })
}

fn parse_params<T: for<'de> Deserialize<'de>>(params: Value) -> Result<T, AppError> {
    serde_json::from_value(params).map_err(|err| AppError::RpcError {
        code: -32602,
        endpoint: "sidecar://rpc".into(),
        detail: err.to_string(),
        message: format!("잘못된 RPC 매개변수입니다: {err}"),
        timestamp: chrono::Utc::now().to_rfc3339(),
    })
}

async fn dispatch_rpc(
    state: &Arc<OrchestratorState>,
    shutdown: &Arc<Notify>,
    method: &str,
    params: Value,
) -> Result<Value, AppError> {
    match method {
        "preflight.run" => {
            let statuses = crate::process::preflight::probe_all().await?;
            serde_json::to_value(statuses).map_err(ser_err)
        }
        "session.create" => {
            let input: CreateSessionInput = parse_params(params)?;
            let info = state.create_session(input).await?;
            serde_json::to_value(info).map_err(ser_err)
        }
        "session.close" => {
            let p: SessionIdParam = parse_params(params)?;
            state.close_session(p.session_id).await?;
            Ok(json!({ "ok": true }))
        }
        "session.status" => {
            let sessions = state.list_sessions().await;
            Ok(json!({
                "bridgePort": state.bridge_port(),
                "sessions": sessions,
            }))
        }
        "prompt.send" => {
            let p: SendPromptParams = parse_params(params)?;
            let turn_id = state.send_prompt(p.session_id, p.prompt, p.options).await?;
            Ok(json!({ "ok": true, "turnId": turn_id }))
        }
        "worker.steer" => {
            let p: SteerWorkerParams = parse_params(params)?;
            state.steer_worker(p.worker_id, p.instruction).await?;
            Ok(json!({ "ok": true }))
        }
        "turn.cancel" => {
            let p: CancelTurnParams = parse_params(params)?;
            state.cancel_turn(p.target_id).await?;
            Ok(json!({ "ok": true }))
        }
        "approval.resolve" => {
            let p: ResolveApprovalParams = parse_params(params)?;
            state.resolve_approval(p.approval_id, p.decision).await?;
            Ok(json!({ "ok": true }))
        }
        "shutdown" => {
            shutdown.notify_waiters();
            Ok(json!({ "ok": true }))
        }
        _ => Err(AppError::RpcError {
            code: -32601,
            endpoint: "sidecar://rpc".into(),
            detail: format!("method not found: {method}"),
            message: format!("지원하지 않는 사이드카 RPC 메서드입니다: {method}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        }),
    }
}

fn ser_err(err: serde_json::Error) -> AppError {
    AppError::Unknown {
        raw_detail: err.to_string(),
        message: format!("응답 직렬화 오류: {err}"),
        timestamp: chrono::Utc::now().to_rfc3339(),
    }
}
