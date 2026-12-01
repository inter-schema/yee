# 02. 현재 상태 스냅샷 및 코드 감사(Code Audit) 결과

> **기준 시점**: AI Studio (`Gemini 4 Argon`, React 템플릿)에서 프론트엔드 셸 생성 완료 및 코드 추출 직후.  
> **현재 실행 가능 범위**: 순수 브라우저 Vite 환경에서 `MockAdapter` 기반 3개 모드 시뮬레이션, 분할 창 리사이즈/축 전환/닫기·복원, 승인 카드, Diff 뷰어, Preflight 모달, EOF Fault Injection 동작 완료.  
> **미구현 범위**: `src-tauri/` Rust 백엔드 전체, `TauriSpectaAdapter`, 실제 CLI 프로세스 관리(ACP / MCP / Codex App-Server / Git Worktree / Windows Job Object).

---

## 1. 현재 저장소 파일 인벤토리 및 이식 판정

| 파일 경로 | 현재 역할 | 이식 판정 | 비고 / 필요 조치 |
| :--- | :--- | :---: | :--- |
| `src/types/protocol.ts` | TS 초강력 strict 판별 유니온(`Result`, `AppError`, `StreamEvent`, `ApprovalRequest`, `DiffArtifact`, `TokenUsageSnapshot` 등) | **유지 + 보강** | `StreamEvent`에 `turn_completed` 추가, `CreateSessionInput`에 `useWorktree?: boolean` 검토 |
| `src/adapters/BackendAdapter.ts` | UI ↔ 백엔드 격리 인터페이스 + React Context | **유지 + 보강** | `pickWorkspaceDirectory?()` 또는 별도 워크스페이스 선택 메서드 추가, `closeSession(sessionId)` 추가 |
| `src/adapters/MockAdapter.ts` | 3개 모드 전체 흐름 + 승인 게이트 + EOF/바이너리 누락 시뮬레이터 | **유지** | 브라우저 UI 테스트·Dev 모드용 유지 (`turn_completed` emit 추가) |
| `src/utils/protocolLogic.ts` | 이진 분할 트리 연산, Unified Diff 파서, 토큰 합산, 에러 진단 포맷터 | **유지** | 순수 함수, 수정 불필요 |
| `src/utils/protocolLogic.test.ts` | `node:test` 기반 단위 테스트 6종 | **유지 + 확장** | `package.json`에 `"test:unit"` 스크립트 연결 |
| `src/App.tsx` | `AdapterProvider` + `OrchestratorShell` 상태 머신 | **필수 수정** | 아래 **코드 감사 결함 #1, #2, #4, #5** 수정 필수 |
| `src/components/TopTokenBand.tsx` | 3모드 스위처, WS/권한/샌드박스 바, 듀얼 트랙 토큰밴드 | **필수 수정** | 하드코딩 `WORKSPACE_PRESETS` → 실제 폴더 선택기 + 최근 경로 목록 연동 |
| `src/components/WorkspaceSplitLayout.tsx` | 재귀 분할 레이아웃, 오케스트레이터/워커/Diff 3개 뷰 | **필수 수정** | 오케스트레이터 패널에 `Cancel Turn` 버튼 추가(Mode 1 대응) |
| `src/components/ApprovalCard.tsx` | `exec_command`/`apply_patch`/`mcp_tool` 승인 카드 | **유지** | 바로 사용 가능 |
| `src/components/PreflightModal.tsx` | CLI 바이너리 상태 진단 모달 | **소폭 수정** | 실환경에서 `Simulate Missing Codex` 체크박스는 Dev/Mock 모드에만 표시 |
| `src/components/ErrorToastBanner.tsx` | `AppError` 진단 배너 + 복사/재시도 | **유지** | 바로 사용 가능 |
| `src/main.tsx` | React 루트 마운트 | **소폭 수정** | `document.getElementById('root')!` non-null assertion 제거 |
| `src/index.css` / `index.html` | Tailwind v4 다크 IDE 스타일 / 폰트 | **유지** | 오프라인 WebView2 대비 시스템 폰트 폴백 이미 선언됨 |
| `tsconfig.json` | 초강력 strict 설정 완료 | **소폭 수정** | `src-tauri` 제외(`exclude: ["dist", "src-tauri"]`) 추가 |
| `vite.config.ts` | AI Studio용 설정(`DISABLE_HMR`, asset 복사) | **필수 수정** | Tauri v2 표준(`clearScreen: false`, `strictPort: true`, `TAURI_ENV_*`) 적용 |
| `package.json` | AI Studio 템플릿 패키지 | **필수 정리** | 미사용 의존성 제거 + `@tauri-apps/api`, `@tauri-apps/cli`, `@tauri-apps/plugin-dialog` 추가 |
| `metadata.json` / `README.md` | AI Studio 메타데이터 | **삭제 / 교체** | `metadata.json` 삭제, `README.md` 본 프로젝트 가이드로 교체 |

---

## 2. 코드 감사(Code Audit)로 발견된 필수 수정 결함 8건

윈도우 이식 착수 시 **반드시 Phase 0~1에서 먼저 수정**해야 하는 실제 코드 결함 목록이다.

1. **[치명] `src/App.tsx` — 부팅/모드/워크스페이스 전환 시 자동 `sendPrompt` 발사**
   - 위치: `initializeModeSession` (마운트 `useEffect`, `handleSelectMode`, `handleChangeWorkspace`).
   - 문제: 실제 `TauriSpectaAdapter` 연결 시 앱을 열거나 모드만 바꿔도 `DEFAULT_PROMPT_BY_MODE`가 실제 CLI로 전송되어 토큰을 소비하고 코드를 수정해 버린다.
   - 해결: `initializeModeSession`은 세션 생성(`createSession`)과 상태 초기화까지만 수행한다. 데모 자동 실행은 `MockAdapter`일 때 또는 사용자가 `Quick Task` 버튼을 클릭할 때만 실행한다.

