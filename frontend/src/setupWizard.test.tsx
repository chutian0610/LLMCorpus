import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import App from "./App";

describe("guided setup", () => {
  it("creates a knowledge base and connects the daemon", async () => {
    const stored = new Map<string, string>();
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      value: {
        getItem: (key: string) => stored.get(key) ?? null,
        setItem: (key: string, value: string) => {
          stored.set(key, value);
        },
        removeItem: (key: string) => {
          stored.delete(key);
        },
        clear: () => stored.clear(),
      },
    });
    const statusResponse = new Response(
      JSON.stringify({
        data: {
          bound: false,
          daemon_state: "/tmp/state/daemon",
          default_model_endpoint: "http://127.0.0.1:11434/v1",
        },
        error: null,
      }),
      { status: 200 },
    );
    const sessionResponse = new Response(
      JSON.stringify({ data: { token: "setup-token" }, error: null }),
      { status: 200 },
    );
    const inspectionResponse = new Response(
      JSON.stringify({
        data: {
          path: "/tmp/knowledge",
          exists: true,
          initialized: false,
          inside_git_work_tree: false,
          writable: true,
        },
        error: null,
      }),
      { status: 200 },
    );
    const createdResponse = new Response(
      JSON.stringify({
        data: {
          path: "/tmp/knowledge",
          runtime_home: "/tmp/state/runtimes/knowledge",
          token: "bound-token",
        },
        error: null,
      }),
      { status: 201 },
    );
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/api/v1/setup/status")) return statusResponse;
      if (url.endsWith("/api/v1/setup/session")) return sessionResponse;
      if (url.endsWith("/api/v1/setup/inspect")) return inspectionResponse;
      if (url.endsWith("/api/v1/setup/knowledge-bases")) return createdResponse;
      return new Response(JSON.stringify({ data: [], error: null }), {
        status: 200,
      });
    });
    vi.stubGlobal("fetch", fetchMock);

    render(
      <QueryClientProvider client={new QueryClient()}>
        <App />
      </QueryClientProvider>,
    );

    expect(
      await screen.findByText("Create or open a knowledge base"),
    ).toBeVisible();
    await userEvent.type(
      screen.getByLabelText("Knowledge base path"),
      "/tmp/knowledge",
    );
    await userEvent.click(screen.getByRole("button", { name: "Check path" }));
    expect(await screen.findByText("Git work tree will be initialized")).toBeVisible();

    await userEvent.click(
      screen.getByRole("button", { name: "Create knowledge base" }),
    );

    expect(fetchMock).toHaveBeenCalledWith(
      "/api/v1/setup/knowledge-bases",
      expect.objectContaining({
        method: "POST",
        headers: expect.objectContaining({
          Authorization: "Bearer setup-token",
        }),
      }),
    );
    expect(await screen.findByLabelText("Bearer token")).toBeVisible();
    expect(stored.get("llmcorpus.token")).toBe("bound-token");
  });
});
