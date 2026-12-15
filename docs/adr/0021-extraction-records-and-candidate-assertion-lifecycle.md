# Record model extractions and govern Candidate Assertions separately

Every successful model extraction has a Git-synced Extraction Record under `extractions/<source_id>/<extraction_id>.yaml`. It records the model, prompt template id and hash, schema version, input Chunk hashes, normalized output hash, token usage, latency, and state. Complete prompt and response text stay in local runtime storage; Git preserves enough metadata to audit which inputs and output artifact produced the Source Page.

Candidate Assertions receive `cad_` Stable IDs at extraction time and remain on the Source Page. Human approval creates a separate `as_` Assertion id in a Wiki Page while preserving the original `candidate_id`; a Candidate Assertion is not renamed into an Assertion. Its status moves through `new`, `validated`, `proposed`, `accepted`, `rejected`, or `suspected_duplicate`.
