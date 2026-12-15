# Govern Assertion lifecycle, disputes, and relationship vocabulary

Assertions move through `candidate`, `hypothesis`, `active`, `disputed`, and `deprecated` states without changing their Stable IDs. A conflict creates a standalone Dispute Page at `disputes/<dispute_id>.md`; it references conflicting Assertions, supporting Source and Chunk evidence, temporal scope, and resolution state. Conflicting Assertions are marked `disputed`, while their history remains intact.

The relationship vocabulary is controlled: `supports`, `refines`, `supersedes`, `contradicts`, `depends_on`, and `related_to`. Models must use only these types. Adding, renaming, or redefining a relationship requires a human-approved Change Proposal.
