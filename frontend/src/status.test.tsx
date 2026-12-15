import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

describe("system status", () => {
  it("loads authenticated status after the user connects", async () => {
    const fetchMock = vi.fn(async () =>
      new Response(
        JSON.stringify({
          data: { schema_version: 1, daemon_id: "default", index_ready: true },
          error: null,
        }),
        { status: 200 },
      ),
    );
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
  });
});
