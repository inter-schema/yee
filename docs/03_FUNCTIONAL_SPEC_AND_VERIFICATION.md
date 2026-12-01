# 03. 상세 기능설계서(FSD) 및 검증 절차서

## 1. 목표 저장소 구조

```text
agy-multi-agent-orchestrator/
├── docs/
│   ├── 01_CONTEXT_AND_DECISIONS.md
│   ├── 02_CURRENT_STATE.md
│   └── 03_FUNCTIONAL_SPEC_AND_VERIFICATION.md
├── justfile                           # 단일 검증 게이트 (just check)
├── package.json
├── tsconfig.json
├── vite.config.ts
├── src/
│   ├── bindings.ts                    # [자동 생성] tauri-specta 출력물 (수동 편집 금지)
│   ├── adapters/
│   │   ├── BackendAdapter.ts
│   │   ├── MockAdapter.ts
│   │   └── TauriSpectaAdapter.ts      # [신규] bindings.ts <-> BackendAdapter 어댑터
│   ├── components/                    # 기존 5개 컴포넌트 (+ 소폭 보완)
│   ├── types/protocol.ts
│   ├── utils/protocolLogic.ts
│   └── App.tsx
└── src-tauri/
    ├── Cargo.toml                     # clippy unwrap/expect/panic deny
    ├── tauri.conf.json
    ├── capabilities/default.json      # dialog:allow-open 등 최소 권한
    └── src/
        ├── main.rs / lib.rs           # Tauri 빌더 + specta 등록 + 앱 종료 훅
        ├── error.rs                   # AppError enum (thiserror + specta::Type)
        ├── protocol.rs                # StreamEvent 및 DTO (protocol.ts 1:1 매핑)
        ├── state.rs                   # OrchestratorState (세션, 승인 게이트, 프로세스 풀)
        ├── ipc/
        │   └── commands.rs            # #[tauri::command] #[specta::specta] 전체
        ├── process/
        │   ├── mod.rs
        │   ├── preflight.rs           # agy / cmdc / codex / git 바이너리 탐색 및 버전 프로브
        │   ├── win_job.rs             # Windows Job Object (KILL_ON_JOB_CLOSE) + CREATE_NO_WINDOW
        │   └── worktree.rs            # Git Worktree 생성, diff 추출, 안전 정리
        ├── engines/
        │   ├── acp_client.rs          # agent-client-protocol v1.0+ 래퍼 (agy acp / cmdc acp 공용)
        │   ├── acp_pool.rs            # 워크스페이스(PathBuf)별 cmdc acp 풀 + EOF 재기동 슈퍼바이저
        │   └── codex_broker.rs        # codex app-server stdio JSON-RPC 상주 브로커
        └── mcp/
            └── bridge_server.rs       # rmcp >= 2.0.0 로컬 MCP 서버 (Agy -> Cmd / Codex 위임)
```

2. IPC 계약 및 데이터 모델 명세

2.1 Rust ↔ TS 직렬화 정확 일치 규칙
src-tauri/src/protocol.rs와 src-tauri/src/error.rs의 모든 타입은 #[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]를 구현한다.
AgentMode: #[serde(rename_all = "kebab-case")] → CommandCode, AgyCmd, AgyCodex
EngineSource: #[serde(rename_all = "lowercase")] → Agy, Cmd, Codex
PermissionMode: #[serde(rename_all = "kebab-case")] → Default, AutoAccept, Plan, DontAsk, Bypass
SandboxMode: #[serde(rename_all = "kebab-case")] → ReadOnly, WorkspaceWrite
AppError: #[serde(tag = "kind")] + 각 variant 필드 #[serde(rename_all = "camelCase")]
Variants: BinaryNotFound, ProcessCrashed, RpcError, Timeout, Cancelled, PermissionDenied, Unknown
StreamEvent: #[serde(tag = "type", rename_all = "snake_case")] + 각 variant 필드 #[serde(rename_all = "camelCase")]
Variants: TextDelta, ReasoningDelta, ToolStarted, ToolCompleted, DiffReady, ApprovalRequired, WorkerSpawned, WorkerEvent, WorkerCompleted, TurnCompleted (신규 추가), UsageUpdated, Error.

