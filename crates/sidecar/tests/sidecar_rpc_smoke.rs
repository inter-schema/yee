//! 사이드카 HTTP JSON-RPC 2.0 + Bearer 인증 + SSE 스트림 + AppError camelCase 직렬화 통합 테스트.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use agy_orchestrator_sidecar::server::{generate_session_token, SidecarServer};
use agy_orchestrator_sidecar::state::OrchestratorState;

async fn http_post_json(port: u16, path: &str, auth: Option<&str>, body: &Value) -> (u16, String) {
    let payload = body.to_string();
    let auth_header = auth
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    stream.write_all(req.as_bytes()).await.expect("write");

    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut raw))
        .await
        .expect("read timeout")
        .expect("read");

    let text = String::from_utf8_lossy(&raw).to_string();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_str = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_string())
        .unwrap_or_default();
    (status, body_str)
}

#[tokio::test]
async fn sidecar_enforces_bearer_auth_and_handles_rpc_and_sse() {
    let state = Arc::new(OrchestratorState::new());
    state.attach();
    let token = generate_session_token();
    let server = SidecarServer::bind(0, token.clone(), Arc::clone(&state)).expect("bind");
    let hs = server.handshake();
    assert_ne!(hs.port, 0);
    assert_ne!(hs.bridge_port, 0);
    assert_eq!(hs.token, token);

    let shutdown = server.shutdown_handle();
    tokio::spawn(server.run());

    // 1. 무인증 요청은 401 거부
    let (status_unauth, _) = http_post_json(
        hs.port,
        "/rpc",
        None,
        &json!({"jsonrpc":"2.0","id":1,"method":"session.status","params":{}}),
    )
    .await;
    assert_eq!(status_unauth, 401);

    // 2. 잘못된 워크스페이스 -> 구조화된 camelCase AppError 반환([object Object] 방지)
    let (status_err, body_err) = http_post_json(
        hs.port,
        "/rpc",
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session.create",
            "params": {
                "mode": "agy-codex",
                "workspacePath": "/definitely-missing-workspace-path-xyz",
                "permissionMode": "default",
                "sandboxMode": "workspace-write"
            }
        }),
    )
    .await;
    assert_eq!(status_err, 200);
    let err_json: Value = serde_json::from_str(&body_err).expect("json error");
    assert_eq!(err_json["error"]["data"]["kind"], "unknown");
    assert!(err_json["error"]["data"]["rawDetail"].is_string());
    assert!(err_json["error"]["data"].get("raw_detail").is_none());

    // 3. 실제 임시 디렉터리로 세션 생성 + SSE 연결 + fault 이벤트 수신
    let tmp = tempfile::tempdir().expect("tempdir");
    let (status_ok, body_ok) = http_post_json(
        hs.port,
        "/rpc",
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "session.create",
            "params": {
                "mode": "agy-codex",
                "workspacePath": tmp.path().to_string_lossy(),
                "permissionMode": "default",
                "sandboxMode": "workspace-write"
            }
        }),
    )
    .await;
    assert_eq!(status_ok, 200);
    let created: Value = serde_json::from_str(&body_ok).expect("created json");
    let session_id = created["result"]["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();

    // SSE 스트림 구독
    let mut sse_stream = tokio::net::TcpStream::connect(("127.0.0.1", hs.port))
        .await
        .expect("connect sse");
    let sse_req = format!(
        "GET /events?sessionId={session_id} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nAccept: text/event-stream\r\n\r\n",
        hs.port
    );
    sse_stream
        .write_all(sse_req.as_bytes())
        .await
        .expect("write sse");

    let mut head_buf = vec![0_u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(5), sse_stream.read(&mut head_buf))
        .await
        .expect("sse head timeout")
        .expect("sse read");
    let head = String::from_utf8_lossy(&head_buf[..n]).to_string();
    assert!(head.contains("200 OK"), "unexpected SSE head: {head}");
    assert!(head.contains("text/event-stream"));

    // 시뮬레이션 오류 이벤트 발생 -> SSE로 camelCase AppError 수신 확인
    let (status_prompt, _) = http_post_json(
        hs.port,
        "/rpc",
        Some(&token),
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "prompt.send",
            "params": {
                "sessionId": session_id,
                "prompt": "test fault",
                "options": {
                    "permissionMode": "default",
                    "sandboxMode": "workspace-write",
                    "simulateErrorKind": "timeout"
                }
            }
        }),
    )
    .await;
    assert_eq!(status_prompt, 200);

    let mut event_buf = vec![0_u8; 2048];
    let mut accumulated = String::new();
    for _ in 0..5 {
        let m = tokio::time::timeout(Duration::from_secs(3), sse_stream.read(&mut event_buf))
            .await
            .expect("sse event timeout")
            .expect("sse event read");
        if m == 0 {
            break;
        }
        accumulated.push_str(&String::from_utf8_lossy(&event_buf[..m]));
        if accumulated.contains("timeoutMs") {
            break;
        }
    }
    assert!(
        accumulated.contains("\"type\":\"error\"") && accumulated.contains("\"timeoutMs\":5000"),
        "expected camelCase timeout error in SSE, got: {accumulated}"
    );

    // 4. 대기 중인 승인 요청이 있는 상태에서 SSE 새 구독 시 스냅샷 즉시 전송 확인 (#6)
    let pending_approval_id = format!("appr-smoke-{}", uuid::Uuid::new_v4());
    let rx_wait = state.approvals.register(agy_orchestrator_sidecar::protocol::ApprovalRequest {
        id: pending_approval_id.clone(),
        session_id: session_id.clone(),
        source: agy_orchestrator_sidecar::protocol::EngineSource::Codex,
        kind: agy_orchestrator_sidecar::protocol::ApprovalKind::ExecCommand,
        summary: "Smoke approval snapshot".into(),
        payload_preview: "cargo check".into(),
        timestamp: chrono::Utc::now().to_rfc3339(),
        status: agy_orchestrator_sidecar::protocol::ApprovalStatus::Pending,
        worktree_path: None,
        target_file: None,
    });

    let mut sse_resync = tokio::net::TcpStream::connect(("127.0.0.1", hs.port))
        .await
        .expect("connect sse resync");
    sse_resync
        .write_all(sse_req.as_bytes())
        .await
        .expect("write sse resync");

    let mut resync_buf = vec![0_u8; 4096];
    let mut resync_acc = String::new();
    for _ in 0..4 {
        let m = tokio::time::timeout(Duration::from_secs(3), sse_resync.read(&mut resync_buf))
            .await
            .expect("sse resync timeout")
            .expect("sse resync read");
        if m == 0 {
            break;
        }
        resync_acc.push_str(&String::from_utf8_lossy(&resync_buf[..m]));
        if resync_acc.contains(&pending_approval_id) {
            break;
        }
    }
    assert!(
        resync_acc.contains(&pending_approval_id),
        "expected pending approval snapshot on SSE subscribe, got: {resync_acc}"
    );
    drop(rx_wait);

    // 5. 10 MB 초과 RPC 페이로드는 HTTP 413 거부 (#15)
    let oversized_len = agy_orchestrator_sidecar::server::MAX_RPC_BODY_BYTES + 1024;
    let mut oversized_stream = tokio::net::TcpStream::connect(("127.0.0.1", hs.port))
        .await
        .expect("connect oversized");
    let oversized_req = format!(
        "POST /rpc HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {oversized_len}\r\nConnection: close\r\n\r\n",
        hs.port
    );
    oversized_stream
        .write_all(oversized_req.as_bytes())
        .await
        .expect("write oversized headers");
    let mut resp_413 = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), oversized_stream.read_to_end(&mut resp_413))
        .await
        .expect("read 413 timeout")
        .expect("read 413");
    let resp_413_text = String::from_utf8_lossy(&resp_413);
    assert!(
        resp_413_text.starts_with("HTTP/1.1 413"),
        "expected HTTP 413 for >10MB body, got: {resp_413_text}"
    );

    // 6. 정상 종료
    shutdown.notify_waiters();
}
