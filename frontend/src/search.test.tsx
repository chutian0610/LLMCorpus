import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

const searchResults = {
  query: "Raft",
  mode: "grouped",
  total: 1,
  returned: 1,
  groups: [
    {
      group_id: "page_01EXAMPLEULID0000000000",
      page_id: "page_01EXAMPLEULID0000000000",
      title: "Raft Page",
      lifecycle_status: "active",
      sensitivity: "local-only",
      hits: [
        {
          object_id: "as_01EXAMPLEULID0000000000",
          object_type: "assertion",
          assertion_id: "as_01EXAMPLEULID0000000000",
          title: "Raft assertion",
          snippet: "Raft uses leader election for consensus.",
          score: -1.25,
          lifecycle_status: "active",
          sensitivity: "local-only",
          source_id: "src_01EXAMPLEULID0000000000",
          evidence_chunk_ids: ["chunk_01EXAMPLEULID0000000000"],
        },
      ],
    },
  ],
};

const assertionView = {
  assertion_id: "as_01EXAMPLEULID0000000000",
  page_id: "page_01EXAMPLEULID0000000000",
  label: "Raft assertion",
  text: "Raft uses leader election for consensus.",
  status: "active",
  sensitivity: "local-only",
  citations: [
    {
      chunk_id: "chunk_01EXAMPLEULID0000000000",
      chunk_set_id: "chunkset_01EXAMPLEULID000000000",
      content_sha256:
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      resolves: true,
    },
  ],
  lineage: [
    {
      chunk_id: "chunk_01EXAMPLEULID0000000000",
      chunk_set_id: "chunkset_01EXAMPLEULID000000000",
      content_sha256:
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      readable_raw: {
        raw_id: "raw_01EXAMPLEULID0000000000",
        original_filename: "raft.md",
        manifest_path: "raw/raw_01EXAMPLEULID0000000000.yaml",
      },
      original_raw: {
        raw_id: "raw_01EXAMPLEULID0000000000",
        original_filename: "raft.md",
        manifest_path: "raw/raw_01EXAMPLEULID0000000000.yaml",
      },
    },
  ],
};

function envelope(data: unknown) {
  return new Response(JSON.stringify({ data, error: null }), { status: 200 });
}

describe("search and reading", () => {
  it("searches, groups the hits, and opens the citation lineage", async () => {
    const statusResponse = envelope({
      schema_version: 5,
      daemon_id: "default",
      index_ready: true,
    });
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url.startsWith("/api/v1/search")) return envelope(searchResults);
      if (url.startsWith("/api/v1/assertions/"))
        return envelope(assertionView);
      if (url.startsWith("/api/v1/pages/")) return envelope(null);
      if (url.startsWith("/api/v1/proposals")) return envelope([]);
      if (url.endsWith("/api/v1/assertions")) return envelope([]);
      if (url.endsWith("/api/v1/sources")) return envelope([]);
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <QueryClientProvider client={new QueryClient()}>
        <App />
      </QueryClientProvider>,
    );
    await userEvent.type(await screen.findByLabelText("Bearer token"), "local-secret");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    await userEvent.type(screen.getByLabelText("Search knowledge"), "Raft");
    await userEvent.click(screen.getByRole("button", { name: "Search" }));

    expect(await screen.findByText("Raft Page")).toBeVisible();
    expect(screen.getByText("1 hits in 1 groups")).toBeVisible();
    expect(
      screen.getByText("Raft uses leader election for consensus."),
    ).toBeVisible();
    expect(screen.getByText("Score -1.250")).toBeVisible();
    expect(
      screen.getByText("Evidence chunk_01EXAMPLEULID0000000000"),
    ).toBeVisible();

    await userEvent.click(
      screen.getByRole("button", { name: "Open assertion" }),
    );
    expect(await screen.findByText("Citation anchors")).toBeVisible();
    expect(
      screen.getByText(
        "chunk_01EXAMPLEULID0000000000 chunkset_01EXAMPLEULID000000000 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      ),
    ).toBeVisible();
    expect(
      screen.getByText("Original Raw raw_01EXAMPLEULID0000000000"),
    ).toBeVisible();
    expect(
      screen.getByText("Manifest raw/raw_01EXAMPLEULID0000000000.yaml"),
    ).toBeVisible();
  });
});
