# LLMCorpus

[![CI](https://github.com/chutian0610/LLMCorpus/actions/workflows/ci.yml/badge.svg)](https://github.com/chutian0610/LLMCorpus/actions/workflows/ci.yml)

LLMCorpus turns immutable evidence into auditable knowledge. See `spec/spec-design-llmcorpus-mvp.md`
for the product design, `GLOSSARY.md` for the domain vocabulary, and `docs/adr/` for the
architecture decisions.

## Development

For installation and operational guidance, see `docs/release.md`.

The CI gates run the same commands locally:

```bash
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --workspace --locked

cd frontend
npm ci
npm run typecheck
npm test
npm run build
```

The daemon embeds `frontend/dist`, so build the frontend before the Rust binary and commit the
generated assets. CI fails when the committed assets do not match a fresh build.
