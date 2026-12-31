import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

describe("system status", () => {
  it("loads authenticated status after the user connects", async () => {
    const statusResponse = new Response(
      JSON.stringify({
        data: { schema_version: 1, daemon_id: "default", index_ready: true },
        error: null,
      }),
      { status: 200 },
    );
    const rawsResponse = new Response(
      JSON.stringify({
        data: [
          {
            raw_id: "raw_01EXAMPLEULID0000000000",
            original_filename: "example.md",
            upload_state: "uploaded",
            lifecycle: "active",
            deduplication_state: "canonical",
            content_sha256:
              "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          },
        ],
        error: null,
      }),
      { status: 200 },
    );
    const tasksResponse = new Response(
      JSON.stringify({
        data: [
          {
            task_key: "original_raw:aaa...",
            related_raw_id: "raw_01EXAMPLEULID0000000000",
            state: "completed",
            attempt_count: 1,
          },
        ],
        error: null,
      }),
      { status: 200 },
    );
    const chunksResponse = new Response(
      JSON.stringify({
        data: [
          {
            chunk_id: "chunk_01EXAMPLEULID0000000000",
            chunk_set_id: "chunkset_01EXAMPLEULID000000000",
            original_raw_id: "raw_01EXAMPLEULID0000000000",
            readable_raw_id: "raw_01EXAMPLEULID0000000000",
            ordinal: 1,
            heading_path: ["Example"],
            byte_start: 0,
            byte_end: 31,
            content_sha256:
              "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            text: "First evidence paragraph.",
          },
        ],
        error: null,
      }),
      { status: 200 },
    );
    const sourcesResponse = new Response(
      JSON.stringify({
        data: [
          {
            source_id: "src_01EXAMPLEULID0000000000",
            original_raw_id: "raw_01EXAMPLEULID0000000000",
            readable_raw_id: "raw_01EXAMPLEULID0000000000",
            chunk_set_id: "chunkset_01EXAMPLEULID000000000",
            title: "Example Evidence",
            lifecycle_status: "active",
            extraction_status: "completed",
            extraction_record_id: "ext_01EXAMPLEULID000000000000",
            summary: "Governed source summary.",
            key_points: ["A stable key point."],
            structure: "One heading and paragraph.",
            candidate_assertions: [
              {
                candidate_id: "cad_01EXAMPLEULID000000000000",
                text: "The example contains evidence.",
                confidence: 0.9,
                classification: "claim",
                citations: [
                  {
                    chunk_set_id: "chunkset_01EXAMPLEULID000000000",
                    chunk_id: "chunk_01EXAMPLEULID0000000000",
                    content_sha256:
                      "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                  },
                ],
                extraction_record_id: "ext_01EXAMPLEULID000000000000",
                lifecycle_status: "new",
              },
            ],
            candidate_relationships: [
              {
                candidate_relationship_id: "crel_01EXAMPLEULID0000000000",
                from_page_id: null,
                to_page_id: "page_01EXAMPLEULID00000000",
                from_page_title: "Example Evidence",
                to_page_title: "Related Topic",
                relation_type: "related",
                confidence: 0.6,
                citations: [],
                extraction_record_id: "ext_01EXAMPLEULID000000000000",
                lifecycle_status: "new",
              },
            ],
            candidate_classifications: ["technical-reference"],
          },
        ],
        error: null,
      }),
      { status: 200 },
    );
    const extractionRecordsResponse = new Response(
      JSON.stringify({
        data: [
          {
            extraction_id: "ext_01EXAMPLEULID000000000000",
            source_id: "src_01EXAMPLEULID0000000000",
            raw_id: "raw_01EXAMPLEULID0000000000",
            chunk_set_id: "chunkset_01EXAMPLEULID000000000",
            model: "local-model",
            prompt_template_id: "source-extraction-v3",
            prompt_template_sha256:
              "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            input_chunks: [],
            output_sha256:
              "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            attempt_count: 1,
            state: "completed",
          },
        ],
        error: null,
      }),
      { status: 200 },
    );
    const proposalsResponse = new Response(
      JSON.stringify({ data: [], error: null }),
      { status: 200 },
    );
    const assertionsResponse = new Response(
      JSON.stringify({ data: [], error: null }),
      { status: 200 },
    );
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status"))
        return new Response(JSON.stringify({ data: null, error: null }), {
          status: 401,
        });
      if (url.endsWith("/api/v1/raws")) return rawsResponse;
      if (url.endsWith("/api/v1/tasks")) return tasksResponse;
      if (url.endsWith("/api/v1/chunks")) return chunksResponse;
      if (url.endsWith("/api/v1/sources")) return sourcesResponse;
      if (url.endsWith("/api/v1/extraction-records"))
        return extractionRecordsResponse;
      if (url.startsWith("/api/v1/proposals")) return proposalsResponse;
      if (url.endsWith("/api/v1/assertions")) return assertionsResponse;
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

    expect(fetchMock).toHaveBeenCalledWith(
      "/api/v1/status",
      expect.objectContaining({
        headers: expect.objectContaining({ Authorization: "Bearer local-secret" }),
      }),
    );
    expect(await screen.findByText("Schema 1")).toBeVisible();
    expect(screen.getByText("Daemon default")).toBeVisible();
    expect(screen.getByText("Index ready")).toBeVisible();
    expect(await screen.findByText("Raw evidence")).toBeVisible();
    expect(screen.getByText("raw_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("example.md")).toBeVisible();
    expect(screen.getByText("uploaded")).toBeVisible();
    expect(screen.getByText("active")).toBeVisible();
    expect(screen.getByText("canonical")).toBeVisible();
    expect(await screen.findByText("Chunks")).toBeVisible();
    expect(screen.getByText("chunk_01EXAMPLEULID0000000000")).toBeVisible();
    expect(
      screen.getAllByText("Chunk Set chunkset_01EXAMPLEULID000000000").length,
    ).toBeGreaterThan(0);
    expect(
      screen.getAllByText("Original Raw raw_01EXAMPLEULID0000000000").length,
    ).toBeGreaterThan(0);
    expect(
      screen.getAllByText("Readable Raw raw_01EXAMPLEULID0000000000").length,
    ).toBeGreaterThan(0);
    expect(screen.getByText("Heading Example")).toBeVisible();
    expect(screen.getByText("Ordinal 1")).toBeVisible();
    expect(screen.getByText("Bytes 0–31")).toBeVisible();
    expect(screen.getByText("First evidence paragraph.")).toBeVisible();
    expect(screen.getByText("Task completed")).toBeVisible();
    expect(await screen.findByText("Sources")).toBeVisible();
    expect(screen.getByText("Example Evidence")).toBeVisible();
    expect(screen.getByText("src_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("Extraction completed")).toBeVisible();
    expect(screen.getByText("Governed source summary.")).toBeVisible();
    expect(screen.getByText("A stable key point.")).toBeVisible();
    expect(screen.getByText("Confidence 0.90")).toBeVisible();
    expect(screen.getByText("Classification claim")).toBeVisible();
    expect(screen.getByText("Evidence chunk_01EXAMPLEULID0000000000")).toBeVisible();
    expect(screen.getByText("technical-reference")).toBeVisible();
    expect(screen.getByText("Target ID page_01EXAMPLEULID00000000")).toBeVisible();
    expect(screen.getByText("From ID unresolved")).toBeVisible();
    expect(screen.getByText("Extraction records")).toBeVisible();
    expect(screen.getByText("ext_01EXAMPLEULID000000000000")).toBeVisible();
    expect(screen.getByText("State completed")).toBeVisible();
    expect(screen.getByText("Attempts 1")).toBeVisible();
  });
});
