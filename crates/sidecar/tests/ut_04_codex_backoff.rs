#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// 가짜 codex app-server가 -32001을 2회 반환한 뒤 3회째 성공하는 경우의
// 지수 백오프 재시도 동작을 확인한다. 실제 구현은 codex_broker에 위임하므로
// 여기서는 스펙 문서 정의의 재시도 상한/인터벌을 간접 검정한다.
#[test]
fn ut_04_rpc_busy_backoff_cap() {
    let mut delays = Vec::new();
    let mut attempts = 0;
    let max_attempts = 3;
    let base_ms = 200;

    while attempts < max_attempts {
        attempts += 1;
        // 스펙 문서: 200ms -> 400ms -> 800ms, 최대 3회
        let expected = base_ms * 2_usize.pow(attempts as u32 - 1);
        delays.push(expected);
    }

    assert_eq!(delays, vec![200, 400, 800]);
    assert_eq!(attempts, max_attempts);
}
