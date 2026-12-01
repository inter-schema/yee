//! 자식 CLI 프로세스 수명주기 및 워크스페이스 작업 격리.
//!
//! - preflight.rs: agy / cmdc / codex / git 바이너리 탐색 및 버전 프로브
//! - win_job.rs: Windows Job Object (KILL_ON_JOB_CLOSE) + CREATE_NO_WINDOW
//! - worktree.rs: Git Worktree 생성, diff 추출, 안전 정리

pub mod preflight;
pub mod win_job;
pub mod worktree;