2.2 Tauri Commands (src-tauri/src/ipc/commands.rs)
Command	입력 파라미터	반환 타입	설명
run_preflight	없음	Result<Vec<CliStatus>, AppError>	agy, cmdc, codex (+ 내부적으로 git) 경로·버전·지연시간 병렬 프로브
create_session	CreateSessionInput, on_event: Channel<StreamEvent>	Result<SessionInfo, AppError>	모드별 엔진 초기화, 채널 바인딩, SessionInfo 반환 (프롬프트 자동 실행 금지)
close_session	session_id: String	Result<(), AppError>	세션 정리, 필요 시 임시 Worktree 청소 정책 적용
send_prompt	session_id: String, prompt: String, options: SendPromptOptions	Result<(), AppError>	비동기 턴 디스패치 시작 (스트림은 Channel<StreamEvent>로 푸시)
steer_worker	worker_id: String, instruction: String	Result<(), AppError>	실행 중인 워커에 중간 지시(codex: turn/steer, cmdc: 세션 주입/큐잉)
cancel_turn	target_id: String	Result<(), AppError>	session_id 또는 worker_id 대상 즉시 중단(session/cancel 또는 turn/interrupt)
resolve_approval	approval_id: String, decision: ApprovalDecision	Result<(), AppError>	대기 중인 oneshot::Sender<ApprovalDecision> 해제 → 하위 CLI 승인 응답 송신
채널 설계 참고: TauriSpectaAdapter는 createSession 호출 시 new Channel<StreamEvent>()를 생성해 넘기고, 수신된 이벤트를 subscribeEvents 리스너들에게 fan-out한다.

3. 기능별 상세 설계 (F-01 ~ F-05)

F-01: Preflight CLI 탐지 및 Windows 프로세스 슈퍼바이저
탐색 규칙:
agy: which("agy") → agy --version 실행 (타임아웃 3,000ms).
cmdc: which("cmdc") 우선. 미발견 시 PATH에서 cmd를 찾되 System32 cmd.exe는 무조건 제외하고, --version 출력에 Command Code 시그니처가 있을 때만 인정.
codex: which("codex") → codex --version 실행.
.cmd / .bat 파일이 탐지되면 Windows Command 래퍼가 경로 공백 이스케이프를 포함해 안전 실행.
수명주기 보장 (win_job.rs):
앱 초기화 시 CreateJobObjectW + SetInformationJobObject(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) 생성.
스폰되는 모든 agy, cmdc, codex 자식 프로세스에 creation_flags(0x08000000)(CREATE_NO_WINDOW) 적용 후 Job Object에 등록.

F-02: Mode 1 — Command Code 단독 (command-code)
acp_pool.rs가 workspacePath를 키로 기존 cmdc acp 프로세스를 조회하거나 새로 스폰한다(current_dir = workspacePath).
agent-client-protocol 클라이언트로 initialize → session/new (또는 재연결 시 session/load) 수행.
send_prompt 수신 시 session/prompt 호출 → ACP 알림을 StreamEvent로 변환해 전송:
텍스트/추론 청크 → text_delta / reasoning_delta (source: "cmd")
도구 호출/완료 → tool_started / tool_completed
파일 편집 전/후 diff → diff_ready
권한 요청(session/request_permission) → PermissionMode가 auto-accept/dont-ask/bypass 또는 세션 허용 플래그가 켜져 있으면 즉시 허용; default면 oneshot 채널을 state.approvals에 등록하고 approval_required emit 후 사용자 응답 대기.
턴 종료 → usage_updated + turn_completed.
EOF 복구: stdio 파이프가 예상치 못한 EOF로 닫히면 풀에서 손상 프로세스를 제거하고 AppError::RpcError { code: -32099, endpoint: "cmd://acp/stdio", ... }를 emit한다. 사용자가 Reconnect & Retry Turn 클릭 시 새 cmdc acp 스폰 후 기존 session_id로 session/load를 시도한다.

