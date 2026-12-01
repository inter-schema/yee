# AGY Multi-Agent Orchestrator

Electron 데스크톱 호스트(`electron/`)와 Tauri 비의존 로컬 Rust 사이드카(`crates/sidecar/`)로 구성된 멀티 에이전트 워크스페이스 오케스트레이터입니다.

## 주요 구성

- **React + Vite UI (`src/`)**: SplitTree 멀티 페인, 통합 채팅, Git Diff 뷰어, Rust Orchestrator 제어 패널(`Orca-RS`)
- **Electron 호스트 (`electron/`)**: 플러그인 커널, 설정 저장소(`agy-desk-plugins.json`), `SidecarSupervisor` 수명 관리
- **Rust 사이드카 (`crates/sidecar/`)**: `127.0.0.1` 루프백 JSON-RPC 2.0 + SSE + `rmcp` MCP 브리지(`agy` / `cmdc` ACP 및 `codex` app-server 연동, Git Worktree 격리, 권한·샌드박스 정책 집행)

## 빠른 시작

### 1. 원클릭 빌드 및 전체 검증

```bash
# macOS / Linux
bash ./scripts/check-local.sh

# Windows (PowerShell)
.\scripts\check-local.ps1
```

릴리스 바이너리까지 빌드하려면 `--release` (`-Release`) 플래그를 추가하세요.

### 2. 실행

```bash
# 로컬 웹 프리뷰 (127.0.0.1:3000)
npm run dev

# 외부/컨테이너 프리뷰 바인딩 (0.0.0.0:3000)
npm run dev:preview

# Electron 데스크톱 + 로컬 Rust 사이드카 (electron 설치 필요)
npm run build:sidecar
npm run dev:electron
```

자세한 설치·실행 안내는 [로컬 설정 가이드](docs/LOCAL_SETUP_GUIDE.md)를 참고하세요.
