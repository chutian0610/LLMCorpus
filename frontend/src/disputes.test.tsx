import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const dispute = {
  dispute_id: "disp_01EXAMPLEULID0000000000",
  title: "Conflicting consensus claims",
  status: "open",
  sensitivity: "local-only",
  side_a: {
    assertion_id: "as_01EXAMPLEULID0000000000",
    page_id: "page_01EXAMPLEULID0000000000",
    label: "First claim",
    text: "Raft uses one leader.",
    status: "disputed",
    citations: [],
  },
  side_b: {
    assertion_id: "as_01EXAMPLEULID0000000001",
    page_id: "page_01EXAMPLEULID0000000000",
    label: "Second claim",
    text: "Raft uses two leaders.",
    status: "disputed",
    citations: [],
  },
  resolution: null,
  selected_assertion_id: null,
  conflict: "- side A: first\n- side B: second",
  evidence: "- evidence",
  temporal_scope: "2025 through 2026",
  resolution_note: "",
  history: ["created: 2026-12-21T00:00:00Z"],
  file_path: "disputes/disp_01EXAMPLEULID0000000000.md",
  created_at: "2026-12-21T00:00:00Z",
  updated_at: "2026-12-21T00:00:00Z",
};

function envelope(data: unknown, status = 200) {
  return new Response(JSON.stringify({ data, error: null }), { status });
}

describe("governed disputes", () => {
  it("lists dispute sides and drafts creation and resolution proposals", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url === "/api/v1/disputes") return envelope([dispute]);
      if (url === "/api/v1/proposals" && init?.method === "POST") {
        const body = JSON.parse(String(init.body));
        expect(["dispute_creation", "dispute_resolution"]).toContain(body.kind);
        return envelope(
          {
            proposal_id: "proposal_01EXAMPLEULID00000000",
            title: "Governed dispute proposal",
            kind: body.kind,
            status: "proposed",
          },
          201,
        );
      }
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

    expect(
      await screen.findByText("disp_01EXAMPLEULID0000000000"),
    ).toBeVisible();
    expect(screen.getByText("Raft uses one leader.")).toBeVisible();
    expect(screen.getByText("Raft uses two leaders.")).toBeVisible();
    expect(screen.getAllByText("Lifecycle disputed")).toHaveLength(2);

    await userEvent.type(screen.getByLabelText("Dispute title"), "Conflicting claims");
    await userEvent.type(
      screen.getByLabelText("Side A assertion id"),
      "as_01EXAMPLEULID0000000000",
    );
    await userEvent.type(
      screen.getByLabelText("Side B assertion id"),
      "as_01EXAMPLEULID0000000001",
    );
    await userEvent.type(screen.getByLabelText("Temporal scope"), "2025 through 2026");
    await userEvent.type(
      screen.getByLabelText("Citation chunk set"),
      "chunkset_01EXAMPLEULID000000000",
    );
    await userEvent.type(
      screen.getByLabelText("Citation chunk"),
      "chunk_01EXAMPLEULID0000000000",
    );
    await userEvent.type(
      screen.getByLabelText("Citation SHA-256"),
      "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );
    await userEvent.click(screen.getByRole("button", { name: "Propose dispute" }));

    const creationCall = fetchMock.mock.calls.find(([input, init]) =>
      String(input) === "/api/v1/proposals" && init?.method === "POST",
    );
    const creationBody = JSON.parse(String(creationCall?.[1]?.body));
    expect(creationBody.kind).toBe("dispute_creation");
    expect(creationBody.dispute_creation.side_a_assertion_id).toBe(
      "as_01EXAMPLEULID0000000000",
    );
    expect(creationBody.dispute_creation.temporal_scope).toBe("2025 through 2026");
    expect(creationBody.dispute_creation.citations[0].chunk_id).toBe(
      "chunk_01EXAMPLEULID0000000000",
    );

    await userEvent.click(
      screen.getByRole("button", { name: "Resolve this dispute" }),
    );
    await userEvent.selectOptions(
      screen.getByLabelText("Resolution"),
      "for",
    );
    await userEvent.click(screen.getByRole("button", { name: "Propose resolution" }));

    const resolutionCall = fetchMock.mock.calls.filter(([input, init]) =>
      String(input) === "/api/v1/proposals" && init?.method === "POST",
    )[1];
    const resolutionBody = JSON.parse(String(resolutionCall?.[1]?.body));
    expect(resolutionBody.kind).toBe("dispute_resolution");
    expect(resolutionBody.dispute_resolution.outcome).toBe("for");
    expect(resolutionBody.dispute_resolution.selected_assertion_id).toBe(
      "as_01EXAMPLEULID0000000000",
    );
    expect(resolutionBody.dispute_resolution.target_status).toBe("resolved");
  });
});