F-03: Mode 3-1 — Agy 오케스트레이터 + Command Code 서브에이전트 (agy-cmd)
로컬 MCP 브리지 (mcp/bridge_server.rs):
rmcp >= 2.0.0 Streamable HTTP 서버를 127.0.0.1:0(OS 할당 포트)에 바인딩.
노출 MCP 도구:
delegate_command_code(task: String, files?: Vec<String>, max_turns?: u32): 내부적으로 acp_pool의 cmdc acp 세션을 호출하여 작업을 수행한다.
cancel_command_code_worker(worker_id: String)
실시간 UI 중계 흐름:
ag가 delegate_command_code를 호출하는 즉시 Rust 브리지가 worker_spawned emit.
cmdc acp가 뿜는 추론·도구·승인 요청·diff를 **동일한 Channel<StreamEvent>**로 실시간 포워딩(source: "cmd", Worker Pane & Artifact Viewer에 라이브 표시).
cmdc가 권한을 요청하면 MCP 도구 호출을 멈추지 않고 approval_required를 GUI로 띄워 사용자가 승인/거부할 때까지 oneshot 대기.
작업 완료 시 worker_completed emit 후, 요약 결과 + 변경 파일 목록 + session_id만 JSON으로 agy에 MCP tool result 반환 (오케스트레이터 컨텍스트 오염 방지).
agy acp 스폰 및 브리지 연결:
agy acp --ide-mcp-port <port>로 스폰(미지원 버전 폴백 시 ~/.gemini/config/plugins/agy-studio-bridge/mcp_config.json에 "timeoutSeconds": -1, "tools": { "delegate_command_code": { "background": "always", "eager": true } } 기록).
ag의 스트림은 source: "agy"(좌측 Orchestrator Pane), cmdc의 스트림은 source: "cmd"(중앙 Worker Pane)로 라우팅.

F-04: Mode 4 — Agy 오케스트레이터 + Codex 워커 (agy-codex)
Codex 상주 브로커 (engines/codex_broker.rs):
워크스페이스당 1개의 codex app-server (stdio JSON-RPC 2.0) 프로세스 유지.
핸드셰이크: initialize → initialized 알림 송신.
RPC 메서드 매핑:
태스크 시작: thread/start (또는 재사용 시 thread/resume) → turn/start (cwd = Worktree 경로, sandbox = SandboxMode, effort 설정).
Live Steer: UI steer_worker 호출 → turn/steer 송신 → worker_event(status: "steered") emit.
즉시 중단: UI cancel_turn 호출 → turn/interrupt 송신 → worker_event(status: "cancelled") emit.
코드 리뷰: review/start 지원.
서버 알림/요청 매핑:
item/agentMessage/delta → text_delta(source: "codex")
item/reasoning/summaryTextDelta → reasoning_delta(source: "codex")
item/started / item/completed → tool_started / tool_completed / worker_event
execCommandApproval / applyPatchApproval → approval_required (oneshot 대기 후 JSON-RPC 응답 반환)
JSON-RPC 에러 -32001(busy) → 지수 백오프(200ms → 400ms → 800ms, 최대 3회) 자동 재시도; 초과 시 AppError::RpcError emit.
Git Worktree 격리 (process/worktree.rs):
ag-codex 세션에서 워커 작업 시작 시 workspacePath가 Git 저장소인지 검사(git rev-parse --is-inside-work-tree).
Git 저장소이고 SandboxMode::WorkspaceWrite일 때 .worktrees/codex-wt-<shortid> 브랜치(codex/wt-<shortid>)를 생성해 Codex 워커의 cwd로 할당한다.
턴 완료(또는 패치 승인 직후) git -C <worktree> diff HEAD로 Unified Diff를 추출해 diff_ready를 emit한다.
비-Git 디렉터리에서는 경고(worker_event) 후 워크스페이스 쓰기 락(tokio::sync::RwLock) 하에 실행한다.
로컬 MCP 브리지 노출 도구 (agy → codex):
codex_run_task(prompt: String, sandbox?: SandboxMode, use_worktree?: bool)
codex_steer_task(worker_id: String, instruction: String)
codex_review_diff(base_ref?: String)
codex_cancel_task(worker_id: String)

