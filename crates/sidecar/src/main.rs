use std::io::Write;
use std::sync::Arc;

use agy_orchestrator_sidecar::init_stderr_logger;
use agy_orchestrator_sidecar::server::{generate_session_token, SidecarServer};
use agy_orchestrator_sidecar::state::OrchestratorState;

fn parse_port_arg() -> u16 {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--port" {
            if let Some(val) = args.next() {
                if let Ok(port) = val.parse::<u16>() {
                    return port;
                }
            }
        } else if let Some(rest) = arg.strip_prefix("--port=") {
            if let Ok(port) = rest.parse::<u16>() {
                return port;
            }
        }
    }
    0
}

#[tokio::main]
async fn main() {
    init_stderr_logger();

    let port = parse_port_arg();
    let token = generate_session_token();
    let state = Arc::new(OrchestratorState::new());
    state.attach();

    let server = match SidecarServer::bind(port, token, Arc::clone(&state)) {
        Ok(server) => server,
        Err(err) => {
            tracing::error!("sidecar failed to bind: {err}");
            std::process::exit(1);
        }
    };

    let handshake = server.handshake();
    match serde_json::to_string(&handshake) {
        Ok(line) => {
            let mut stdout = std::io::stdout().lock();
            if writeln!(stdout, "{line}").is_err() || stdout.flush().is_err() {
                std::process::exit(1);
            }
        }
        Err(err) => {
            tracing::error!("failed to serialize handshake: {err}");
            std::process::exit(1);
        }
    }

    let shutdown = server.shutdown_handle();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        shutdown.notify_waiters();
    });

    server.run().await;
}
