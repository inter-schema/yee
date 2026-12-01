# HANDOFF — Electron UI + Rust 사이드카 (옵션 2)

작성 2026-11-29. 이 문서는 `feat/tauri-orchestrator` 브랜치의 Tauri 재구현 스냅샷을
**이 저장소의 Electron UI를 유지한 채 Rust 사이드카로 흡수**하는 작업의 인수인계 문서다.

## 0. 결정

- 오케스트레이터 UI는 이 저장소의 Electron 앱(플러그인 커널, SplitTree, 39 tsx)을 그대로 쓴다.
- agy ACP 세션과 Codex 위임 실행부는 **Rust 사이드카 프로세스**로 붙인다.
- 근거(실측): 원본을 Tauri로 포팅하면 신규/수정 20,000~25,000줄 + 벽시계 15~30시간이 들고,
  `<webview>` 태그·플러그인 IPC 표면 18개를 WebView2/Rust command로 재설계해야 한다.
  반대로 사이드카로 가면 3,400~3,700줄(전체의 45~50%)만 버리고, 힘들게 만든 위임 코어는 100% 살아난다.

## 1. 현재 위치

| 항목 | 값 |
|---|---|
| `main` | `e01aeff` (0.1.3 Electron 릴리스) — 이 문서만 추가됨 |
| `feat/tauri-orchestrator` | `8d0ff8d` — Tauri 재구현 스냅샷, `main`과 조상 없는 별도 히스토리 |
| 스냅샷 규모 | 72 파일 / 소스 37 / 총 7,186줄 (Rust 4,312 · Rust 테스트 843 · 프런트 2,031) |

원본 규모(이 저장소, 실측): 125 TS/TSX 42,754줄 = `src/` 25,757 + `electron/` 16,228,
플러그인 18개, `src/` 내 `.tsx` 39개, `src/kernel` 4,093줄.

## 2. 무엇이 동작하고, 무엇이 미검증인가

동작 확인됨

- `rmcp` 2.2 `StreamableHttpService` 기반 MCP 서버, 세션별 `/s/<session>/mcp` 라우팅
- agy ACP `session/new`의 `mcpServers`에 `http://127.0.0.1:<port>/s/<session>/mcp` 주입
- `codex_run_task` / `codex_steer_task` / `codex_cancel_task` 툴 노출
- `cargo test --test bridge_smoke` 2/2 통과 (initialize 직접 호출 + raw TCP HTTP)
- `npx tsc --noEmit` 통과

미검증 / 남은 일

- GUI에서 agy가 브리지를 호출해 Codex 작업을 **완주**하는 경로 (브리지 수정 전 시도에서는 핸드셰이크에서 멈춤)
- `just check` 전체 (clippy/fmt/build) 최종 통과
- 승인 카드의 `[object Object]` 에러 토스트 — Tauri command 에러 직렬화 버그

## 3. 재사용 자산 — 사이드카로 그대로 이동

| 파일 | 줄 | 역할 | 처리 |
|---|---|---|---|
| `src-tauri/src/mcp/bridge_server.rs` | 257 | rmcp Streamable HTTP 서비스, 세션 라우트, `#[tool_router]` 툴 | 그대로 |
| `src-tauri/src/engines/acp_client.rs` | 566 | agy ACP stdio JSON-RPC, `session/new(mcp_servers)` | 그대로 |
| `src-tauri/src/engines/jsonrpc.rs` | 401 | 프레이밍 / 요청-응답 상관 | 그대로 |
| `src-tauri/src/engines/codex_broker.rs` | 491 | Codex 실행·백오프·턴 캡처 | 그대로 |
| `src-tauri/src/protocol.rs` | 415 | serde 타입 | 그대로 |
| `src-tauri/src/engines/acp_pool.rs` | 116 | 세션 풀 | 그대로 |
| `src-tauri/src/state.rs` (코어) | ~600 | 세션 셀·캡처·브리지 오케스트레이션 | Tauri `emit` 부분만 분리 |
| `src-tauri/src/error.rs` | 62 | 에러 타입 | 그대로 |

