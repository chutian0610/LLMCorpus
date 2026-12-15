# Retry ingestion with bounded backoff and a dead-letter state

Ingestion failures retry with bounded exponential backoff and preserve the Raw id, attempt count, stage, error, and timestamps. After the retry budget is exhausted, the task enters dead-letter state for human diagnosis. All tasks are keyed by Raw id and stage, so retrying cannot create duplicate Sources, Assertion candidates, or Chunk Manifests.
