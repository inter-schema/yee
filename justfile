check: preflight_guard
    cargo fmt --manifest-path crates/sidecar/Cargo.toml --all -- --check
    cargo clippy --manifest-path crates/sidecar/Cargo.toml --all-targets -- -D warnings
    cargo test --manifest-path crates/sidecar/Cargo.toml
    cargo build --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
    npm run lint
    npm run lint:orca
    npm run build
    npm run build:electron
    npm run test:unit

preflight_guard:
    @command -v cargo >/dev/null || (echo 'cargo not found; rust must be installed (https://rustup.rs)' && exit 1)
    @command -v node >/dev/null || (echo 'node not found; Node.js 22+ must be installed' && exit 1)

build-sidecar-release: preflight_guard
    cargo build --release --manifest-path crates/sidecar/Cargo.toml --bin agy-orchestrator-sidecar
