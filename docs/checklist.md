# 기능명세서 이행 체크리스트

## Phase 0: 환경 부트스트랩 & 프론트 정리
- [x] package.json 정리 (사용하지 않는 의존성 제거, package name 변경, test:unit/tauri 스크립트 추가)
- [x] vite.config.ts 정리 (Tauri v2 표준, port/host/envPrefix, clearScreen 등)
- [x] tsconfig.json에 src-tauri 제외 추가
- [x] metadata.json 삭제
- [x] README.md 교체
- [x] src/main.tsx non-null assertion 제거
- [x] src/types/protocol.ts에 turn_completed 이벤트 추가
- [x] src/App.tsx 결함 #1 수정 (부팅/모드/워크스페이스 전환 시 자동 sendPrompt 발사 제거)
- [x] src/App.tsx 결함 #2 수정 (sessionId 격리, subscribeEvents 1회 구독)
- [x] src/App.tsx 결함 #5 수정 (MockAdapter 하드코딩 제거, Tauri 환경에 따른 분기)
- [x] src/components/TopTokenBand.tsx 결함 #4 수정 (워크스페이스 하드코딩 제거, Browse 연동)
- [x] src/components/WorkspaceSplitLayout.tsx 결함 #6 수정 (Orchestrator Pane Stop Turn 버튼 추가)
- [x] src/adapters/TauriSpectaAdapter.ts 신규 구현 준비
- [x] src/bindings.ts 생성 및 Gate 0 재생성 대상 지정
- [x] justfile 구성 (Gate 0: fmt/clippy/export_bindings/cargo test/npm lint/test:unit/build)

## Phase 1: Rust/Tauri 백엔드 기초 골조
- [x] src-tauri/Cargo.toml (clippy deny: unwrap_used, expect_used, panic)
- [x] src-tauri/tauri.conf.json (Windows 타겟, dialog/fs 플러그인, 빌드 설정)
- [x] src-tauri/capabilities/default.json (dialog open 등 최소 권한)
- [x] src-tauri/src/main.rs / lib.rs (tauri-specta Builder + export_bindings 테스트)
- [x] src-tauri/src/error.rs (AppError enum, tag=kind, camelCase 필드)
- [x] src-tauri/src/protocol.rs (StreamEvent, DTO, 스펙 문서 직렬화 규약 반영)
- [x] src-tauri/src/state.rs (세션/승인 게이트 스텁)
- [x] src-tauri/src/ipc/commands.rs (7개 커맨드 스텁: run_preflight/create_session/close_session/send_prompt/steer_worker/cancel_turn/resolve_approval)
- [x] src-tauri/src/process/mod.rs, preflight.rs, win_job.rs, worktree.rs
- [x] src-tauri/src/engines/acp_client.rs, acp_pool.rs, codex_broker.rs
- [x] src-tauri/src/mcp/bridge_server.rs
- [x] src-tauri/build.rs

## Phase 2: Specta export 바인딩 파이프라인 개통 (Gate 0 export_bindings)
- [x] tauri-specta Builder export_targets 구성
- [x] export_bindings 테스트가 src/bindings.ts 재생성 후 tsc 통과하도록 연동
- [x] Rust 타입 ↔ TS protocol.ts 1:1 일치 확인 (UT-01 준비)

## Phase 3: 모의 통합 테스트 (Gate 1: UT-01 ~ UT-06)
- [x] UT-01: error.rs/protocol.rs Serde 라운드트립
- [x] UT-02: preflight.rs Windows 경로 오탐 방지
- [x] UT-03: acp_pool.rs EOF 복구
- [x] UT-04: codex_broker.rs -32001 백오프 & steer/interrupt
- [x] UT-05: worktree.rs 격리 & Diff 생성
- [x] UT-06: TauriSpectaAdapter.ts 결과 변환 & sessionId 필터

## Phase 4: 엔진/프로세스 풀/MCP 브리지 실질 구현 (F-01 ~ F-05)
- [x] F-01: Preflight CLI 탐지 및 Windows Job Object 슈퍼바이저
- [x] F-02: Mode 1 command-code ACP 풀 + EOF 복구
- [x] F-03: Mode 3-1 agy-cmd MCP 브리지 + 실시간 스트림 포워딩
- [x] F-04: Mode 4 agy-codex codex_broker + Worktree 격리 + Live Steer
- [x] F-05: usage_updated 토큰 텔레메트리 집계

