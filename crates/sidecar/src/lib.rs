pub mod engines;
pub mod error;
pub mod mcp;
pub mod process;
pub mod protocol;
pub mod server;
pub mod state;

use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

/// 로그를 stderr 전용으로 초기화한다(stdout은 핸드셰이크 JSON 1줄 전용).
pub fn init_stderr_logger() {
    let _ = tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                tracing_subscriber::EnvFilter::new("agy_orchestrator_sidecar=info,warn")
            }),
        )
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .try_init();
}
