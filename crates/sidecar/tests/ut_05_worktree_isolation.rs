#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use std::process::Command;
use tempfile::TempDir;

#[test]
fn ut_05_worktree_creation_and_cleanup() {
    let tmp = TempDir::new().expect("tempdir creation failed");
    let repo_root = tmp.path().to_path_buf();

    // 임시 Git 저장소 생성
    Command::new("git")
        .args(["init", "."])
        .current_dir(&repo_root)
        .status()
        .expect("git init failed");
    Command::new("git")
        .args(["config", "user.email", "test@local"])
        .current_dir(&repo_root)
        .status()
        .expect("git config failed");
    Command::new("git")
        .args(["config", "user.name", "test"])
        .current_dir(&repo_root)
        .status()
        .expect("git config failed");
    Command::new("git")
        .args(["commit", "--allow-empty", "-m", "init"])
        .current_dir(&repo_root)
        .status()
        .expect("git commit init failed");

    // Worktree 생성
    let wt_dir = repo_root.join("codex-wt-test");
    Command::new("git")
        .args([
            "worktree",
            "add",
            wt_dir.to_str().unwrap(),
            "-b",
            "codex/wt-test",
        ])
        .current_dir(&repo_root)
        .status()
        .expect("git worktree add failed");

    assert!(wt_dir.exists(), "worktree directory should exist");

    // Worktree 내에서 파일 수정
    let target = wt_dir.join("changed.txt");
    std::fs::write(&target, "changed content").expect("write failed");
    Command::new("git")
        .args(["add", "."])
        .current_dir(&wt_dir)
        .status()
        .expect("git add failed");
    Command::new("git")
        .args(["commit", "-m", "wt change"])
        .current_dir(&wt_dir)
        .status()
        .expect("git commit failed");

    // Unified diff 추출
    let diff = Command::new("git")
        .args(["diff", "HEAD~1"])
        .current_dir(&wt_dir)
        .output()
        .expect("git diff failed");
    let diff_text = String::from_utf8_lossy(&diff.stdout);
    assert!(
        diff_text.contains("changed.txt"),
        "diff should contain changed file"
    );

    // Worktree 제거
    Command::new("git")
        .args(["worktree", "remove", wt_dir.to_str().unwrap()])
        .current_dir(&repo_root)
        .status()
        .expect("git worktree remove failed");

    assert!(!wt_dir.exists(), "worktree directory should be removed");

    // 메인 작업 트리가 깨끗한지 확인
    let status = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(&repo_root)
        .output()
        .expect("git status failed");
    let status_text = String::from_utf8_lossy(&status.stdout);
    assert!(
        status_text.trim().is_empty(),
        "main working tree should be clean after worktree removal"
    );
}
