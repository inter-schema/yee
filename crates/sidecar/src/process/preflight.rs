use std::time::Duration;

use crate::error::AppError;
use crate::protocol::{CliBinaryId, CliHealthState, CliStatus};

/// 스펙 문서 F-01 기준 CLI 탐사:
/// - agy: which("agy") → agy --version (타임아웃 적용)
/// - cmdc: which("cmdc") 우선, 미발견 시 PATH의 cmd를 찾되 System32 cmd.exe 배제 및
///         실제 `--version` 출력에 Command Code 시그니처가 있는 경우만 인정
/// - codex: which("codex") → codex --version (타임아웃 적용)
/// - git: which("git") → git --version (타임아웃 적용)
pub async fn probe_all() -> Result<Vec<CliStatus>, AppError> {
    let mut statuses = Vec::new();

    statuses.push(probe_agy().await?);
    statuses.push(probe_cmdc().await?);
    statuses.push(probe_codex().await?);
    statuses.push(probe_git().await?);

    Ok(statuses)
}

async fn probe_agy() -> Result<CliStatus, AppError> {
    let (path, version, latency, health) =
        match probe_binary_version("agy", "agy --version", 3000).await {
            Ok(v) => (
                Some(v.path),
                Some(v.version),
                v.latency_ms,
                CliHealthState::Healthy,
            ),
            Err(_) => (None, None, None, CliHealthState::Missing),
        };

    let health_missing = health == CliHealthState::Missing;

    Ok(CliStatus {
        id: CliBinaryId::Agy,
        display_name: "Agy Orchestrator CLI".into(),
        command: "agy --version".into(),
        binary_path: path.map(|p| p.display().to_string()),
        version,
        health,
        latency_ms: latency,
        protocol: "JSON-RPC 2.0 / MCP Host".into(),
        fix_instruction: if health_missing {
            Some("Install agy CLI and ensure it is on PATH.".into())
        } else {
            None
        },
    })
}

async fn probe_cmdc() -> Result<CliStatus, AppError> {
    // 1순위: cmdc
    if let Ok(v) = probe_binary_version("cmdc", "cmdc --version", 3000).await {
        return Ok(CliStatus {
            id: CliBinaryId::CmdC,
            display_name: "Command Code CLI (cmdc)".into(),
            command: "cmdc --version".into(),
            binary_path: Some(v.path.display().to_string()),
            version: Some(v.version),
            health: CliHealthState::Healthy,
            latency_ms: v.latency_ms,
            protocol: "ACP stdio (agent-client-protocol)".into(),
            fix_instruction: None,
        });
    }

    // 2순위: cmd (System32 cmd.exe 배제 + 실제 `--version` 출력에 Command Code 시그니처 검증)
    let candidate = find_cmdc_fallback_candidate();
    match candidate {
        Some(cmd_path) => {
            let cmd_posix = cmd_path.to_str().unwrap_or("").replace('\\', "/");
            match probe_path_with_timeout(&cmd_path, "cmd", "--version", 3000).await {
                Ok((stdout, stderr, latency)) if is_valid_cmdc_version_output(&stdout, &stderr) => {
                    let version_line = stdout
                        .lines()
                        .next()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .unwrap_or_else(|| stderr.lines().next().unwrap_or("").trim().to_string());
                    Ok(CliStatus {
                        id: CliBinaryId::CmdC,
                        display_name: "Command Code CLI (cmd wrapper)".into(),
                        command: format!("{cmd_posix} --version"),
                        binary_path: Some(cmd_path.display().to_string()),
                        version: Some(version_line),
                        health: CliHealthState::Healthy,
                        latency_ms: latency,
                        protocol: "ACP stdio (agent-client-protocol)".into(),
                        fix_instruction: None,
                    })
                }
                _ => Ok(CliStatus {
                    id: CliBinaryId::CmdC,
                    display_name: "Command Code CLI (not found)".into(),
                    command: "cmdc --version".into(),
                    binary_path: Some(cmd_path.display().to_string()),
                    version: None,
                    health: CliHealthState::Unhealthy,
                    latency_ms: None,
                    protocol: "ACP stdio (agent-client-protocol)".into(),
                    fix_instruction: Some(
                        "PATH의 `cmd` 출력에 Command Code 시그니처가 없습니다. 공식 `cmdc` 바이너리를 설치하세요.".into(),
                    ),
                }),
            }
        }
        None => Ok(CliStatus {
            id: CliBinaryId::CmdC,
            display_name: "Command Code CLI (not found)".into(),
            command: "cmdc --version".into(),
            binary_path: None,
            version: None,
            health: CliHealthState::Missing,
            latency_ms: None,
            protocol: "ACP stdio (agent-client-protocol)".into(),
            fix_instruction: Some(
                "winget install CommandCode.CLI 또는 공식 인스톨러로 cmdc를 설치하세요.".into(),
            ),
        }),
    }
}