합계 약 **2,908줄** (Rust 자산의 67%). 사이드카 크레이트로 옮기고 `tauri` 의존만 제거하면 된다.

## 4. 폐기 대상

| 대상 | 줄 | 이유 |
|---|---|---|
| `src/` 프런트 전체 (UI 1,293 + 생성 `bindings.ts` 286 + `MockAdapter`/테스트 451) | 2,031 | Electron React UI가 대체. **삭제하지 말고 참고자료로만 남길 것** |
| `process/preflight.rs` 347, `process/worktree.rs` 194, `process/win_job.rs` 131 | 672 | Electron main이 자체 수행 (`pty_helper.py`, fs) — 단 `win_job.rs`는 사이드카 수명 관리에 재사용 가능 |
| `ipc/commands.rs` 112, `app.rs` 22, `lib.rs` 67 | 201 | Tauri command 표면 |
| `engines/approvals.rs` 55, `telemetry.rs` 118 | 173 | Electron 쪽 승인/텔레메트리 사용 |
| `tests/ut_02_preflight`, `ut_05_worktree` 등 | ~250 | 위 코드에 종속 |

합계 약 **3,300~3,700줄 (45~50%)**. 버리는 것은 UI와 Tauri 결합부뿐이며, agy-ACP + MCP 브리지는 한 줄도 버리지 않는다.

## 5. 사이드카 계약 (초안 — 구현 시 확정)

- 실행: Electron main이 `agy-orchestrator-sidecar --port 0` 스폰
- 핸드셰이크: 사이드카가 stdout 첫 줄에 `{"port":N,"token":"<random>"}` 출력, main이 파싱
- 전송: `127.0.0.1` 바인딩 + `Authorization: Bearer <token>` 필수, HTTP JSON-RPC 2.0 (Tauri command 대체)
- 메서드: `session.start`(prompt, workspace, mode) · `session.prompt` · `session.approve` · `session.cancel` · `session.status`
- 이벤트: `orchestrator.text.delta` · `worker.text.delta` · `turn.started/finished` · `approval.requested` · `bridge.status`
- 수명: main 종료 시 Job Object로 사이드카 트리 종료 (`process/win_job.rs` 이식)
- preload 노출: `window.agySidecar` (Electron `contextBridge`)

## 6. 작업 순서와 완료 조건

| 단계 | 예상 | 완료 조건 |
|---|---|---|
| M0 자산 이관 | 0.5일 | Rust 코어만 `crates/sidecar`로 이동, `cargo tree`에 `tauri` 없음, `bridge_smoke` 2/2 통과 |
| M1 핸드셰이크 + IPC | 1일 | 포트/토큰 핸드셰이크, JSON-RPC 라우터, Electron main 스폰·종료, dev 창에서 `session.start` 응답 확인 |
| M2 UI 연결 | 1~1.5일 | `pane-chat`/`agent-agy`에서 세션 시작, 토큰 HUD와 승인 카드가 스트림 수신 |
| M3 위임 완주 검증 | 0.5일 | 스크래치 워크스페이스에서 프롬프트 → `codex_run_task` → 파일 변경 확인, cancel/steer 경로 확인 |
| M4 정리 | 0.5일 | `[object Object]` 직렬화 수정, `extraResources`로 target별 사이드카 패키징, CI 연결 |

## 7. 유지할 제약

- `rmcp >= 2.0.0` 유지 (현재 2.2, feature `transport-streamable-http-server`)
- `unwrap` / `expect` / `panic` 금지, clippy `-D warnings`
- cmdc 위임은 계속 보류 (`Not authenticated` + 결제 필요)
- `agy acp --ide-mcp-port`는 agy 내장 ide-tools만 preload하고 우리 포트로 접속하지 않는다 →
  반드시 ACP `session/new`의 `mcpServers`로 주입해야 한다 (실측)
