# 01. 프로젝트 큰 맥락, 아키텍처 결정(ADR) 및 FAQ

## 1. 프로젝트 큰 맥락 (Executive Context)

### 1.1 목표
로컬 Windows 환경에 설치·로그인된 공식 에이전트 CLI들을 **별도 API 키나 중계 서버 없이(Zero-Telemetry)** 단일 데스크톱 GUI로 통합하는 **Rust(Tauri v2) + React(TypeScript Strict) 멀티 에이전트 오케스트레이터**를 구축한다.

`g-agy-ya`(Electron 기반 멀티 CLI 래퍼)의 무한 분할 패널·토큰밴드·로컬 인증 승계 개념을 발전시키되, 다음 3가지 원칙을 최우선으로 삼는다.
1. **실행·검증 중 크래시 0 (Zero Runtime Surprise)**: Rust 백엔드(`unwrap`/`expect`/`panic` 컴파일 금지) + TypeScript 초강력 strict + `tauri-specta` 컴파일 타임 IPC 계약 동기화.
2. **명확한 3가지 스코프만 구현 (Scope Lock)**:
   - **Mode 1 (`command-code`)**: Command Code CLI 단독 GUI (`cmdc acp`)
   - **Mode 3-1 (`agy-cmd`)**: Agy 오케스트레이터(`agy acp`) + Command Code 서브에이전트(로컬 MCP 브리지)
   - **Mode 4 (`agy-codex`)**: Agy 오케스트레이터(`agy acp`) + Codex 워커(`codex app-server`, Git Worktree 격리)
   - *(제외)* **Freebuff**는 소스 공개 여부와 무관하게 무료 모드에서 서드파티 래핑/자체 빌드가 서버 측(`third_party_client_warning`)에서 차단되므로 본 프로젝트 스코프에서 영구 제외한다.
3. **하이브리드 분업 전략**:
   - **완료 (AI Studio / Gemini 4 Argon)**: React + Tailwind v4 + TS Strict UI 셸, 분할 레이아웃, 상태/프로토콜 타입, `MockAdapter` 기반 인터랙티브 프로토타입 생성 완료.
   - **다음 단계 (Windows 로컬)**: Tauri v2 + Rust 백엔드 이식, 실제 CLI 프로토콜 어댑터 구현, 컴파일·테스트·실기 검증 게이트 통과.

---

## 2. 빌드에 필요한 확정 아키텍처 결정 (ADR)

### ADR-01: 데스크톱 셸 및 프론트엔드 스택
- **결정**: **Tauri v2** + **React 19 (Vite SPA)** + **Tailwind CSS v4** + **TypeScript Strict**.
- **근거**: Next.js의 SSR/RSC는 정적 WebView2 기반 데스크톱 앱에서 불필요한 빌드 충돌을 유발한다. Vite React SPA는 Tauri v2의 공식 1급 타깃이다.
- **TS 강제 플래그** (`tsconfig.json` 유지):
  - `strict: true`, `noUncheckedIndexedAccess: true`, `exactOptionalPropertyTypes: true`, `noImplicitOverride: true`, `noFallthroughCasesInSwitch: true`.

### ADR-02: Rust 백엔드 Zero-Panic 정책
- **결정**: `src-tauri/Cargo.toml`에 Clippy 린트를 `deny` 레벨로 고정한다.
  ```toml
  [lints.clippy]
  unwrap_used = "deny"
  expect_used = "deny"
  panic = "deny"
  todo = "deny"
  unimplemented = "deny"
  ```
  근거: 모든 실패(프로세스 미발견, EOF, JSON-RPC 에러, 타임아웃, 권한 거부)는 패닉 대신 thiserror 기반 AppError enum으로 직렬화해 UI의 ErrorToastBanner로 전달하고 복구(재연결/재시도) 가능해야 한다.
