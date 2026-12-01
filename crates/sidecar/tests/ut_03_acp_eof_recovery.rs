#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;

use agy_orchestrator_sidecar::engines::jsonrpc::{rpc_error, JsonRpcClient};
use agy_orchestrator_sidecar::error::AppError;
use agy_orchestrator_sidecar::protocol::StreamEvent;

fn spawn_sleep_and_exit_command() -> (&'static Path, Vec<String>) {
    #[cfg(unix)]
    {
        (
            Path::new("sh"),
            vec!["-c".to_string(), "sleep 0.15; exit 1".to_string()],
        )
    }
    #[cfg(windows)]
    {
        (
            Path::new("cmd"),
            vec![
                "/C".to_string(),
                "ping -n 2 127.0.0.1 >NUL & exit /b 1".to_string(),
            ],
        )
    }
}

fn spawn_silent_hang_command() -> (&'static Path, Vec<String>) {
    #[cfg(unix)]
    {
        (Path::new("sh"), vec!["-c".to_string(), "sleep 10".to_string()])
    }
    #[cfg(windows)]
    {
        (
            Path::new("cmd"),
            vec![
                "/C".to_string(),
                "ping -n 10 127.0.0.1 >NUL".to_string(),
            ],
        )
    }
}

#[tokio::test]
async fn ut_03_idle_eof_fires_handler_and_surfaces_rpc_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (prog, args) = spawn_sleep_and_exit_command();
    let endpoint = "test://acp/stdio";
    let client = JsonRpcClient::spawn(prog, &args, dir.path(), endpoint).expect("spawn");

    let captured_events: Arc<Mutex<Vec<StreamEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let events_sink = Arc::clone(&captured_events);
    let notify = Arc::new(tokio::sync::Notify::new());
    let notify_eof = Arc::clone(&notify);

    client.set_eof_handler(Arc::new(move |detail| {
        events_sink.lock().unwrap().push(StreamEvent::Error {
            session_id: "sess-idle-eof".into(),
            error: rpc_error(-32099, endpoint, detail, "ACP idle EOF"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
        notify_eof.notify_one();
    }));

    // 유휴 상태(진행 중인 RPC 없음)에서 자식 프로세스가 종료되었을 때도 EOF 핸들러가 즉시 호출되어야 한다.
    tokio::time::timeout(Duration::from_secs(3), notify.notified())
        .await
        .expect("idle EOF handler must fire when child exits");

    let events = captured_events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events.first(),
        Some(StreamEvent::Error {
            error: AppError::RpcError { code: -32099, .. },
            ..
        })
    ));

    // 종료된 프로세스에 후속 요청 시 깔끔한 오류 반환 확인
    let err = client
        .request_with_timeout("session/prompt", json!({}), Duration::from_millis(200))
        .await
        .expect_err("request after EOF must fail");
    assert!(!err.to_string().is_empty());
}

#[tokio::test]
async fn ut_03_silent_child_request_times_out_and_cancel_unblocks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (prog, args) = spawn_silent_hang_command();
    let client =
        JsonRpcClient::spawn(prog, &args, dir.path(), "test://timeout/stdio").expect("spawn");

    let timeout_err = client
        .request_with_timeout("initialize", json!({}), Duration::from_millis(120))
        .await
        .expect_err("silent child request must time out");
    assert!(
        matches!(timeout_err, AppError::Timeout { timeout_ms: 120, .. }),
        "expected AppError::Timeout(120ms), got: {timeout_err:?}"
    );

    let client_cancel = Arc::clone(&client);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        client_cancel.cancel_pending("test cancel");
    });

    let cancel_err = client
        .request_with_timeout("session/prompt", json!({}), Duration::from_secs(5))
        .await
        .expect_err("cancel_pending must unblock waiting request");
    assert!(
        matches!(cancel_err, AppError::Cancelled { .. }),
        "expected AppError::Cancelled, got: {cancel_err:?}"
    );
}
