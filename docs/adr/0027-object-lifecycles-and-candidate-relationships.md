# Share lifecycle vocabulary and promote Candidate Relationships explicitly

Durable Wiki Pages, Sources, Relationships, and Areas share a common lifecycle vocabulary: `active`, `disputed`, `deprecated`, and `retired`. These states describe current semantic standing, not deletion. Wiki Pages may also be `draft`; Areas may remain `candidate` until human confirmation. Assertions keep their more specific lifecycle: `candidate`, `hypothesis`, `active`, `disputed`, and `deprecated`. All non-initial lifecycle changes require a Change Proposal.

The local model may discover suspected semantic edges, but it cannot create Relationship Records directly. Each suspected edge is stored on the Source Page as a Candidate Relationship with a `crel_` Stable ID, `from_page_id`, `to_page_id`, controlled relation type, evidence, confidence, Extraction Record id, and lifecycle status. The names `from_page_id` and `to_page_id` describe graph direction and deliberately avoid collision with the evidence concept Source Page.

After review, approval creates a separate Relationship Record with a `rel_` Stable ID and preserves the original `candidate_relationship_id`. Candidate Relationships move through `new`, `validated`, `proposed`, `accepted`, and `rejected`; suspected duplicates or conflicts must be resolved before promotion.
