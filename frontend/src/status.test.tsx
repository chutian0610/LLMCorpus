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
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/raws")) return rawsResponse;
      if (url.endsWith("/api/v1/tasks")) return tasksResponse;
      return statusResponse;
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <QueryClientProvider client={new QueryClient()}>
        <App />
      </QueryClientProvider>,
    );
    await userEvent.type(screen.getByLabelText("Bearer token"), "local-secret");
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
    expect(screen.getByText("Task completed")).toBeVisible();
  });
});
