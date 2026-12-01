//! Git Worktree 격리 및 Unified Diff 추출 (ADR-06, F-04).
//!
//! agy-codex 세션에서 워커 작업은 격리된 Worktree에서 실행하고,
//! 턴 완료(또는 패치 승인) 시 `git diff HEAD`로 Unified Diff를 추출해
//! diff_ready StreamEvent로 전송한다. 세션 종료 시 생성한 워크트리와 임시 브랜치를 정리한다.

use std::path::Path;

use crate::error::AppError;
use crate::protocol::DiffArtifact;

/// Worktree가 이미 존재하는지 확인
pub fn worktree_exists(root: &Path, branch: &str) -> bool {
    let wt_dir = worktree_dir(root, branch);
    wt_dir.exists()
}

/// Worktree 디렉터리 경로
pub fn worktree_dir(root: &Path, branch: &str) -> std::path::PathBuf {
    root.join(".worktrees").join(branch)
}

/// 코드크스 워크트리 브랜치 접두사
pub fn codex_branch(short_id: &str) -> String {
    format!("codex/wt-{short_id}")
}

/// 워크트리 준비: Git 저장소 여부 확인 후 Worktree 생성
pub async fn prepare_worktree(
    root: &Path,
    short_id: &str,
) -> Result<(std::path::PathBuf, String), AppError> {
    let branch = codex_branch(short_id);

    let is_git = git_is_inside_work_tree(root).await?;
    if !is_git {
        return Ok((root.to_path_buf(), branch));
    }

    let wt_dir = worktree_dir(root, &branch);
    if wt_dir.exists() {
        return Ok((wt_dir, branch));
    }

    let output = crate::process::win_job::hidden_command("git")
        .args([
            "worktree",
            "add",
            "-b",
            &branch,
            wt_dir.to_str().ok_or_else(|| AppError::Unknown {
                raw_detail: "worktree path not utf8".into(),
                message: "worktree path is not valid UTF-8".into(),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })?,
        ])
        .current_dir(root)
        .output()
        .await;

    match output {
        Ok(o) if o.status.success() => Ok((wt_dir, branch)),
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            Err(AppError::Unknown {
                raw_detail: "git worktree add failed".into(),
                message: format!("git worktree add failed: {stderr}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })
        }
        Err(e) => Err(AppError::Timeout {
            operation: "git worktree add".into(),
            timeout_ms: 5000,
            message: format!("git worktree add failed: {e}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        }),
    }
}

/// Worktree 내 파일 수정 후 Unified Diff 추출
pub async fn diff_worktree(_root: &Path, worktree: &Path) -> Result<DiffArtifact, AppError> {
    let diff_output = crate::process::win_job::hidden_command("git")
        .args(["diff", "HEAD"])
        .current_dir(worktree)
        .output()
        .await;

    match diff_output {
        Ok(o) if o.status.success() => {
            let unified_diff = String::from_utf8_lossy(&o.stdout).into_owned();
            let additions = count_additions(&unified_diff);
            let deletions = count_deletions(&unified_diff);

            Ok(DiffArtifact {
                id: uuid::Uuid::new_v4().to_string(),
                session_id: String::new(),
                source: crate::protocol::EngineSource::Codex,
                file_path: ".".into(),
                unified_diff,
                additions,
                deletions,
                timestamp: chrono::Utc::now().to_rfc3339(),
                status: crate::protocol::DiffStatus::Prepared,
                worktree_branch: Some(
                    worktree
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            })
        }
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr);
            Err(AppError::Unknown {
                raw_detail: "git diff failed".into(),
                message: format!("git diff HEAD failed: {stderr}"),
                timestamp: chrono::Utc::now().to_rfc3339(),
            })
        }
        Err(e) => Err(AppError::Timeout {
            operation: "git diff".into(),
            timeout_ms: 5000,
            message: format!("git diff failed: {e}"),
            timestamp: chrono::Utc::now().to_rfc3339(),
        }),
    }
}

/// Worktree 및 연관 임시 브랜치 정리
pub async fn remove_worktree(root: &Path, worktree: &Path) -> Result<(), AppError> {
    remove_worktree_with_branch(root, worktree, None).await
}

pub async fn remove_worktree_with_branch(
    root: &Path,
    worktree: &Path,
    branch: Option<&str>,
) -> Result<(), AppError> {
    if worktree == root {
        return Ok(());
    }

    let wt_str = worktree.to_str().ok_or_else(|| AppError::Unknown {
        raw_detail: "worktree path not utf8".into(),
        message: "worktree path is not valid UTF-8".into(),
        timestamp: chrono::Utc::now().to_rfc3339(),
    })?;

    if worktree.exists() {
        let output = crate::process::win_job::hidden_command("git")
            .args(["worktree", "remove", "--force", wt_str])
            .current_dir(root)
            .output()
            .await;

        match output {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let stderr = String::from_utf8_lossy(&o.stderr);
                tracing::warn!(
                    target: "agy_sidecar::worktree",
                    "git worktree remove failed for {wt_str}: {stderr}"
                );
                let _ = std::fs::remove_dir_all(worktree);
            }
            Err(e) => {
                return Err(AppError::Timeout {
                    operation: "git worktree remove".into(),
                    timeout_ms: 5000,
                    message: format!("git worktree remove failed: {e}"),
                    timestamp: chrono::Utc::now().to_rfc3339(),
                });
            }
        }
    }

    let _ = crate::process::win_job::hidden_command("git")
        .args(["worktree", "prune"])
        .current_dir(root)
        .output()
        .await;

    if let Some(branch_name) = branch.filter(|b| b.starts_with("codex/wt-")) {
        let _ = crate::process::win_job::hidden_command("git")
            .args(["branch", "-D", branch_name])
            .current_dir(root)
            .output()
            .await;
    }

    Ok(())
}

async fn git_is_inside_work_tree(root: &Path) -> Result<bool, AppError> {
    let output = crate::process::win_job::hidden_command("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(root)
        .output()
        .await;

    match output {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            Ok(stdout.trim() == "true")
        }
        Ok(_) => Ok(false),
        Err(_) => Ok(false),
    }
}

fn count_additions(diff: &str) -> u64 {
    diff.lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count() as u64
}

fn count_deletions(diff: &str) -> u64 {
    diff.lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .count() as u64
}
