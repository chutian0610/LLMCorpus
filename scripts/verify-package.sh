#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
artifact="${1:-$root/target/release}"
binary="$artifact/llmcorpus"
bundle="$artifact/frontend/dist"

echo "==> The artifact is complete"
test -x "$binary" || {
  echo "the release binary is missing" >&2
  exit 1
}
test -f "$bundle/index.html" || {
  echo "the frontend bundle is missing" >&2
  exit 1
}

echo "==> The daemon serves the bundle from disk"
state="$(mktemp -d)"
mkdir -p "$state/home"
HOME="$state/home" "$binary" >"$state/daemon.log" 2>&1 &
daemon=$!
trap 'kill "$daemon" 2>/dev/null || true; rm -rf "$state"' EXIT

body=""
for _ in $(seq 1 40); do
  if body="$(curl --silent --fail --max-time 2 http://127.0.0.1:7430/ 2>/dev/null)"; then
    break
  fi
  sleep 0.25
done

if [ -z "$body" ]; then
  echo "the daemon did not serve the frontend" >&2
  cat "$state/daemon.log" >&2
  exit 1
fi

case "$body" in
  *"<div id=\"root\">"*) ;;
  *)
    echo "the served page is not the application shell" >&2
    exit 1
    ;;
esac

echo "==> The daemon does not embed the bundle"
if strings "$binary" | grep -q '<div id="root"></div>'; then
  echo "the binary still carries an embedded bundle" >&2
  exit 1
fi

echo "The packaged artifact serves the frontend from disk"
