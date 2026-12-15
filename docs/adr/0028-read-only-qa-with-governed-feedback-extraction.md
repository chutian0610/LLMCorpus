# Keep Q&A read-only and turn user feedback into governed candidates

Multi-turn question answering uses a bounded Query Session and a Retrieval Bundle assembled from the current lifecycle and sensitivity filters. Answers must cite retrieved Assertions or Chunks, and citation validation confirms that referenced evidence exists in the bundle. The answering phase does not mutate Wiki Pages, Assertions, Relationships, Proposals, or derived indexes.

When the user submits correction, contradiction, new claim, new-page, merge/split, or scope feedback, the system first persists an immutable Interaction Raw containing the bounded session context, answer references, and feedback text. Feedback Extraction then runs asynchronously and may only create Candidate Assertions, Candidate Relationships, new-page candidates, consolidation candidates, or scope warnings. User-provided claims default to hypothesis or candidate status; they do not become active without human confirmation and successful citation validation.

Derived Clusters, search, and model output may suggest new Wiki Pages, but page creation occurs only through a Change Proposal. Thus Q&A can reveal knowledge gaps and corrections, while all authority-changing writes remain explicit, reviewable, and traceable.
