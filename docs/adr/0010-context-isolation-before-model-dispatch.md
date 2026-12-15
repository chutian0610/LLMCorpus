# Filter sensitivity before assembling model context

Retrieval may index all locally permitted sensitivity levels, but model-context assembly enforces routing before dispatch. Local on-device models may receive `local-only`, `private`, and `public` content; private local services may receive `private` and `public` content; cloud models receive only `public` content. Deterministic interception rules also reject configured secret, token, credential, and private-path patterns before any cloud call.