ADR-03: Rust ↔ TypeScript IPC 계약 (tauri-specta 2.0)
결정: tauri-specta 2.0 + specta 2.0을 사용해 Rust #[tauri::command] + #[specta::specta] 및 스트리밍용 tauri::ipc::Channel<StreamEvent>에서 src/bindings.ts를 자동 생성한다.
근거: 문자열 기반 invoke("...") 호출은 리팩터링 시 런타임 불일치를 만든다. bindings.ts 자동 생성 후 tsc --noEmit을 돌리면 Rust↔TS 스키마 불일치가 컴파일 타임에 100% 차단된다.
ADR-04: ACP 연동 (agy acp, cmdc acp)
결정: 공식 Rust ACP SDK인 agent-client-protocol (v1.0+) + agent-client-protocol-tokio (+ 필요 시 agent-client-protocol-rmcp)를 사용한다.
Windows 및 Command Code 특이 제약 반영:
Windows에서 Command Code 실행 바이너리는 cmdc 우선 탐색 후 cmd 폴백(Windows 내장 cmd.exe와 충돌 방지 필수!).
cmdc acp는 **1 프로세스 = 1 프로젝트 cwd**만 서빙하므로 Rust 백엔드에 HashMap<PathBuf, ManagedAcpProcess> 풀을 둔다.
Windows 대형 MCP 응답 시 EOF 종료 보고(#859)에 대비해 슈퍼바이저가 비정상 종료 감지 시 자동 재기동 + session/load 복구 시도 및 AppError::RpcError(-32099) emit.
ADR-05: 오케스트레이터 → 워커 위임용 로컬 MCP 브리지 (rmcp >= 2.0.0)
결정: Rust 백엔드(Tauri 메인 프로세스) 내부에 공식 Rust MCP SDK rmcp (>= 2.0.0 필수) 기반 로컬 MCP 서버(Streamable HTTP on 127.0.0.1:<ephemeral_port> + 토큰/Host 검증, 또는 stdio 브리지)를 호스팅한다.
보안 결정: rmcp < 1.4.0의 로컬 DNS Rebinding 취약점(CVE-2026-42559) 및 < 2.0.0의 OAuth 결함을 피하기 위해 반드시 **rmcp >= 2.0.0**을 고정한다.
Antigravity(agy) 연동 결정:
ag의 내장 Custom Subagents(.agents/agents/*.md)는 내부 모델 전용이므로 외부 CLI(cmdc, codex) 위임에 사용하지 않는다.
agy CLI의 프로젝트 로컬 .agents/mcp_config.json 미인식 버그(antigravity-cli#60)를 피하기 위해, 앱이 스폰하는 agy acp에 --ide-mcp-port <port> (우선) 또는 **전용 플러그인 ~/.gemini/config/plugins/agy-studio-bridge/mcp_config.json**으로 MCP 브리지를 주입한다.
코딩 워커 장기 실행이 기본 180초 타임아웃에 걸리지 않도록 MCP 설정에 "timeoutSeconds": -1 및 도구별 "background": "always", "eager": true (또는 비동기 job_id 패턴)를 적용한다.
ADR-06: Codex 워커 브로커 (codex app-server + Git Worktree)
결정: OpenAI가 제거한 codex mcp-server나 제약이 많은 codex exec --json 대신, codex app-server (stdio JSON-RPC 2.0) 상주 브로커(openai/codex-plugin-cc의 broker 패턴)를 Rust로 구현한다.
근거:
워크스페이스당 1개 상주 프로세스로 cold-start 제거.
thread/start|resume|fork, turn/start, turn/steer(중간 지시), turn/interrupt(즉시 취소), review/start(교차 리뷰), 양방향 승인(execCommandApproval, applyPatchApproval)을 네이티브 지원.
과부하 에러 코드 -32001 발생 시 지수 백오프 재시도 적용.
agy와 파일 동시 수정 충돌을 원천 차단하기 위해 Codex 워커 작업은 기본으로 격리된 Git Worktree(.worktrees/codex-wt-<shortid>)에서 실행하고, 완료 후 unified diff를 Artifact Viewer로 전송한다.
ADR-07: Windows 프로세스 수명주기 & 무창 실행
결정:
모든 자식 CLI 스폰에 Windows CREATE_NO_WINDOW (0x08000000) 플래그 적용.
which 크레이트로 실행 파일 절대 경로를 사전 해석. .cmd/.bat 래퍼인 경우 안전하게 cmd.exe /D /S /C 또는 Node 직접 실행으로 처리하며, Command Code 탐색 시 C:\Windows\System32\cmd.exe를 절대 오탐하지 않도록 파일명·버전 출력(cmdc --version)으로 이중 검증한다.
앱 프로세스에 **Windows Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)**를 바인딩하고 모든 자식 CLI 프로세스를 할당하여, GUI가 비정상 종료되어도 좀비 프로세스가 0개 남도록 보장한다.
ADR-08: BackendAdapter 경계 불변 및 직렬화 규약
결정: React 컴포넌트는 Tauri API(@tauri-apps/api)를 직접 import하지 않는다. 모든 백엔드 호출은 src/adapters/BackendAdapter.ts를 통해서만 수행하며, src/App.tsx의 진입점에서만 TauriSpectaAdapter vs MockAdapter를 선택한다.
Serde 규약:
AppError: #[serde(tag = "kind")] + 필드 camelCase
StreamEvent: #[serde(tag = "type", rename_all = "snake_case")] + 필드 camelCase
AgentMode / PermissionMode / SandboxMode: #[serde(rename_all = "kebab-case")]

### 3. 자주 묻는 질문 (FAQ)

Q1. codex mcp-server를 agy의 mcp_config.json에 그냥 넣으면 훨씬 간단한데 왜 codex app-server 브로커를 직접 짜나요?
OpenAI가 codex mcp-server 명령과 바이너리를 공식 제거했습니다. 또한 Electron/Tauri 메인 프로세스가 브로커 역할을 겸해야만, agy가 워커를 호출하는 순간 GUI 우측 Worker Pane에 실시간 스트리밍·승인 카드·Live Steer·Worktree Diff를 중계할 수 있습니다.

Q2. codex exec --json을 쓰면 구현이 더 짧지 않나요?
codex exec --json은 단발성 실행이라 매 턴 cold-start가 발생하고, turn/steer(진행 중 수정 지시)와 양방향 권한 승인이 불가능합니다. 또한 도구 활성 시 --output-schema 무시(#15451), MCP elicitation 미지원(#60400) 이슈가 있어 GUI 워커 엔진으로는 codex app-server가 정석입니다.

Q3. Command Code CLI는 소스가 비공개라는데 Rust에서 어떻게 연동하나요?
소스가 비공개여도 공식 **ACP 표준(cmdc acp)**과 **NDJSON 헤드리스(cmdc -p --output-format json)**를 1급 인터페이스로 제공합니다. Zed 에디터가 쓰는 agent-client-protocol Rust 크레이트로 표준 JSON-RPC stdio 통신을 붙이면 됩니다.

Q4. Windows에서 cmd를 찾으면 Windows 기본 명령 프롬프트(C:\Windows\System32\cmd.exe)가 잡히지 않나요?
맞습니다. 매우 치명적인 Windows 함정입니다. Command Code 공식 Windows 별칭인 cmdc (cmdc.exe / cmdc.cmd)를 1순위로 탐색하고, System32\cmd.exe 경로는 블랙리스트로 명시 배제해야 합니다.

Q5. agy 커스텀 서브에이전트(.agents/agents/*.md)로 Command Code나 Codex를 등록하면 안 되나요?
.agents/agents/*.md의 model 필드는 Antigravity 내부 모델(inherit|flash|pro)만 받습니다. 대신 agy에 우리 앱의 로컬 MCP 서버를 연결해 delegate_to_command_code / codex_run_task 도구를 노출하면 agy가 오케스트레이터로서 자연스럽게 외부 워커를 호출합니다.

Q6. MockAdapter는 Tauri 이식 후 삭제해야 하나요?
삭제하지 마세요. 브라우저 전용 UI 회귀 테스트 및 Fault Injection(EOF/크래시/바이너리 누락) 검증 도구로 계속 유지하되, 실제 Tauri 런타임('__TAURI_INTERNALS__' in window)에서는 기본으로 TauriSpectaAdapter가 로드되도록 분기합니다.

Q7. App.tsx를 그대로 Tauri에 올리면 왜 위험한가요?
현재 AI Studio에서 생성된 App.tsx는 마운트 직후와 모드/워크스페이스 전환 때마다 DEFAULT_PROMPT_BY_MODE를 자동으로 sendPrompt 호출합니다. 실제 TauriSpectaAdapter에 연결한 상태에서 그대로 두면 앱을 켜자마자 실제 유료 토큰이 소모되고 파일이 수정됩니다. 반드시 이식 Phase 0에서 자동 프롬프트 발사를 MockAdapter 데모 전용으로 격리하거나 제거해야 합니다.

Q8. rmcp는 왜 반드시 2.0.0 이상이어야 하나요?
1.4.0 미만은 로컬 Streamable HTTP 서버의 Host 헤더 미검증 DNS Rebinding 취약점(CVE-2026-42559)이, 2.0.0 미만은 OAuth 보안 결함이 존재합니다. 로컬 PC에서 셸 명령을 실행할 수 있는 MCP 서버이므로 최신 2.x 사용이 필수입니다.