F-05: 토큰 텔레메트리 통합 (usage_updated)
각 턴 종료 및 중간 usage 이벤트 수신 시 OrchestratorState가 orchestrator(agy 또는 Mode 1의 cmd)와 worker(cmd 또는 codex)의 inputTokens, outputTokens, cachedTokens, tokensPerSec(턴 경과 시간 기반 실측), 추정 비용을 집계해 usage_updated로 전송한다.

4. 강제 검증 절차 (Verification Protocol & Acceptance Gates)

모든 Phase의 PR/커밋은 아래 3단계 게이트를 순서대로 통과해야 "완료"로 인정한다.

Gate 0: 자동 컴파일·타입·린트·계약 동기화 게이트 (just check)
루트에 justfile을 두고 매 작업 완료마다 실행한다. 경고 1개라도 실패로 간주한다.
Makefile

# justfile
check:
    cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
    cargo test --manifest-path src-tauri/Cargo.toml --lib export_bindings
    cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
    cargo test --manifest-path src-tauri/Cargo.toml
    npm run lint
    npm run test:unit
    npm run build

검증 포인트:
export_bindings 테스트가 src/bindings.ts를 재생성하고, 직후 npm run lint (tsc --noEmit)가 통과해야 한다 → Rust ↔ TS IPC 타입 100% 일치 증명.
clippy -- -D warnings 통과 → Rust 백엔드 내 unwrap/expect/panic 0개 증명.
npm run test:unit (tsx --test src/utils/protocolLogic.test.ts + TauriSpectaAdapter 매핑 테스트) 100% 통과.

Gate 1: Rust/TS 단위 및 모의(Fake Stdio) 통합 테스트
실제 유료 LLM을 호출하지 않고 가짜 stdio 바이너리/스크립트로 결정적(deterministic) 검증을 수행한다.
테스트 ID	검증 대상	통과 기준
UT-01	error.rs / protocol.rs Serde 라운드트립	모든 AppError 7종 및 StreamEvent 12종이 protocol.ts JSON 포맷과 정확히 직렬화/역직렬화됨
UT-02	preflight.rs Windows 경로 오탐 방지	System32\cmd.exe가 Command Code로 오인되지 않고 missing 또는 cmdc로 정확히 판정됨
UT-03	acp_pool.rs EOF 복구	가짜 ACP 프로세스가 1회 응답 후 stdout을 강제 종료(EOF) 시 AppError::RpcError(-32099) emit + 다음 요청 시 새 프로세스 스폰 성공
UT-04	codex_broker.rs -32001 백오프 & steer/interrupt	가짜 codex app-server가 -32001 2회 반환 후 3회째 성공 시 정상 완료; steer/interrupt 요청 JSON-RPC 포맷 정확
UT-05	worktree.rs 격리 & Diff 생성	임시 Git repo에서 Worktree 생성 → 파일 수정 → Unified Diff 추출 → Worktree 삭제 후 메인 브랜치 working tree clean 확인
UT-06	TauriSpectaAdapter.ts 결과 변환 & sessionId 필터	specta { status: "error", error } → { ok: false, error } 변환 확인; 이전 sessionId 이벤트가 UI 상태에 반영되지 않음 확인

