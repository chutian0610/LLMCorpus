import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const graph = {
  root: "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
  depth: 1,
  node_limit: 300,
  capped: false,
  nodes: [
    {
      object_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
      object_type: "wiki_page",
      title: "Example Evidence",
      status: "active",
      sensitivity: "local-only",
      depth: 0,
    },
    {
      object_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FB",
      object_type: "wiki_page",
      title: "Related Topic",
      status: "active",
      sensitivity: "local-only",
      depth: 1,
    },
  ],
  edges: [
    {
      relationship_id: "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
      from_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
      to_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FB",
      relationship_type: "supports",
      status: "active",
      evidence_chunk_ids: ["chunk_01ARZ3NDEKTSV4RRFFQ69G5FAV"],
      depth: 1,
    },
  ],
  navigation_links: [],
  diagnostics: [],
};

const candidateRelationship = {
  candidate_relationship_id: "crel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
  from_object_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
  to_object_id: "page_01ARZ3NDEKTSV4RRFFQ69G5FB",
  from_page_title: "Example Evidence",
  to_page_title: "Related Topic",
  relation_type: "supports",
  confidence: 0.7,
  citations: [],
  extraction_record_id: "ext_01ARZ3NDEKTSV4RRFFQ69G5FAV",
  lifecycle_status: "new",
  promoted_relationship_id: null,
  source_id: "src_01ARZ3NDEKTSV4RRFFQ69G5FAV",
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

describe("governed knowledge graph", () => {
  it("renders the bounded graph of a selected page", async () => {
    const statusResponse = envelope({
      schema_version: 6,
      daemon_id: "default",
      index_ready: true,
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL, _init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url.startsWith("/api/v1/graph")) return envelope(graph);
      if (url.startsWith("/api/v1/candidate-relationships")) {
        return envelope([candidateRelationship]);
      }
      if (url.startsWith("/api/v1/proposals")) return envelope([]);
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      if (url.startsWith("/api/v1/quarantine")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));

    await userEvent.type(
      screen.getByLabelText("Root page id"),
      "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
    );
    await userEvent.click(screen.getByRole("button", { name: "Load graph" }));

    expect(await screen.findByText("Nodes 2")).toBeVisible();
    expect(screen.getByText("Edges 1")).toBeVisible();
    expect(
      screen.getByText(
        "page_01ARZ3NDEKTSV4RRFFQ69G5FAV -> page_01ARZ3NDEKTSV4RRFFQ69G5FB (supports, active)",
      ),
    ).toBeVisible();
    expect(screen.getByText("Capped no")).toBeVisible();
    expect(
      screen.getByLabelText("The governed knowledge graph"),
    ).toBeVisible();
  });

  it("lists the candidate relationships and promotes one from the review surface", async () => {
    const statusResponse = envelope({
      schema_version: 6,
      daemon_id: "default",
      index_ready: true,
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL, _init?: RequestInit) => {
      const url = String(input);
      if (url.startsWith("/api/v1/candidate-relationships")) {
        return envelope([candidateRelationship]);
      }
      if (url.startsWith("/api/v1/proposals")) return envelope([]);
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      if (url.startsWith("/api/v1/quarantine")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    renderApp();
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));

    expect(
      await screen.findByText("crel_01ARZ3NDEKTSV4RRFFQ69G5FAV"),
    ).toBeVisible();
    expect(screen.getByText("Type supports")).toBeVisible();
    expect(screen.getByText("Status new")).toBeVisible();
    expect(screen.getByText("Source src_01ARZ3NDEKTSV4RRFFQ69G5FAV")).toBeVisible();

    await userEvent.click(
      screen.getByRole("button", { name: "Promote relationship" }),
    );
    const call = fetchMock.mock.calls.find((entry) =>
      String(entry[0]).startsWith("/api/v1/proposals") &&
      String(entry[1]?.body ?? "").includes(
        "candidate_relationship_promotion",
      ),
    );
    expect(call).toBeDefined();
    expect(JSON.parse(String(call![1]?.body ?? ""))).toEqual({
      kind: "candidate_relationship_promotion",
      candidate_relationship_id: "crel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
      reason: "Promote this candidate relationship into the governed graph.",
    });
  });
});
