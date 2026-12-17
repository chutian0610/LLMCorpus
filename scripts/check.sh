#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> Frontend dependencies"
npm ci --prefix frontend

echo "==> Frontend typecheck"
npm run typecheck --prefix frontend

echo "==> Frontend tests"
npm test --prefix frontend

echo "==> Frontend build"
npm run build --prefix frontend

if [ -n "$(git status --porcelain -- frontend/dist)" ]; then
    echo "frontend/dist is out of date; run 'npm run build' in frontend and commit the result" >&2
    git status --porcelain -- frontend/dist >&2
    exit 1
fi

echo "==> Rust format"
cargo fmt --all --check

echo "==> Rust lint"
cargo clippy --all-targets --locked -- -D warnings

echo "==> Rust tests"
cargo test --workspace --locked

echo "==> Rust release build"
cargo build --release --workspace --locked