async fn probe_codex() -> Result<CliStatus, AppError> {
    let (path, version, latency, health) =
        match probe_binary_version("codex", "codex --version", 3000).await {
            Ok(v) => (
                Some(v.path),
                Some(v.version),
                v.latency_ms,
                CliHealthState::Healthy,
            ),
            Err(_) => (None, None, None, CliHealthState::Missing),
        };

    let health_missing = health == CliHealthState::Missing;

    Ok(CliStatus {
        id: CliBinaryId::Codex,
        display_name: "OpenAI Codex CLI".into(),
        command: "codex --version".into(),
        binary_path: path.map(|p| p.display().to_string()),
        version,
        health,
        latency_ms: latency,
        protocol: "Codex app-server stdio JSON-RPC 2.0".into(),
        fix_instruction: if health_missing {
            Some("Install OpenAI Codex CLI and ensure it is on PATH.".into())
        } else {
            None
        },
    })
}

async fn probe_git() -> Result<CliStatus, AppError> {
    let (path, version, latency, health) =
        match probe_binary_version("git", "git --version", 2000).await {
            Ok(v) => (
                Some(v.path),
                Some(v.version),
                v.latency_ms,
                CliHealthState::Healthy,
            ),
            Err(_) => (None, None, None, CliHealthState::Missing),
        };

    let health_missing = health == CliHealthState::Missing;

    Ok(CliStatus {
        id: CliBinaryId::Git,
        display_name: "Git".into(),
        command: "git --version".into(),
        binary_path: path.map(|p| p.display().to_string()),
        version,
        health,
        latency_ms: latency,
        protocol: "porcelain/rev-parse".into(),
        fix_instruction: if health_missing {
            Some("Git을 설치하고 PATH에 추가하세요.".into())
        } else {
            None
        },
    })
}

struct VersionProbeResult {
    path: std::path::PathBuf,
    version: String,
    latency_ms: Option<u64>,
}

/// Command Code `--version` 실제 시그니처 검증(임의의 `cmd` 오탐 차단).
pub fn is_valid_cmdc_version_output(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}").to_lowercase();
    if combined.trim().is_empty()
        || combined.contains("microsoft windows")
        || combined.contains("command processor")
    {
        return false;
    }
    combined.contains("command code")
        || combined.contains("command-code")
        || combined.contains("cmdc")
}

/// PATH 우선, 없으면 공식 인스톨러의 사용자 설치 경로를 확인한다.
pub fn resolve_cli_path(name: &str) -> Option<std::path::PathBuf> {
    if let Ok(path) = which::which(name) {
        return Some(path);
    }

    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    match name {
        "agy" => {
            if let Some(local) = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from) {
                candidates.push(local.join("agy").join("bin").join("agy.exe"));
                candidates.push(local.join("Programs").join("agy").join("agy.exe"));
            }
        }
        "codex" => {
            if let Some(local) = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from) {
                candidates.push(
                    local
                        .join("Programs")
                        .join("OpenAI")
                        .join("Codex")
                        .join("bin")
                        .join("codex.exe"),
                );
            }
        }
        "cmdc" => {
            if let Some(app_data) = std::env::var_os("APPDATA").map(std::path::PathBuf::from) {
                candidates.push(app_data.join("npm").join("cmdc.cmd"));
                candidates.push(app_data.join("npm").join("cmdc"));
            }
        }
        _ => {}
    }

    candidates.into_iter().find(|candidate| candidate.is_file())
}

