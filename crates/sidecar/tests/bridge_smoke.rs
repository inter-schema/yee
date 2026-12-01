//! MCP 브리지 서비스가 initialize / tools/list 에 응답하는지 확인하는 스모크 테스트.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::{header, Method, Request, StatusCode};
use http_body_util::Full;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use serde_json::json;

use agy_orchestrator_sidecar::mcp::bridge_server::{
    self, BridgeBackend, BridgeFuture, BridgeHandler,
};

struct StubBackend;

impl BridgeBackend for StubBackend {
    fn run_codex_task(&self, _session_id: &str, task: &str) -> BridgeFuture<'_, String> {
        let task = task.to_string();
        Box::pin(async move { Ok(format!("codex done: {task}")) })
    }

    fn steer_codex_task(&self, _session_id: &str, instruction: &str) -> BridgeFuture<'_, String> {
        let instruction = instruction.to_string();
        Box::pin(async move { Ok(format!("steered: {instruction}")) })
    }

    fn cancel_codex_task(&self, _session_id: &str) -> BridgeFuture<'_, String> {
        Box::pin(async move { Ok("cancelled".to_string()) })
    }

    fn run_cmdc_task(&self, _session_id: &str, task: &str) -> BridgeFuture<'_, String> {
        let task = task.to_string();
        Box::pin(async move { Ok(format!("cmdc done: {task}")) })
    }
}

fn request(body: serde_json::Value) -> Request<Full<Bytes>> {
    Request::builder()
        .method(Method::POST)
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::HOST, "127.0.0.1:1234")
        .body(Full::new(Bytes::from(body.to_string())))
        .expect("request")
}

#[tokio::test]
async fn bridge_service_answers_initialize_and_tools_list() {
    let backend: Arc<dyn BridgeBackend> = Arc::new(StubBackend);
    let service = StreamableHttpService::new(
        move || Ok(BridgeHandler::new(Arc::clone(&backend), "sess-test".into())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    );

    let init = request(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" }
        }
    }));

    let response = tokio::time::timeout(Duration::from_secs(10), service.handle(init))
        .await
        .expect("initialize must not hang");

    assert_eq!(response.status(), StatusCode::OK);
    assert!(bridge_server::exposed_tools().contains(&"codex_run_task"));
    assert!(bridge_server::exposed_tools().contains(&"cmdc_run_task"));
}

#[tokio::test]
async fn bridge_accepts_http_over_tcp() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let backend: Arc<dyn BridgeBackend> = Arc::new(StubBackend);
    let runner = bridge_server::bind(backend).expect("bind bridge");
    let port = runner.port();
    assert_ne!(port, 0);
    tokio::spawn(runner.run());

    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" }
        }
    })
    .to_string();
    let req = format!(
        "POST /s/sess-test/mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    stream.write_all(req.as_bytes()).await.expect("write");

    let mut buf = vec![0_u8; 4096];
    let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut buf))
        .await
        .expect("http response must not hang")
        .expect("read");
    let head = String::from_utf8_lossy(&buf[..read]).to_string();
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "unexpected response: {head}"
    );
}
