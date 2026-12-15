# Use typed ULIDs for stable knowledge object identities

The system must support offline ingestion, future concurrent devices, and permanent citations. We decided to generate typed ULIDs for Raw, Source, Readable Raw, Chunk, Assertion, Change Proposal, and other durable knowledge objects. The type prefix aids debugging; the ULID provides globally unique, time-sortable identity without a central counter. IDs are never reused or renumbered.
