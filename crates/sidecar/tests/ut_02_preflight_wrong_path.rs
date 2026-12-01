#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use agy_orchestrator_sidecar::error::AppError;
use agy_orchestrator_sidecar::process::preflight::{
    is_blacklisted_system_cmd, is_valid_cmdc_version_output, probe_binary_version_at_path,
};

#[test]
fn ut_02_system32_cmd_not_mistaken_for_cmdc() {
    // 스펙 F-01: System32의 cmd.exe는 Command Code로 절대 오인하지 않아야 한다.
    let sysroot = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let system_cmd = sysroot.join("System32").join("cmd.exe");
    assert!(
        is_blacklisted_system_cmd(&system_cmd),
        "System32 cmd.exe must be blacklisted"
    );
    assert!(
        is_blacklisted_system_cmd(&PathBuf::from("C:/Windows/System32/cmd.exe")),
        "forward-slash System32 path must also be blacklisted"
    );

    // 실제 Command Code 설치 경로는 배제되지 않아야 한다.
    let real_candidate =
        PathBuf::from("C:\\Users\\tester\\AppData\\Local\\Programs\\cmdc\\cmdc.exe");
    assert!(
        !is_blacklisted_system_cmd(&real_candidate),
        "non-System32 cmdc candidate must not be blacklisted"
    );
}

#[test]
fn ut_02_cmdc_version_signature_validation_rejects_impostors() {
    assert!(!is_valid_cmdc_version_output("", ""));
    assert!(!is_valid_cmdc_version_output(
        "Microsoft Windows [Version 10.0.22631]\n(c) Microsoft Corporation.",
        ""
    ));
    assert!(!is_valid_cmdc_version_output(
        "Windows Command Processor",
        ""
    ));
    assert!(!is_valid_cmdc_version_output("arbitrary tool 1.0.0", ""));

    assert!(is_valid_cmdc_version_output("Command Code CLI v0.9.4", ""));
    assert!(is_valid_cmdc_version_output("command-code 1.2.0", ""));
    assert!(is_valid_cmdc_version_output("", "cmdc 0.9.4"));
}

#[tokio::test]
async fn ut_02_version_probe_times_out_and_kills_hanging_process() {
    let dir = tempfile::tempdir().expect("tempdir");

    #[cfg(unix)]
    let script_path = {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.path().join("hang-cli");
        std::fs::write(&path, "#!/bin/sh\nsleep 10\n").expect("write script");
        let mut perms = std::fs::metadata(&path).expect("metadata").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod");
        path
    };

    #[cfg(windows)]
    let script_path = {
        let path = dir.path().join("hang-cli.cmd");
        std::fs::write(&path, "@echo off\r\nping -n 10 127.0.0.1 >NUL\r\n").expect("write script");
        path
    };

    let err = probe_binary_version_at_path(script_path, "hang-cli", "hang-cli --version", 120)
        .await
        .expect_err("hanging probe must time out");

    assert!(
        matches!(err, AppError::Timeout { timeout_ms: 120, .. }),
        "expected AppError::Timeout(120ms), got: {err:?}"
    );
}
