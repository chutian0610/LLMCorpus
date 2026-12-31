#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> Frontend dependencies"
npm ci --prefix frontend

echo "==> Frontend typecheck"
npm run typecheck --prefix frontend

echo "==> Frontend tests"
npm test --prefix frontend

echo "==> The frontend bundle is not tracked"
if git ls-files --error-unmatch frontend/dist > /dev/null 2>&1; then
    echo "frontend/dist must not be tracked; the daemon serves the bundle from disk" >&2
    git ls-files frontend/dist >&2
    exit 1
fi

echo "==> Rust format"
cargo fmt --all --check

echo "==> Rust lint"
cargo clippy --all-targets --locked -- -D warnings

echo "==> Rust tests"
cargo test --workspace --locked

echo "==> Release artifact"
bash scripts/package.sh

echo "==> Packaged artifact"
bash scripts/verify-package.sh