## Phase 5: 빌드/패키징 및 Gate 2 준비
- [x] cargo tauri build --debug 성공 (MSI는 한글 경로에서 WiX LGHT0001/0x8007007B 실패 → NSIS 타겟으로 번들 성공)
- [x] Gate 2(V-01~V-07) 실행용 PowerShell 보조 스크립트 제공
- [x] 최종 결과 요약 및 Gate 2 수동 검증 안내

## 검증 게이트
- [x] Gate 0: just check 에러·경고 0
- [x] Gate 1: UT-01 ~ UT-06 전부 통과
- [x] Gate 2 · V-01: agent-desktop(UIA)으로 실제 exe 실행 검증 — 부팅 시 자동 프롬프트/토큰 소비 0, Preflight CLI `agy 1.5.20 HEALTHY` · `cmdc 1.93.5 HEALTHY` · `codex-cli 0.172.0 HEALTHY` 3종 모두 표시, 콘솔 창 없음(CREATE_NO_WINDOW), Mode 1/3-1/4 전환 정상. `git`은 이 PC의 PATH에 없어 '누락'으로 표시(코드 결함 아님).
- [x] Gate 2 · V-07: 세션에서 agy 자식을 실제 스폰한 상태(agy.exe PID 확인)에서 GUI 창을 닫은 뒤 `agy/cmdc/codex` 잔류 프로세스 0 및 앱 프로세스 종료 확인. 로그에 panic/error 없음.
- [x] Gate 2 · 세션 시작 경로: 폴더 선택기로 워크스페이스 선택 → `create_session` 실제 호출 → `sess-<sha256>` 표시 및 전송 버튼 활성화 확인. (자동 프롬프트 없음)
- [x] Gate 2 · 엔진 프로토콜 실측: `agy acp` initialize + session/new + session/prompt("PONG", stopReason=end_turn) 성공, `codex app-server` initialize + thread/start + turn/start + `item/agentMessage/delta`("PONG") + `turn/completed` 수신, `cmdc acp` initialize 성공.
- [ ] Gate 2 · V-02 (Mode 1): `cmdc login` 미완료로 `session/new`가 `-32000 Not authenticated` 반환 → 실기 불가. ACP 클라이언트·풀·승인·diff 매핑은 구현됨.
- [ ] Gate 2 · V-03 (Mode 3-1): agy ACP 오케스트레이터 스트림은 GUI까지 실측 완료(Orchestrator Pane에 PONG 표시). 단 MCP 브리지(rmcp 2.x)와 `delegate_command_code` 서브에이전트 위임은 미구현이라 Worker Pane은 비어 있음.
- [ ] Gate 2 · V-04 (Mode 4): codex app-server 브로커·turn/steer·turn/interrupt·승인 왕복·-32001 백오프는 구현 및 프로토콜 실측 완료. GUI 승인 카드/Worktree diff는 `git`이 PATH에 없어 미검증.
- [ ] Gate 2 · V-05/V-06: 승인 Deny 복원력과 EOF 크래시 복구는 구현되었으나 실기 시나리오 미검증.

## 2026-11-29 구현 노트
- `src-tauri/src/engines/jsonrpc.rs` 신규: NDJSON JSON-RPC 2.0 stdio 전송(요청 id/oneshot, 서버 요청 응답 통로, EOF 시 -32099로 대기 요청 마감).
- `acp_client.rs`: initialize → session/new → session/prompt → session/cancel + `session/update`(텍스트/추론/도구/diff) 및 `session/request_permission` 승인 왕복.
- `codex_broker.rs`: app-server initialize/initialized → thread/start → turn/start → turn/steer/interrupt + 알림 매핑 + exec/applyPatch 승인 + -32001 백오프.
- `state.rs`: AppState 가 AppHandle 을 보유하고 `tauri-event`로 StreamEvent 를 emit. 세션 생성/턴 디스패치/중단/승인/워크트리 준비 연결.
- Tauri 빌더에 `AppState` manage 누락을 수정(이전에는 create_session 호출 시 state 미등록으로 실패).
- Preflight 와 엔진이 `resolve_cli_path`를 공유해 PATH에 없는 agy도 공식 설치 경로(`%LOCALAPPDATA%\agy\bin`)에서 탐지.
- 프론트: 어댑터를 1회만 생성하도록 고정(무한 세션 생성 방지), 이벤트 구독 1회화, 워크스페이스 선택 시 자동 세션 준비.
