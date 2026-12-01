# 로컬 PC 원클릭 빌드·검증 및 실행 가이드

이 문서는 `g-agy-ya` 기반 Electron UI와 Tauri 비의존 Rust 사이드카(`crates/sidecar`) 통합본을 **로컬 PC(Windows / macOS / Linux)** 에서 한 번에 빌드·검증·실행하기 위한 가이드입니다.

---

## 1. 사전 준비 도구

로컬 PC에 아래 도구가 설치되어 있어야 합니다.

1. **Node.js 22 이상** (npm 포함)
2. **Rust 툴체인 (`rustup`)** + `rustfmt`, `clippy` 컴포넌트
   ```bash
   rustup component add rustfmt clippy
   ```
3. **Git** (`worktree` 격리 및 diff 기능용)
4. *(선택)* **데스크톱 창 실행용 Electron 바이너리**:
   웹 프리뷰만 확인할 때는 불필요하며, 로컬 Electron 데스크톱 앱으로 띄울 때만 1회 설치합니다.
   ```bash
   npm install --no-save electron
   ```

---

## 2. 원클릭 전체 빌드 및 검증

아래 스크립트는 **Rust 포맷·린트·단위/브리지 테스트·사이드카 바이너리 빌드 → TypeScript 엄격 타입 검사 → Vite/Electron 번들 빌드 → Node 수퍼바이저 실연동 통합 테스트**까지 9단계를 순서대로 실행합니다.

### Windows (PowerShell)

```powershell
# 빠른 검증 (디버그 사이드카 빌드 포함)
.\scripts\check-local.ps1

# 배포용 릴리스 사이드카 바이너리까지 빌드
.\scripts\check-local.ps1 -Release
```

### macOS / Linux (Bash)

```bash
# 빠른 검증 (디버그 사이드카 빌드 포함)
bash ./scripts/check-local.sh

# 배포용 릴리스 사이드카 바이너리까지 빌드
bash ./scripts/check-local.sh --release
```

### OS 공통 npm / just 명령

```bash
# OS를 자동 감지해 check-local.ps1 또는 check-local.sh 실행
npm run check:local

# release 빌드로 실행
npm run check:local -- --release

# just가 설치된 경우
just check
```

> 참고: `check-local` 스크립트에 `--skip-install` (Windows는 `-SkipInstall`) 옵션을 넘기면 `node_modules` 확인 단계를 건너뜁니다.

---

## 3. 실행 방법

### A. Electron 데스크톱 + 로컬 Rust 사이드카 (실환경 모드)

```bash
# 1) Electron 바이너리 1회 설치 (미설치 시)
npm install --no-save electron

# 2) 내 OS용 Rust 사이드카 빌드 (check-local 실행 시 이미 완료됨)
npm run build:sidecar

# 3) Vite + Electron 호스트 동시 실행
npm run dev:electron
```

- Electron 호스트의 `SidecarSupervisor`가 `crates/sidecar/target/release` → `debug` 순으로 `agy-orchestrator-sidecar(.exe)` 바이너리를 자동 탐색해 `--port 0`으로 실행합니다.
- 다른 경로의 바이너리를 지정하려면 `ORCA_SIDECAR_BIN` 환경 변수를 설정하세요.

### B. 브라우저 웹 프리뷰 모드

```bash
# 기본: 로컬 PC 전용 (127.0.0.1:3000)
npm run dev

# 외부/컨테이너 프리뷰 바인딩이 필요한 경우에만 사용 (0.0.0.0:3000)
npm run dev:preview
```

- `http://localhost:3000` 에서 전체 워크스페이스 UI(SplitTree, Token Band HUD, Orca 제어 패널, 승인/Diff/오류 시뮬레이션 프리뷰)를 바로 확인할 수 있습니다.

---

## 4. 보안 및 프로세스 수명 관리 요약

- **루프백 전용 바인딩**: Rust 사이드카 HTTP JSON-RPC(`/rpc`), SSE(`/events`), `rmcp 2.2` MCP 브리지는 모두 `127.0.0.1` 임의 포트에만 바인딩됩니다.
- **토큰 인증**: 기동 시 1회성 랜덤 Bearer 토큰을 생성해 stdout 핸드셰이크로 전달하며, 상수 시간 비교로 모든 RPC/SSE 요청을 검증합니다.
- **자식 프로세스 정리**: `shell: false`, `windowsHide: true`로 스폰하고, 추적된 PID/프로세스 트리만 종료해 좀비 프로세스를 남기지 않습니다.
