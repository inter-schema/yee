//! rmcp >= 2.0.0 Streamable HTTP MCP 브리지 (Agy → Codex / Command Code 워커 위임, ADR-05).
//!
//! 127.0.0.1:0 에 MCP 서버를 띄우고, ACP `session/new` 의 `mcpServers` 로
//! 세션별 URL(`/s/<session>/mcp`)을 넘긴다. agy 오케스트레이터는
//! `codex_run_task` / `cmdc_run_task` 도구로 워커에 턴을 위임한다.
//!
//! 보안: rmcp >= 2.0.0 고정(CVE-2026-42559 회피). Host/Origin 검증은
//! rmcp 기본값(loopback 전용)을 그대로 사용한다.

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use hyper_util::rt::TokioIo;
use rmcp::handler::server::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerInfo};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{tool, tool_handler, tool_router, ErrorData, ServerHandler};
use serde::Deserialize;

use crate::error::AppError;

/// MCP 도구가 호출하는 런타임 훅.
pub trait BridgeBackend: Send + Sync + 'static {
    fn run_codex_task(&self, session_id: &str, task: &str) -> BridgeFuture<'_, String>;
    fn steer_codex_task(&self, session_id: &str, instruction: &str) -> BridgeFuture<'_, String>;
    fn cancel_codex_task(&self, session_id: &str) -> BridgeFuture<'_, String>;
    fn run_cmdc_task(&self, session_id: &str, task: &str) -> BridgeFuture<'_, String> {
        let _ = (session_id, task);
        Box::pin(async { Err("cmdc delegation is not configured".to_string()) })
    }
}

/// 브리지 훅이 돌려주는 future 별칭.
pub type BridgeFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct RunTaskParams {
    /// 워커에게 맡길 작업 설명(한국어/영어 모두 가능)
    pub task: String,
}

#[derive(Debug, Deserialize, rmcp::schemars::JsonSchema)]
pub struct SteerParams {
    /// 진행 중인 Codex 턴에 주입할 추가 지시
    pub instruction: String,
}

#[derive(Debug, Default, Deserialize, rmcp::schemars::JsonSchema)]
pub struct CancelParams {}

/// 세션 하나에 묶인 MCP 핸들러.
#[derive(Clone)]
pub struct BridgeHandler {
    backend: Arc<dyn BridgeBackend>,
    session_id: String,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl BridgeHandler {
    pub fn new(backend: Arc<dyn BridgeBackend>, session_id: String) -> Self {
        Self {
            backend,
            session_id,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Delegate a coding task to the Codex app-server worker. The worker edits files in an isolated worktree and streams progress to the UI. Returns the worker's final answer."
    )]
    async fn codex_run_task(
        &self,
        Parameters(params): Parameters<RunTaskParams>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .backend
            .run_codex_task(&self.session_id, &params.task)
            .await
        {
            Ok(text) => Ok(CallToolResult::success(vec![ContentBlock::text(text)])),
            Err(err) => Ok(CallToolResult::error(vec![ContentBlock::text(err)])),
        }
    }

    #[tool(description = "Send an additional instruction to the running Codex worker turn.")]
    async fn codex_steer_task(
        &self,
        Parameters(params): Parameters<SteerParams>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .backend
            .steer_codex_task(&self.session_id, &params.instruction)
            .await
        {
            Ok(text) => Ok(CallToolResult::success(vec![ContentBlock::text(text)])),
            Err(err) => Ok(CallToolResult::error(vec![ContentBlock::text(err)])),
        }
    }

    #[tool(description = "Cancel the running Codex worker turn immediately.")]
    async fn codex_cancel_task(
        &self,
        Parameters(_params): Parameters<CancelParams>,
    ) -> Result<CallToolResult, ErrorData> {
        match self.backend.cancel_codex_task(&self.session_id).await {
            Ok(text) => Ok(CallToolResult::success(vec![ContentBlock::text(text)])),
            Err(err) => Ok(CallToolResult::error(vec![ContentBlock::text(err)])),
        }
    }

    #[tool(
        description = "Delegate a coding task to the Command Code (cmdc) ACP sub-agent in the session workspace and return its final response."
    )]
    async fn cmdc_run_task(
        &self,
        Parameters(params): Parameters<RunTaskParams>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .backend
            .run_cmdc_task(&self.session_id, &params.task)
            .await
        {
            Ok(text) => Ok(CallToolResult::success(vec![ContentBlock::text(text)])),
            Err(err) => Ok(CallToolResult::error(vec![ContentBlock::text(err)])),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for BridgeHandler {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "agy-studio-bridge",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Local orchestration bridge: delegate coding work to the Codex app-server or Command Code ACP worker.",
            )
    }
}

