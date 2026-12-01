#!/usr/bin/env bash
set -euo pipefail

RELEASE_MODE=false
SKIP_INSTALL=false

for arg in "$@"; do
  case "$arg" in
    --release)
      RELEASE_MODE=true
      ;;
    --skip-install)
      SKIP_INSTALL=true
      ;;
    -h|--help)
      cat <<'EOF'
Usage: bash ./scripts/check-local.sh [--release] [--skip-install]
  --release       Build Rust sidecar in release mode
  --skip-install  Skip npm install even if node_modules is missing
EOF
      exit 0
      ;;
    *)
      echo "[ERROR] 알 수 없는 옵션: $arg" >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

step() {
  printf '\n==> %s\n' "$1"
}

require_cmd() {
  local cmd="$1"
  local hint="$2"
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "[ERROR] 필수 명령 '$cmd' 을(를) 찾을 수 없습니다." >&2
    echo "        안내: $hint" >&2
    exit 1
  fi
}

step "1/9 로컬 툴체인 사전 점검"
require_cmd node "Node.js 22 이상을 설치하세요 (https://nodejs.org/)."
require_cmd npm "Node.js 설치 시 포함된 npm이 필요합니다."
require_cmd cargo "Rustup으로 Rust 툴체인을 설치하세요 (https://rustup.rs/)."
require_cmd rustc "Rustup으로 Rust 컴파일러를 설치하세요 (https://rustup.rs/)."

if ! cargo fmt --version >/dev/null 2>&1; then
  echo "[ERROR] rustfmt 컴포넌트가 없습니다. 'rustup component add rustfmt' 를 실행하세요." >&2
  exit 1
fi
if ! cargo clippy --version >/dev/null 2>&1; then
  echo "[ERROR] clippy 컴포넌트가 없습니다. 'rustup component add clippy' 를 실행하세요." >&2
  exit 1
fi

if [ "$SKIP_INSTALL" = false ] && [ ! -d "$REPO_ROOT/node_modules" ]; then
  step "2/9 npm 의존성 설치"
  npm install
else
  step "2/9 npm 의존성 확인 완료 (설치 생략)"
fi

step "3/9 Rust 포맷 검사 (cargo fmt --check)"
cargo fmt --manifest-path crates/sidecar/Cargo.toml --all -- --check

step "4/9 Rust 린트 검사 (cargo clippy -D warnings)"
cargo clippy --manifest-path crates/sidecar/Cargo.toml --all-targets -- -D warnings

step "5/9 Rust 단위·브리지 스모크 테스트 (cargo test)"
cargo test --manifest-path crates/sidecar/Cargo.toml

if [ "$RELEASE_MODE" = true ]; then
  step "6/9 Rust 사이드카 릴리스 바이너리 빌드"
  cargo build --release --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
else
  step "6/9 Rust 사이드카 디버그 바이너리 빌드"
  cargo build --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
fi

step "7/9 TypeScript 엄격 타입 검사 (lint & lint:orca)"
npm run lint
npm run lint:orca

step "8/9 프런트엔드(Vite) 및 Electron 호스트 번들 빌드"
npm run build
npm run build:electron

step "9/9 Node 프로토콜 및 실사이드카 수퍼바이저 통합 테스트"
npm run test:unit

printf '\n[SUCCESS] 모든 로컬 빌드 및 검증(9/9 단계)이 통과했습니다.\n'
printf '  - 웹 프리뷰 실행: npm run dev\n'
printf '  - Electron 데스크톱 실행: npm run dev:electron (electron 패키지 설치 필요)\n'