async fn probe_path_with_timeout(
    path: &std::path::Path,
    command_name: &str,
    version_args: &str,
    timeout_ms: u64,
) -> Result<(String, String, Option<u64>), AppError> {
    let start = std::time::Instant::now();
    let mut cmd = crate::process::win_job::hidden_command(path);
    cmd.args(version_args.split_whitespace().collect::<Vec<_>>());
    cmd.kill_on_drop(true);

    let timed = tokio::time::timeout(Duration::from_millis(timeout_ms), cmd.output()).await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match timed {
        Ok(Ok(out)) => Ok((
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
            Some(latency_ms),
        )),
        Ok(Err(e)) => Err(AppError::Unknown {
            raw_detail: e.to_string(),
            message: format!("{command_name} probe failed: {e}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        }),
        Err(_) => Err(AppError::Timeout {
            operation: format!("{command_name} {version_args}"),
            timeout_ms,
            message: format!("{command_name} version probe timed out after {timeout_ms}ms"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        }),
    }
}

pub async fn probe_binary_version_at_path(
    path: std::path::PathBuf,
    command_name: &str,
    version_arg: &str,
    timeout_ms: u64,
) -> Result<String, AppError> {
    let args = version_arg
        .split_whitespace()
        .skip(1)
        .collect::<Vec<_>>()
        .join(" ");
    let arg_str = if args.is_empty() { "--version" } else { &args };
    let (stdout, _stderr, _latency) =
        probe_path_with_timeout(&path, command_name, arg_str, timeout_ms).await?;
    let version = stdout
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .unwrap_or_default();
    if version.is_empty() {
        return Err(AppError::Unknown {
            raw_detail: "version output empty".into(),
            message: format!("{command_name} --version returned empty"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }
    Ok(version)
}

async fn probe_binary_version(
    command_name: &str,
    version_arg: &str,
    timeout_ms: u64,
) -> Result<VersionProbeResult, AppError> {
    let path = resolve_cli_path(command_name).ok_or_else(|| AppError::BinaryNotFound {
        binary: CliBinaryId::Agy, // 호출부에서 구체화
        searched_paths: Vec::new(),
        fix_command: format!("which {command_name} 또는 PATH에 설치"),
        message: format!("{command_name} binary not found"),
        timestamp: chrono::Utc::now().to_rfc3339(),
    })?;

    let args = version_arg
        .split_whitespace()
        .skip(1)
        .collect::<Vec<_>>()
        .join(" ");
    let arg_str = if args.is_empty() { "--version" } else { &args };

    let (stdout, _stderr, latency_ms) =
        probe_path_with_timeout(&path, command_name, arg_str, timeout_ms).await?;
    let version = stdout
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .unwrap_or_default();
    if version.is_empty() {
        return Err(AppError::Unknown {
            raw_detail: "version output empty".into(),
            message: format!("{command_name} --version returned empty"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        });
    }
    Ok(VersionProbeResult {
        path,
        version,
        latency_ms,
    })
}

/// Windows System32의 cmd.exe를 Command Code(cmd) 후보에서 배제한다 (UT-02).
pub fn is_blacklisted_system_cmd(path: &std::path::Path) -> bool {
    let lowered = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if lowered.contains("system32") {
        return true;
    }
    match std::env::var_os("SystemRoot") {
        Some(root) => {
            let system32_cmd = std::path::PathBuf::from(root)
                .join("System32")
                .join("cmd.exe")
                .to_string_lossy()
                .replace('/', "\\")
                .to_lowercase();
            system32_cmd == lowered
        }
        None => false,
    }
}

fn find_cmdc_fallback_candidate() -> Option<std::path::PathBuf> {
    which::which("cmd")
        .ok()
        .filter(|p| !is_blacklisted_system_cmd(p))
}