type BridgeService = StreamableHttpService<BridgeHandler, LocalSessionManager>;

/// 127.0.0.1 의 OS 할당 포트에 바인딩된 브리지 러너.
pub struct McpBridgeRunner {
    port: u16,
    listener: std::net::TcpListener,
    backend: Arc<dyn BridgeBackend>,
}

impl McpBridgeRunner {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// 연결을 받아 MCP 세션별 서비스로 라우팅한다(무기한 실행).
    pub async fn run(self) {
        let listener = match tokio::net::TcpListener::from_std(self.listener) {
            Ok(listener) => listener,
            Err(err) => {
                tracing::warn!(target: "agy_sidecar::mcp", "bridge listener invalid: {err}");
                return;
            }
        };

        let services: Arc<Mutex<HashMap<String, BridgeService>>> =
            Arc::new(Mutex::new(HashMap::new()));

        loop {
            let (stream, _peer) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(err) => {
                    tracing::warn!(target: "agy_sidecar::mcp", "bridge accept failed: {err}");
                    continue;
                }
            };

            let backend = Arc::clone(&self.backend);
            let services = Arc::clone(&services);
            tokio::spawn(async move {
                let io = TokioIo::new(stream);
                let service = hyper::service::service_fn(
                    move |req: hyper::Request<hyper::body::Incoming>| {
                        let backend = Arc::clone(&backend);
                        let services = Arc::clone(&services);
                        async move {
                            let session_id = session_from_path(req.uri().path());
                            let service = service_for(&services, &backend, &session_id);
                            Ok::<_, Infallible>(service.handle(req).await)
                        }
                    },
                );
                if let Err(err) = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, service)
                    .await
                {
                    tracing::debug!(target: "agy_sidecar::mcp", "bridge connection closed: {err}");
                }
            });
        }
    }
}

/// 127.0.0.1:0 에 브리지를 바인딩한다(포트는 즉시 확정됨).
pub fn bind(backend: Arc<dyn BridgeBackend>) -> Result<McpBridgeRunner, AppError> {
    let listener =
        std::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).map_err(|e| {
            AppError::Unknown {
                raw_detail: "tcp bind failed".into(),
                message: format!("failed to bind local MCP bridge: {e}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            }
        })?;

    listener
        .set_nonblocking(true)
        .map_err(|e| AppError::Unknown {
            raw_detail: "set_nonblocking failed".into(),
            message: format!("failed to configure local MCP bridge listener: {e}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        })?;

    let port = listener.local_addr().map(|addr| addr.port()).unwrap_or(0);
    Ok(McpBridgeRunner {
        port,
        listener,
        backend,
    })
}

/// 노출 MCP 도구 목록.
pub fn exposed_tools() -> Vec<&'static str> {
    vec![
        "codex_run_task",
        "codex_steer_task",
        "codex_cancel_task",
        "cmdc_run_task",
    ]
}

fn session_from_path(path: &str) -> String {
    path.trim_start_matches('/')
        .strip_prefix("s/")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default()
        .to_string()
}

fn service_for(
    services: &Arc<Mutex<HashMap<String, BridgeService>>>,
    backend: &Arc<dyn BridgeBackend>,
    session_id: &str,
) -> BridgeService {
    let mut guard = match services.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };

    guard
        .entry(session_id.to_string())
        .or_insert_with(|| {
            let backend = Arc::clone(backend);
            let session = session_id.to_string();
            StreamableHttpService::new(
                move || Ok(BridgeHandler::new(Arc::clone(&backend), session.clone())),
                Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default(),
            )
        })
        .clone()
}
