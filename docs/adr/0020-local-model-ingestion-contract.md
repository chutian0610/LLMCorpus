# Use deterministic ingestion preparation and a constrained local model contract

For an Obsidian Markdown clipping, the captured blob is registered as both Original Raw and Readable Raw rather than copied twice; PDF and other binary formats later require an explicit Readable Raw conversion. MVP chunking is deterministic and structure-aware, using Markdown headings, lists, tables, block quotes, and long-paragraph boundaries. The model does not perform chunking.

The local OpenAI-compatible model only proposes Source summaries, key points, Candidate Assertions, Candidate Areas or Topics, and suspected relationships. It never generates Stable IDs, writes Wiki Pages, or mutates existing Assertions. Candidate Assertions are stored on the Source Page under `Candidate Assertions`; only a Change Proposal can move one into a Wiki Page.

Model calls receive only the current Readable Raw Chunks plus task schema instructions, not unrelated corpus context. The model must return structured JSON. The server validates the schema, cited spans, language, Source reference, and candidate state before rendering Markdown. Invalid output retries within the normal bounded retry policy and then enters dead-letter state with an error summary and prompt/response metadata.
