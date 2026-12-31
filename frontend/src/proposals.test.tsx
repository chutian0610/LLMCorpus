import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const proposal = {
  proposal_id: "proposal_01EXAMPLEULID0000000000",
  title: "Promote candidate assertion cad_01EXAMPLEULID0000000000",
  kind: "candidate_assertion_promotion",
  status: "proposed",
  created_from: "extraction",
  candidate_id: "cad_01EXAMPLEULID0000000000",
  source_id: "src_01EXAMPLEULID0000000000",
  extraction_id: "ext_01EXAMPLEULID000000000000",
  target: {
    object_id: "page_01EXAMPLEULID0000000000",
    object_title: "Example Evidence",
    object_type: "wiki_page",
    file_path: "wiki/page_01EXAMPLEULID0000000000.md",
    new_object: true,
    assertion_id: "as_01EXAMPLEULID0000000000",
  },
  affected_ids: [
    "page_01EXAMPLEULID0000000000",
    "as_01EXAMPLEULID0000000000",
  ],
  evidence_chunk_ids: ["chunk_01EXAMPLEULID0000000000"],
  sensitivity: "local-only",
  validation_hash:
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  validation_result: "passed",
  validation_errors: [],
  validation: "- result: passed",
  application: null,
  application_commit: null,
  reason: "Promote this candidate assertion into canonical knowledge.",
  evidence: "- `chunk_01EXAMPLEULID0000000000` in chunk set `chunkset_01`",
  before: "### page_01EXAMPLEULID0000000000\n\n(absent)",
  after: "### page_01EXAMPLEULID0000000000\n\n## Assertions",
  created_at: "2026-12-15T00:00:00Z",
};

function envelope(data: unknown) {
  return new Response(JSON.stringify({ data, error: null }), { status: 200 });
}

function renderApp() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <App />
    </QueryClientProvider>,
  );
}

describe("proposal review", () => {
  it("shows the proposal lineage and applies a proposal from the review surface", async () => {
    const proposalsResponse = envelope([proposal]);
    const statusResponse = envelope({
      schema_version: 4,
      daemon_id: "default",
      index_ready: true,
    });
    const appliedResponse = envelope({
      proposal_id: proposal.proposal_id,
      result: "applied",
      status: "applied",
      commit:
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      assertion_id: "as_01EXAMPLEULID0000000000",
      object_id: "page_01EXAMPLEULID0000000000",
      candidate_id: "cad_01EXAMPLEULID0000000000",
      validation_hash: proposal.validation_hash,
      errors: [],
      message: "applied",
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url.includes("/approve")) return appliedResponse;
      if (url.startsWith("/api/v1/proposals")) return proposalsResponse;
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));

    expect(await screen.findByText("Proposals")).toBeVisible();
    expect(screen.getByText("proposal_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("Status proposed")).toBeVisible();
    expect(
      screen.getByText("Kind candidate_assertion_promotion"),
    ).toBeVisible();
    expect(
      screen.getByText(
        "Promote this candidate assertion into canonical knowledge.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(
        "- `chunk_01EXAMPLEULID0000000000` in chunk set `chunkset_01`",
      ),
    ).toBeVisible();
    expect(screen.getByText("Validation passed")).toBeVisible();
    expect(
      screen.getByText(
        "Affected page_01EXAMPLEULID0000000000, as_01EXAMPLEULID0000000000",
      ),
    ).toBeVisible();
    expect(screen.getByText("Result pending")).toBeVisible();

    await userEvent.click(
      screen.getByRole("button", { name: "Approve proposal" }),
    );
    expect(
      fetchMock.mock.calls.some((call) =>
        String(call[0]).includes(
          "/api/v1/proposals/proposal_01EXAMPLEULID0000000000/approve",
        ),
      ),
    ).toBe(true);
  });

  it("filters proposals by status and kind", async () => {
    const proposalsResponse = envelope([proposal]);
    const statusResponse = envelope({
      schema_version: 4,
      daemon_id: "default",
      index_ready: true,
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.startsWith("/api/v1/proposals")) return proposalsResponse;
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    await screen.findByText("Proposals");

    await userEvent.selectOptions(
      screen.getByLabelText("Proposal status"),
      "proposed",
    );
    await userEvent.selectOptions(
      screen.getByLabelText("Proposal kind"),
      "candidate_assertion_promotion",
    );
    expect(
      fetchMock.mock.calls.some((call) =>
        String(call[0]).includes(
          "status=proposed&kind=candidate_assertion_promotion",
        ),
      ),
    ).toBe(true);
  });
});