- 디버깅용 netcat: `C:\Users\heheheha\bin\nc.exe` (Ncat)
- 프로세스 정리는 이름 패턴 kill 금지 — 기록한 PID와 자식만

## 8. 알려진 함정

- `std::net::TcpListener`를 tokio `from_std`로 넘길 때 `set_nonblocking(true)` 필수.
  누락하면 accept가 런타임을 블로킹해 agy/curl 모두 무응답이 된다(실제로 겪음).
- agy의 MCP 호출 순서: `server/discover` → `initialize`(protocolVersion `2025-11-25`) →
  `notifications/initialized` → `tools/list`.
- Rust 소스가 CRLF다. 편집 후 `cargo fmt` 필수.
- 사이드카는 반드시 루프백에만 바인딩하고 토큰을 요구할 것. 로컬 임의 프로세스가 Codex를 실행할 수 있으면 안 된다.

## 9. 검증 명령

```bash
cargo fmt --manifest-path crates/sidecar/Cargo.toml --all -- --check
cargo clippy --manifest-path crates/sidecar/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path crates/sidecar/Cargo.toml
cargo build --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
npm run lint
npm run lint:orca
npm run build
npm run build:electron
npm run test:unit
```

## 10. 참고

- 스냅샷 브랜치: https://github.com/inter-schema/agy-orca/tree/feat/tauri-orchestrator
- main 대비 비교: https://github.com/inter-schema/agy-orca/compare/main...feat/tauri-orchestrator
- 원 스냅샷의 명세/결정 기록: 해당 브랜치의 `docs/01_CONTEXT_AND_DECISIONS.md`, `docs/03_FUNCTIONAL_SPEC_AND_VERIFICATION.md`

## 11. 통합 완료 현황 (Electron `g-agy-ya` + `crates/sidecar`)

- **Rust 사이드카 (`crates/sidecar`)**: `tauri`/`specta` 의존 완전 제거, `127.0.0.1:<port>` 루프백 HTTP JSON-RPC 2.0 (`/rpc`) + SSE (`/events`) + `/health` + 상수시간 `Authorization: Bearer <token>` 검증 + `rmcp 2.2` Streamable HTTP MCP 브리지 (`codex_run_task`, `codex_steer_task`, `codex_cancel_task`, `cmdc_run_task`).
- **핵심 버그 수정**:
  - `SessionCell` 단일 `engine` 슬롯 덮어쓰기 수정 (`orchestrator` / `worker_engine` 분리).
  - `AppError` `#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]` + JSON-RPC `error.data` 구조화 및 `formatOrcaError()`로 `[object Object]` 토스트 근절.
  - `engines::resolve_binary`의 `CliBinaryId` 매핑 보정 및 `win_job.rs` 크로스플랫폼 컴파일 정리.
- **Electron 통합 (`electron/sidecar/supervisor.ts`, `electron/plugins/agent-orca-rs/host.ts`)**: `g-agy-ya` 5-primitive `window.deskKernel` 프리로드 계약을 유지한 채 1급 호스트/클라이언트 플러그인(`agent-orca-rs`)으로 결합.
- **UI (`src/plugins/agent-orca-rs/`)**: `g-agy-ya` 전체 UI(SplitTree, TokenBand HUD, 18개 플러그인, Plugin Studio, UI X-Ray) 유지 + `Orca-RS` 어댑터·제어 패널(`orca-control`)·채팅 인라인 승인/Live Steer/Diff/오류 스트립 추가.
- **로컬 PC 원클릭 빌드·검증 및 실행 가이드**: `scripts/check-local.ps1` (Windows), `scripts/check-local.sh` (macOS/Linux), `npm run check:local` 및 [`docs/LOCAL_SETUP_GUIDE.md`](./LOCAL_SETUP_GUIDE.md) 참고.
