use crate::protocol::{CliBinaryId, PermissionMode};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// AppError: #[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
/// 모든 변형명과 내부 필드를 camelCase로 일관 직렬화해 프런트엔드 [object Object] 오류를 방지한다.
#[derive(Debug, Clone, Error, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AppError {
    #[error("binary not found: {binary}")]
    BinaryNotFound {
        binary: CliBinaryId,
        searched_paths: Vec<String>,
        fix_command: String,
        message: String,
        timestamp: String,
    },
    #[error("process crashed: {process_name} (exit {exit_code})")]
    ProcessCrashed {
        process_name: String,
        exit_code: i32,
        stderr_tail: String,
        message: String,
        timestamp: String,
    },
    #[error("rpc error {code} at {endpoint}")]
    RpcError {
        code: i32,
        endpoint: String,
        detail: String,
        message: String,
        timestamp: String,
    },
    #[error("timeout: {operation} after {timeout_ms}ms")]
    Timeout {
        operation: String,
        timeout_ms: u64,
        message: String,
        timestamp: String,
    },
    #[error("cancelled: {target_id}")]
    Cancelled {
        target_id: String,
        reason: String,
        message: String,
        timestamp: String,
    },
    #[error("permission denied: {action}")]
    PermissionDenied {
        action: String,
        policy_mode: PermissionMode,
        message: String,
        timestamp: String,
    },
    #[error("{message}")]
    Unknown {
        raw_detail: String,
        message: String,
        timestamp: String,
    },
}

impl AppError {
    pub fn user_message(&self) -> &str {
        match self {
            AppError::BinaryNotFound { message, .. }
            | AppError::ProcessCrashed { message, .. }
            | AppError::RpcError { message, .. }
            | AppError::Timeout { message, .. }
            | AppError::Cancelled { message, .. }
            | AppError::PermissionDenied { message, .. }
            | AppError::Unknown { message, .. } => message.as_str(),
        }
    }

    pub fn jsonrpc_code(&self) -> i32 {
        match self {
            AppError::BinaryNotFound { .. } => -32010,
            AppError::ProcessCrashed { .. } => -32011,
            AppError::RpcError { code, .. } => *code,
            AppError::Timeout { .. } => -32012,
            AppError::Cancelled { .. } => -32013,
            AppError::PermissionDenied { .. } => -32014,
            AppError::Unknown { .. } => -32000,
        }
    }
}
