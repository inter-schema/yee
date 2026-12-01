#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use agy_orchestrator_sidecar::engines::acp_client::format_non_patch_comparison;
use agy_orchestrator_sidecar::engines::approvals::ApprovalGate;
use agy_orchestrator_sidecar::engines::{resolve_workspace_file, EngineBridge, PolicyResolution};
use agy_orchestrator_sidecar::error::AppError;
use agy_orchestrator_sidecar::protocol::{
    ApprovalKind, EngineSource, PermissionMode, SandboxMode,
};

#[test]
fn ut_06_workspace_file_confinement_blocks_traversal_and_symlinks() {
    let outside = tempfile::tempdir().expect("outside tempdir");
    let secret_file = outside.path().join("secret.txt");
    std::fs::write(&secret_file, "top-secret").expect("write secret");

    let workspace = tempfile::tempdir().expect("workspace tempdir");
    let inside_file = workspace.path().join("ok.txt");
    std::fs::write(&inside_file, "safe-content").expect("write inside");

    // 1) 워크스페이스 내부 상대/절대 경로 허용
    let ok_rel =
        resolve_workspace_file(workspace.path(), "ok.txt", PermissionMode::Default).expect("ok");
    assert_eq!(ok_rel, std::fs::canonicalize(&inside_file).unwrap());

    let ok_abs = resolve_workspace_file(
        workspace.path(),
        inside_file.to_str().unwrap(),
        PermissionMode::Default,
    )
    .expect("ok abs");
    assert_eq!(ok_abs, std::fs::canonicalize(&inside_file).unwrap());

    // 2) ../ 경로 탈출 거부
    let rel_escape = format!("../{}/secret.txt", outside.path().file_name().unwrap().to_string_lossy());
    let err_rel = resolve_workspace_file(workspace.path(), &rel_escape, PermissionMode::Default)
        .expect_err("parent traversal must be denied");
    assert!(matches!(err_rel, AppError::PermissionDenied { .. }));

    // 3) 외부 절대 경로 거부
    let err_abs = resolve_workspace_file(
        workspace.path(),
        secret_file.to_str().unwrap(),
        PermissionMode::Default,
    )
    .expect_err("external absolute path must be denied");
    assert!(matches!(err_abs, AppError::PermissionDenied { .. }));

    // 4) 워크스페이스 내부 심볼릭 링크가 바깥을 가리키는 경우 거부
    #[cfg(unix)]
    {
        let link_path = workspace.path().join("escape-link.txt");
        std::os::unix::fs::symlink(&secret_file, &link_path).expect("symlink");
        let err_link = resolve_workspace_file(
            workspace.path(),
            "escape-link.txt",
            PermissionMode::Default,
        )
        .expect_err("symlink escaping workspace must be denied");
        assert!(matches!(err_link, AppError::PermissionDenied { .. }));
    }
}

#[test]
fn ut_06_permission_and_sandbox_policy_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let approvals = Arc::new(ApprovalGate::new());
    let emit = Arc::new(|_| {});

    // Plan/ReadOnly 모드는 Turbo/Bypass 로도 쓰기·명령을 허용하지 않고 거부해야 한다.
    let plan_bridge = EngineBridge::new(
        "sess-1".into(),
        EngineSource::Codex,
        dir.path().to_path_buf(),
        emit.clone(),
        Arc::clone(&approvals),
        PermissionMode::Plan,
        SandboxMode::ReadOnly,
    );
    assert_eq!(
        plan_bridge.resolve_approval_policy(ApprovalKind::ApplyPatch),
        PolicyResolution::Deny
    );
    assert_eq!(
        plan_bridge.resolve_approval_policy(ApprovalKind::ExecCommand),
        PolicyResolution::Deny
    );

    // Default(strict) 모드는 실행·패치 모두 명시적 승인을 요구해야 한다.
    let strict_bridge = EngineBridge::new(
        "sess-2".into(),
        EngineSource::Codex,
        dir.path().to_path_buf(),
        emit.clone(),
        Arc::clone(&approvals),
        PermissionMode::Default,
        SandboxMode::WorkspaceWrite,
    );
    assert_eq!(
        strict_bridge.resolve_approval_policy(ApprovalKind::ApplyPatch),
        PolicyResolution::Ask
    );
    assert_eq!(
        strict_bridge.resolve_approval_policy(ApprovalKind::ExecCommand),
        PolicyResolution::Ask
    );

    // AutoAccept(accept-edits) 는 패치만 자동 허용하고 명령 실행은 묻는다.
    let auto_bridge = EngineBridge::new(
        "sess-3".into(),
        EngineSource::Codex,
        dir.path().to_path_buf(),
        emit.clone(),
        Arc::clone(&approvals),
        PermissionMode::AutoAccept,
        SandboxMode::WorkspaceWrite,
    );
    assert_eq!(
        auto_bridge.resolve_approval_policy(ApprovalKind::ApplyPatch),
        PolicyResolution::Allow
    );
    assert_eq!(
        auto_bridge.resolve_approval_policy(ApprovalKind::ExecCommand),
        PolicyResolution::Ask
    );

    // Bypass/DontAsk(turbo) + WorkspaceWrite 는 자동 허용한다.
    let turbo_bridge = EngineBridge::new(
        "sess-4".into(),
        EngineSource::Codex,
        dir.path().to_path_buf(),
        emit,
        approvals,
        PermissionMode::Bypass,
        SandboxMode::WorkspaceWrite,
    );
    assert_eq!(
        turbo_bridge.resolve_approval_policy(ApprovalKind::ApplyPatch),
        PolicyResolution::Allow
    );
    assert_eq!(
        turbo_bridge.resolve_approval_policy(ApprovalKind::ExecCommand),
        PolicyResolution::Allow
    );

    // 런타임 정책 변경 시 ReadOnly 가 즉시 우위를 가진다.
    turbo_bridge.set_policy(PermissionMode::Bypass, SandboxMode::ReadOnly);
    assert_eq!(
        turbo_bridge.resolve_approval_policy(ApprovalKind::ApplyPatch),
        PolicyResolution::Deny
    );
}

#[test]
fn ut_06_non_patch_comparison_never_emits_fake_hunk_headers() {
    let comparison = format_non_patch_comparison("src/lib.rs", "old line\n", "new line\n");
    assert!(
        !comparison.contains("@@ -1,"),
        "must never synthesize fake @@ -1,N +1,M @@ hunk header: {comparison}"
    );
    assert!(comparison.contains("Text Comparison"));
    assert!(comparison.contains("- old line"));
    assert!(comparison.contains("+ new line"));

    // 실제 unified diff 는 그대로 보존한다.
    let real_diff = "@@ -10,2 +10,2 @@\n-foo\n+bar\n";
    assert_eq!(
        format_non_patch_comparison("src/lib.rs", "", real_diff),
        real_diff
    );
}
