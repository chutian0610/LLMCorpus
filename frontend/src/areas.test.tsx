import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const areaCatalog = {
  areas: [
    {
      area_id: "area_01EXAMPLEULID0000000000",
      title: "Distributed Systems",
      aliases: ["Distribution"],
      status: "active",
      sensitivity: "local-only",
      inclusion_criteria: "Evidence about consensus or replication.",
      related_pages: [],
      candidate_lineage: [
        {
          candidate_area_id: "carea_01EXAMPLEULID0000000000",
          source_id: "src_01EXAMPLEULID0000000000",
          extraction_record_id: "extr_01EXAMPLEULID000000000",
          confidence: 0.8,
          promoted_at: "2026-12-17T00:00:00Z",
        },
      ],
      history: ["created: 2026-12-17T00:00:00Z"],
      file_path: "areas/area_01EXAMPLEULID0000000000.md",
      created_at: "2026-12-17T00:00:00Z",
      updated_at: "2026-12-17T00:00:00Z",
    },
  ],
  candidate_areas: [
    {
      candidate_area_id: "carea_01EXAMPLEULID0000000000",
      title: "Fault Recovery",
      aliases: ["Recovery"],
      confidence: 0.7,
      inclusion_criteria: "Evidence about recovery after failure.",
      lifecycle_status: "new",
      promoted_area_id: null,
      citations: [],
      source_id: "src_01EXAMPLEULID0000000000",
      extraction_record_id: "extr_01EXAMPLEULID000000000",
    },
  ],
  candidate_topics: [
    {
      candidate_topic_id: "ctopic_01EXAMPLEULID000000000",
      title: "consensus",
      confidence: 0.9,
      lifecycle_status: "new",
      citations: [],
      source_id: "src_01EXAMPLEULID0000000000",
      extraction_record_id: "extr_01EXAMPLEULID000000000",
    },
  ],
};

function envelope(data: unknown, status = 200) {
  return new Response(JSON.stringify({ data, error: null }), { status });
}

describe("governed areas", () => {
  it("separates confirmed Areas from model hints and submits an Area proposal", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url === "/api/v1/areas") return envelope(areaCatalog);
      if (url === "/api/v1/proposals" && init?.method === "POST") {
        const body = JSON.parse(String(init.body));
        expect(body.kind).toBe("candidate_area_promotion");
        expect(body.candidate_area_id).toBe("carea_01EXAMPLEULID0000000000");
        return envelope(
          {
            proposal_id: "proposal_01EXAMPLEULID00000000",
            title: "Promote candidate area",
            kind: "candidate_area_promotion",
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

    expect(await screen.findByText("Confirmed Area area_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("Candidate hint carea_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("Candidate hint ctopic_01EXAMPLEULID000000000")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Propose Area" }));
    expect(
      await screen.findByText("Area proposal proposal_01EXAMPLEULID00000000"),
    ).toBeVisible();
  });
});