Gate 2: Windows 실기 E2E 수동·스크립트 검증 시나리오 (cargo tauri dev)
실제 Windows PC에서 agy, cmdc, codex 로그인 완료 상태에서 아래 7개 시나리오를 순서대로 통과해야 한다.
V-01 (부팅 무결성 & Preflight)
앱 실행 직후 어떠한 프롬프트도 자동 발사되지 않아야 함 (토큰 소비 0, 워크스페이스 변경 0).
상단 Preflight CLI 클릭 시 agy, cmdc, codex 3개 모두 실제 Windows 경로·버전·HEALTHY 표시. 검은 cmd 콘솔 창이 단 한 번도 깜빡이지 않아야 함.
V-02 (Mode 1 — Command Code 단독)
폴더 선택기로 테스트 Git 프로젝트 열기 → 읽기 전용 분석 프롬프트 전송 → 스트리밍·토큰밴드 업데이트·turn_completed 정상 종료 확인.
파일 수정 프롬프트 전송(Perm: default) → ApprovalCard 대기 확인 → Allow 클릭 시 수정 적용 및 우측 Artifact & Unified Diff Viewer에 diff 표시.
작업 중 Stop Turn 클릭 시 즉시 중단 확인.
V-03 (Mode 3-1 — Agy + Command Code 서브에이전트)
3-1: Agy+Cmd 전환 → "Command Code 서브에이전트에게 README 오타 검수 및 수정 위임해줘" 전송.
좌측 Pane에 agy 계획 출력 → 중앙 Worker Pane에 worker_spawned + cmdc 실시간 툴콜 스트리밍 → 승인 카드 Allow → 우측 Diff 뷰어 갱신 → 상단 토큰밴드에 Orchestrator (agy)와 Worker (cmd) 수치가 각각 표시되는지 확인.
V-04 (Mode 4 — Agy + Codex App-Server 워커 + Worktree + Live Steer)
4: Agy+Codex 전환 → 코드 구현 + 테스트 추가 프롬프트 전송.
중앙 Worker Pane 메타데이터 바에 .worktrees/codex-wt-... 경로 및 브랜치명 표시 확인.
워커 실행 중 하단 Live Steer 입력창에 제약 추가(예: "함수에 doc comment도 추가해줘") 전송 → steered 이벤트 반영 확인.
apply_patch 승인 카드에서 Allow 클릭 → Diff 뷰어에 Worktree diff 표시, 메인 브랜치는 오염되지 않았는지 git status로 확인.
V-05 (중단 및 거부 복원력)
승인 카드에서 Deny 클릭 시 워커가 크래시 없이 우아하게 취소 상태로 전환되고 다음 턴 입력이 정상 동작할 것.
V-06 (EOF 크래시 복구)
실행 중인 cmdc 또는 codex 자식 프로세스를 PowerShell Stop-Process -Id <pid> -Force로 강제 종료 → 앱이 죽지 않고 상단 ErrorToastBanner에 AppError::RpcError 또는 ProcessCrashed 표시 → Reconnect & Retry Turn 클릭 시 자동 복구 확인.
V-07 (Windows 좀비 프로세스 0 검증 — 필수)
3개 모드를 모두 한 번씩 실행한 뒤 GUI 앱 창을 닫는다(및 작업 관리자에서 강제 종료 테스트 1회 추가).
PowerShell에서 아래 명령 실행 시 앱이 띄운 잔류 자식 프로세스가 0개여야 한다.
Powershell

Get-Process | Where-Object { $_.ProcessName -match '^(agy|cmdc|codex)$' }

5. 최종 완료 기준 (Definition of Done)

just check (fmt, specta export, clippy deny, cargo test, tsc --noEmit, unit test, vite build) 에러·경고 0.

cargo tauri build --debug로 생성된 Windows .exe 단독 실행 성공.

Gate 1 (UT-01 ~ UT-06) 전 항목 통과.

Gate 2 (V-01 ~ V-07) 전 항목 통과 및 좀비 프로세스 0 확인.

src/App.tsx 외 React 컴포넌트 어디에도 @tauri-apps/* 직접 import 없음 (BackendAdapter 경계 준수).
