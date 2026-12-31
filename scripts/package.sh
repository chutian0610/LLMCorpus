#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
output="${1:-$root/target/release}"

case "$output" in
  "" | "/" | "/home" | "/usr" | "/etc" | "/var" | "/tmp")
    echo "refusing to assemble the artifact in '$output'" >&2
    exit 1
    ;;
esac

echo "==> Frontend dependencies"
if [ ! -d "$root/frontend/node_modules" ]; then
  npm ci --prefix "$root/frontend"
fi

echo "==> Frontend build"
npm run build --prefix "$root/frontend"

echo "==> Rust release build"
cargo build --release --workspace --locked --manifest-path "$root/Cargo.toml"

echo "==> Assemble the release artifact"
rm -rf "$output/frontend"
mkdir -p "$output/frontend"
cp -R "$root/frontend/dist" "$output/frontend/dist"

echo "==> Verify the bundled frontend"
index="$output/frontend/dist/index.html"
if [ ! -f "$index" ]; then
  echo "the assembled bundle has no index.html" >&2
  exit 1
fi
missing=0
while IFS= read -r reference; do
  case "$reference" in
    http://* | https://* | data:* | "#"*)
      continue
      ;;
  esac
  if [ ! -f "$output/frontend/dist/${reference#/}" ]; then
    echo "the assembled bundle is missing $reference" >&2
    missing=1
  fi
done < <(grep -o -E '(src|href)="[^"]+"' "$index" | sed -E 's/^(src|href)="//; s/"$//')
if [ "$missing" -ne 0 ]; then
  exit 1
fi

echo "==> Release artifact"
echo "  binary  $output/llmcorpus"
echo "  bundle  $output/frontend/dist"