2. **[높음] `src/App.tsx` — `StreamEvent` 수신 시 `sessionId` 격리 누락 & `mode` 의존 재구독**
   - 위치: `useEffect` (`adapter.subscribeEvents`, deps `[adapter, mode]`).
   - 문제: 모드를 바꾸는 순간 이전 세션의 지연 도착 이벤트가 새 세션의 `orchestratorTurns`/`workerTurns`/`artifacts`를 오염시킬 수 있다.
   - 해결: `activeSessionIdRef`와 `activeModeRef`를 유지해 `subscribeEvents`는 `[adapter]`로 1회만 구독하고, `ev.sessionId !== activeSessionIdRef.current`인 이벤트는 드롭한다. 세션 전환 시 이전 세션에 `adapter.closeSession(prevSessionId)`를 호출한다.

3. **[높음] `src/types/protocol.ts` & `src/App.tsx` — `turn_completed` 이벤트 누락**
   - 문제: `worker_completed`는 있으나 오케스트레이터/단독 턴 완료 이벤트가 없어 `ChatTurnItem.isStreaming`이 영원히 `true`로 남는다.
   - 해결: `StreamEvent` 유니온에 `turn_completed` variant를 추가하고, 수신 시 해당 `turnId`의 `isStreaming`을 `false`로 마감한다.

4. **[높음] `src/components/TopTokenBand.tsx` — 워크스페이스 경로 하드코딩**
   - 위치: `WORKSPACE_PRESETS` (`C:\workspace\agy-shell` 등 3개 고정).
   - 해결: Tauri Dialog 플러그인(`@tauri-apps/plugin-dialog`)으로 Windows 폴더 선택 버튼(`Browse...`)을 추가하고, 선택한 경로를 `localStorage` 최근 워크스페이스 목록에 누적 저장한다.

5. **[중간] `src/App.tsx` — `MockAdapter` 하드코딩 인스턴스화 & Dev UI 상시 노출**
   - 위치: `export default function App()`의 `new MockAdapter()`.
   - 해결: `'__TAURI_INTERNALS__' in window && import.meta.env.VITE_USE_MOCK !== 'true'` 조건으로 `TauriSpectaAdapter`를 선택하고, `Dev Fault Injection` 버튼 및 `Simulate Missing Codex` 토글은 `import.meta.env.DEV || isMock`일 때만 노출한다.

6. **[중간] `src/components/WorkspaceSplitLayout.tsx` — Mode 1(단독) 턴 취소 버튼 부재**
   - 문제: `Cancel / Interrupt` 버튼이 Worker Pane에만 있어 Mode 1(`command-code` 단독)에서 긴 작업을 중단할 수 없다.
   - 해결: Orchestrator Pane 헤더에도 스트리밍 중 활성화되는 `Stop Turn` 버튼을 추가해 `onCancelTurn(session.sessionId)`를 호출한다.

7. **[중간] `package.json` & `vite.config.ts` — AI Studio 템플릿 잔여물**
   - 제거 대상: `@google/genai`, `express`, `dotenv`, `motion`, `@types/express`, `autoprefixer`, `metadata.json`.
   - `package.json`의 `"name"`을 `"agy-multi-agent-orchestrator"`로 변경하고, `"test:unit": "tsx --test src/utils/protocolLogic.test.ts"` 및 `"tauri": "tauri"` 스크립트를 추가한다.
   - `vite.config.ts`: `clearScreen: false`, `server: { port: 1420, strictPort: true, host: '127.0.0.1' }`, `envPrefix: ['VITE_', 'TAURI_ENV_*']` 추가.

8. **[낮음] `src/main.tsx` — Non-null assertion (`!`)**
   - `document.getElementById('root')!`를 명시적 null 가드 후 마운트로 변경한다.

---

## 3. Windows 로컬 구현 마일스톤 (Execution Roadmap)

- **Phase 0 (환경 부트스트랩 & 프론트 정리)**: `package.json`/`vite.config.ts` 정리, `src-tauri/` Tauri v2 초기화, Clippy `deny` 린트 + `tauri-specta 2.0` 바인딩 파이프라인 개통, 위 결함 #1~#8 수정. *(목표: 빈 `TauriSpectaAdapter`로 `just check` 최초 Green)*
- **Phase 1 (Windows 프로세스 슈퍼바이저 + Preflight)**: `CREATE_NO_WINDOW`, Windows Job Object, `which` + `.cmd` 래퍼/System32 오탐 방지, `run_preflight` 실제 CLI 프로브 완성.
- **Phase 2 (Mode 1 — Command Code 단독)**: `agent-client-protocol` 기반 `cmdc acp` 클라이언트 + 워크스페이스별 풀링 + EOF 자동 복구 + 권한 승인 게이트 + Diff/토큰 스트리밍 완성.
- **Phase 3 (Mode 3-1 — Agy + Command Code MCP 서브에이전트)**: `agy acp` 클라이언트 + `rmcp 2.x` 로컬 MCP 서버 + `delegate_command_code` 도구 + 우측 Worker Pane 실시간 중계 완성.
- **Phase 4 (Mode 4 — Agy + Codex App-Server 워커)**: 상주 `codex app-server` JSON-RPC 브로커 + Git Worktree 매니저 + `turn/steer` / `turn/interrupt` / `review/start` + 양방향 승인 + `-32001` 백오프 완성.
- **Phase 5 (통합 검증 & 릴리스 패키징)**: `docs/03`의 Gate 0~2 전 항목 통과 및 Windows 디버그/릴리스 바이너리 검증.
