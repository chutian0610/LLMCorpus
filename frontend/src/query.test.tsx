import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const queryRun = {
  run_id: "query_01EXAMPLEULID0000000000",
  grant_id: "grant_01EXAMPLEULID0000000000",
  state: "answered",
  answer_markdown: "Leader election was introduced.",
  insufficient_evidence: false,
  citations: [
    {
      citation_id: 1,
      assertion_id: "as_01EXAMPLEULID0000000000",
      chunk_id: "chunk_01EXAMPLEULID0000000000",
      chunk_set_id: "chunkset_01EXAMPLEULID000000000",
      chunk_sha256:
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      source_id: "src_01EXAMPLEULID0000000000",
      original_raw_id: "raw_01EXAMPLEULID0000000000",
    },
  ],
  evidence_bundle_sha256: "sha256:bundle",
  attempted_retrieval: { object_ids: [], session_id: null },
  token_usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
  error: null,
  created_at: "2026-12-15T00:00:00.000Z",
  completed_at: "2026-12-15T00:00:01.000Z",
  tool_invocations: [
    {
      invocation_id: "qti_01EXAMPLEULID0000000000",
      run_id: "query_01EXAMPLEULID0000000000",
      sequence_number: 0,
      tool_name: "search",
      grant_id: "grant_01EXAMPLEULID0000000000",
      capability: "full_text_search",
      authorization_mode: "internal_read_only",
      state: "success",
      argument_summary: "Raft",
      result_sha256: "sha256:result",
      result_size_bytes: 128,
      duration_ms: 3,
      error: null,
    },
  ],
};

const chunkView = {
  chunk_id: "chunk_01EXAMPLEULID0000000000",
  chunk_set_id: "chunkset_01EXAMPLEULID000000000",
  ordinal: 0,
  heading_path: [],
  content_sha256:
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  text: "Leaders are elected after the change.",
  lineage: {
    chunk_id: "chunk_01EXAMPLEULID0000000000",
    readable_raw: null,
    original_raw: {
      raw_id: "raw_01EXAMPLEULID0000000000",
      original_filename: "raft.md",
      manifest_path: "raw/raft.yaml",
    },
  },
};

const feedbackConfirmation = {
  interaction: {
    interaction_id: "ixraw_01EXAMPLEULID0000000000",
    run_id: "query_01EXAMPLEULID0000000000",
    feedback_action: "new_claim",
    feedback_text: "Add the missing claim.",
    content_sha256: "sha256:interaction",
  },
  extraction: {
    feedback_extraction_id: "fext_01EXAMPLEULID0000000000",
    state: "completed",
    candidate_id: "cad_01EXAMPLEULID0000000000",
    proposal_id: "proposal_01EXAMPLEULID00000000",
    scope_warning: null,
  },
  proposal: {
    proposal_id: "proposal_01EXAMPLEULID00000000",
    status: "proposed",
    target: {
      object_id: "page_01EXAMPLEULID0000000000",
      object_title: "Raft Page",
      object_type: "wiki_page",
      file_path: null,
      new_object: false,
      candidate_status_before: "new",
      assertion_id: null,
    },
  },
};

function envelope(data: unknown, status = 200) {
  return new Response(JSON.stringify({ data, error: null }), { status });
}

describe("governed query", () => {
  it("shows the answer state, citation lineage, audits, and token usage", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url === "/api/v1/query") return envelope(queryRun, 201);
      if (url.endsWith("/feedback")) return envelope(feedbackConfirmation, 201);
      if (url.startsWith("/api/v1/chunks/")) return envelope(chunkView);
      if (url.includes("?")) return envelope([]);
      return envelope([]);
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <QueryClientProvider client={new QueryClient()}>
        <App />
      </QueryClientProvider>,
    );
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    await userEvent.type(screen.getByLabelText("Ask governed knowledge"), "Raft");
    await userEvent.click(screen.getByRole("button", { name: "Ask" }));

    expect(await screen.findByText("Answer")).toBeVisible();
    expect(screen.getByText("Leader election was introduced.")).toBeVisible();
    expect(screen.getByText("State answered")).toBeVisible();
    expect(screen.getByText("Insufficient evidence no")).toBeVisible();
    expect(screen.getByText("Lineage: raw_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("#1 search")).toBeVisible();
    expect(screen.getByText("full_text_search (internal_read_only)")).toBeVisible();
    expect(screen.getByText("10 input / 5 output / 15 total")).toBeVisible();

    await userEvent.type(
      screen.getByLabelText("Feedback"),
      "Add the missing claim.",
    );
    await userEvent.click(screen.getByRole("button", { name: "Confirm feedback" }));

    expect(await screen.findByText("Interaction captured")).toBeVisible();
    expect(screen.getByText("Candidate cad_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("Candidate status new")).toBeVisible();
    expect(
      screen.getByText("Proposal proposal_01EXAMPLEULID00000000"),
    ).toBeVisible();

    await userEvent.click(
      screen.getByRole("button", { name: "Open chunk chunk_01EXAMPLEULID0000000000" }),
    );
    expect(
      await screen.findByText("Original Raw raw_01EXAMPLEULID0000000000"),
    ).toBeVisible();
  });
});
