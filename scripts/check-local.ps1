param(
    [switch]$Release,
    [switch]$SkipInstall
)

$ErrorActionPreference = 'Stop'

function Write-Step {
    param([string]$Message)
    Write-Host ""
    Write-Host "==> $Message" -ForegroundColor Cyan
}

function Require-Command {
    param(
        [string]$Name,
        [string]$HelpHint
    )
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        Write-Host "[ERROR] 필수 명령 '$Name' 을(를) 찾을 수 없습니다." -ForegroundColor Red
        Write-Host "        안내: $HelpHint" -ForegroundColor Yellow
        exit 1
    }
}

function Invoke-Checked {
    param(
        [string]$Label,
        [scriptblock]$Command
    )
    Write-Step $Label
    & $Command
    if ($LASTEXITCODE -ne 0) {
        Write-Host "[FAIL] $Label (exit code: $LASTEXITCODE)" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}

$RepoRoot = Resolve-Path (Join-Path $PSScriptRoot '..')
Push-Location $RepoRoot

try {
    Write-Step '1/9 로컬 툴체인 사전 점검'
    Require-Command 'node' 'Node.js 22 이상을 설치하세요 (https://nodejs.org/).'
    Require-Command 'npm' 'Node.js 설치 시 포함된 npm이 필요합니다.'
    Require-Command 'cargo' 'Rustup으로 Rust 툴체인을 설치하세요 (https://rustup.rs/).'
    Require-Command 'rustc' 'Rustup으로 Rust 컴파일러를 설치하세요 (https://rustup.rs/).'

    & cargo fmt --version *> $null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "[ERROR] rustfmt 컴포넌트가 없습니다. 'rustup component add rustfmt' 를 실행하세요." -ForegroundColor Red
        exit 1
    }
    & cargo clippy --version *> $null
    if ($LASTEXITCODE -ne 0) {
        Write-Host "[ERROR] clippy 컴포넌트가 없습니다. 'rustup component add clippy' 를 실행하세요." -ForegroundColor Red
        exit 1
    }

    if (-not $SkipInstall -and -not (Test-Path (Join-Path $RepoRoot 'node_modules'))) {
        Invoke-Checked '2/9 npm 의존성 설치' { npm install }
    } else {
        Write-Step '2/9 npm 의존성 확인 완료 (설치 생략)'
    }

    Invoke-Checked '3/9 Rust 포맷 검사 (cargo fmt --check)' {
        cargo fmt --manifest-path crates/sidecar/Cargo.toml --all -- --check
    }

    Invoke-Checked '4/9 Rust 린트 검사 (cargo clippy -D warnings)' {
        cargo clippy --manifest-path crates/sidecar/Cargo.toml --all-targets -- -D warnings
    }

    Invoke-Checked '5/9 Rust 단위·브리지 스모크 테스트 (cargo test)' {
        cargo test --manifest-path crates/sidecar/Cargo.toml
    }

    if ($Release) {
        Invoke-Checked '6/9 Rust 사이드카 릴리스 바이너리 빌드' {
            cargo build --release --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
        }
    } else {
        Invoke-Checked '6/9 Rust 사이드카 디버그 바이너리 빌드' {
            cargo build --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
        }
    }

    Invoke-Checked '7/9 TypeScript 엄격 타입 검사 (lint & lint:orca)' {
        npm run lint
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        npm run lint:orca
    }

    Invoke-Checked '8/9 프런트엔드(Vite) 및 Electron 호스트 번들 빌드' {
        npm run build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        npm run build:electron
    }

    Invoke-Checked '9/9 Node 프로토콜 및 실사이드카 수퍼바이저 통합 테스트' {
        npm run test:unit
    }

    Write-Host ""
    Write-Host "[SUCCESS] 모든 로컬 빌드 및 검증(9/9 단계)이 통과했습니다." -ForegroundColor Green
    Write-Host "  - 웹 프리뷰 실행: npm run dev"
    Write-Host "  - Electron 데스크톱 실행: npm run dev:electron (electron 패키지 설치 필요)"
} finally {
    Pop-Location
}
