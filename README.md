# LLMCorpus

[![CI](https://github.com/chutian0610/LLMCorpus/actions/workflows/ci.yml/badge.svg)](https://github.com/chutian0610/LLMCorpus/actions/workflows/ci.yml)

LLMCorpus turns immutable evidence into auditable knowledge. See `spec/spec-design-llmcorpus-mvp.md`
for the product design, `GLOSSARY.md` for the domain vocabulary, and `docs/adr/` for the
architecture decisions.

## What it does

LLMCorpus is a local-first personal corpus system. You capture evidence as Markdown,
the local model proposes Candidate Assertions and Relationships from it, and you promote
those candidates into Wiki knowledge through reviewed Change Proposals. Search, the
knowledge graph, and a read-only Governed Query Agent then answer from that knowledge
with citations.

Markdown, YAML, manifests, and Git history are the authority. SQLite, FTS5, the graph,
and the query projections are derived caches that can be rebuilt from the authority at
any time.

## Quick start

```bash
# Build the release artifact (the executable plus the frontend bundle)
bash scripts/package.sh

# Start the daemon
./target/release/llmcorpus
```

Open `http://127.0.0.1:7430`. The setup page asks for the Knowledge Base path and the
local model endpoint, creates the Knowledge Base with its Git work tree, and hands the
token to the browser. After that the daemon serves the ordinary application, and a
restart resumes the same Knowledge Base.

Copy a Markdown clipping into `raw-inbox/`; the daemon ingests it, extracts candidates,
and waits for you to approve the resulting proposals.

For scripts, CI, and remote starts the command line still works:

```bash
git init /path/to/knowledge
llmcorpus init --path /path/to/knowledge --runtime-home /path/to/runtime
export LLMCORPUS_TOKEN="$(cat /path/to/runtime/api-token)"
llmcorpus daemon --path /path/to/knowledge
```

## Documentation

| Document | Purpose |
| --- | --- |
| `docs/usage.md` | End-to-end operating guide: capture, extract, review, promote, query, and maintain |
| `docs/release.md` | Installation, startup, recovery, safety boundaries, and operational limits |
| `spec/spec-design-llmcorpus-mvp.md` | Product specification and acceptance criteria |
| `GLOSSARY.md` | Domain vocabulary |
| `docs/adr/` | Architecture decision records |

## Development

For installation and operational guidance, see `docs/release.md`.

The CI gates run the same commands locally:

```bash
bash scripts/check.sh
```

That script runs the same steps as CI:

```bash
cargo fmt --all --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --workspace --locked
bash scripts/package.sh
bash scripts/verify-package.sh
```

The frontend bundle is a build output. `scripts/package.sh` builds it and assembles it next to the
release executable, and the daemon serves it from disk. `frontend/dist` is not tracked, and CI
fails when it is.
