//! 승인 게이트: 하위 엔진이 보낸 권한 요청과 GUI 의 Allow/Deny 응답을 잇는 저장소.
//! 대기 중인 ApprovalRequest 스냅샷도 함께 보관해 SSE 재연결·버퍼 지연 시 재동기화한다.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use tokio::sync::oneshot;

use crate::protocol::{ApprovalDecision, ApprovalRequest};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

struct PendingApprovalEntry {
    request: ApprovalRequest,
    sender: oneshot::Sender<ApprovalDecision>,
}

/// approval_id → (요청 스냅샷, 응답 대기자) 매핑.
#[derive(Default)]
pub struct ApprovalGate {
    pending: Mutex<HashMap<String, PendingApprovalEntry>>,
}

impl ApprovalGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// approval_id 로 요청 스냅샷과 응답 대기자를 등록한다.
    pub fn register(&self, request: ApprovalRequest) -> oneshot::Receiver<ApprovalDecision> {
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(
            request.id.clone(),
            PendingApprovalEntry {
                request,
                sender: tx,
            },
        );
        rx
    }

    /// 사용자 결정을 전달한다. 대기자가 없으면 false.
    pub fn resolve(&self, approval_id: &str, decision: ApprovalDecision) -> bool {
        let entry = lock(&self.pending).remove(approval_id);
        match entry {
            Some(e) => e.sender.send(decision).is_ok(),
            None => false,
        }
    }

    /// 현재 응답을 기다리고 있는 승인 요청 스냅샷 목록을 반환한다.
    pub fn pending_requests(&self, session_id: Option<&str>) -> Vec<ApprovalRequest> {
        lock(&self.pending)
            .values()
            .filter(|entry| {
                session_id
                    .map(|sid| entry.request.session_id == sid)
                    .unwrap_or(true)
            })
            .map(|entry| entry.request.clone())
            .collect()
    }

    /// 특정 세션이 종료·취소될 때 해당 세션의 대기 요청만 거부로 마감한다.
    pub fn deny_session(&self, session_id: &str) {
        let mut guard = lock(&self.pending);
        let target_ids: Vec<String> = guard
            .iter()
            .filter(|(_, entry)| entry.request.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in target_ids {
            if let Some(entry) = guard.remove(&id) {
                let _ = entry.sender.send(ApprovalDecision::Deny);
            }
        }
    }

    /// 전체 종료 시 남은 모든 요청을 거부로 마감한다.
    pub fn deny_all(&self) {
        let drained: Vec<_> = lock(&self.pending)
            .drain()
            .map(|(_, entry)| entry.sender)
            .collect();
        for tx in drained {
            let _ = tx.send(ApprovalDecision::Deny);
        }
    }

    pub fn pending_count(&self) -> usize {
        lock(&self.pending).len()
    }
}
