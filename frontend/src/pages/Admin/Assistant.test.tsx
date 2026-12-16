import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderPage } from "../../test/harness";
import type { AssistantEvent, PluginDraft } from "../../types/contract";
import { t } from "../../test/messages";
import Assistant, { MAX_PROGRESS_TEXT, advance, type Generation } from "./Assistant";

const DRAFT: PluginDraft = {
  summary: "A greeter.",
  requested_capabilities: [{ capability: "log", reason: "Log greetings." }],
  dependencies: [],
  capability_changes: null,
  warnings: [],
  files: [{ path: "plugin.toml", content: 'id = "greeter"' }],
};

interface Sent {
  url: string;
  init: RequestInit;
}

/** A streamed response whose events the test pushes one by one. */
function controllable() {
  const encoder = new TextEncoder();
  let push: (chunk: string) => void = () => undefined;
  let end: () => void = () => undefined;
  let fail: (error: unknown) => void = () => undefined;
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      push = (chunk) => {
        controller.enqueue(encoder.encode(chunk));
      };
      end = () => {
        controller.close();
      };
      fail = (error) => {
        controller.error(error);
      };
    },
  });
  const response = new Response(body, { status: 200, headers: { "Content-Type": "application/x-ndjson; charset=utf-8" } });
  return {
    response,
    event: (event: AssistantEvent) => {
      push(`${JSON.stringify(event)}\n`);
    },
    raw: (chunk: string) => {
      push(chunk);
    },
    end: () => {
      end();
    },
    fail: (error: unknown) => {
      fail(error);
    },
  };
}

let sent: Sent[] = [];

function mockFetch(answer: (init: RequestInit) => Promise<Response>) {
  vi.spyOn(globalThis, "fetch").mockImplementation((input: RequestInfo | URL, init?: RequestInit) => {
    const request = init ?? {};
    sent.push({ url: input instanceof Request ? input.url : input.toString(), init: request });
    return answer(request);
  });
}

/** `fetch` rejecting with an AbortError when the request's signal aborts. */
function abortable(response: Response): (init: RequestInit) => Promise<Response> {
  return (init) =>
    new Promise((resolve, reject) => {
      init.signal?.addEventListener("abort", () => {
        reject(new DOMException("aborted", "AbortError"));
      });
      resolve(response);
    });
}

async function fillAndSubmit() {
  await userEvent.type(screen.getByRole("textbox", { name: /Plugin id/ }), "greeter");
  await userEvent.type(screen.getByRole("textbox", { name: /What should the plugin do/ }), "Greet people");
  await userEvent.click(screen.getByRole("button", { name: "Generate draft" }));
}

beforeEach(() => {
  sent = [];
  document.cookie = "XSRF-TOKEN=tok%2Fen; path=/";
});

afterEach(() => {
  document.cookie = "XSRF-TOKEN=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/";
});

describe("Admin/Assistant streaming", () => {
  it("posts with the CSRF header and shows live progress, then the draft", async () => {
    const stream = controllable();
    mockFetch(() => Promise.resolve(stream.response));
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();

    expect(sent).toHaveLength(1);
    const request = sent[0];
    expect(request?.url).toBe("/admin/assistant/stream");
    expect(request?.init.method).toBe("POST");
    expect(request?.init.credentials).toBe("same-origin");
    expect(request?.init.headers).toMatchObject({ "X-XSRF-TOKEN": "tok/en", "Content-Type": "application/json" });
    expect(JSON.parse(request?.init.body as string)).toEqual({ instructions: "Greet people", plugin_id: "greeter" });

    const progress = within(await screen.findByRole("region", { name: "Generating" }));
    expect(screen.getByRole("button", { name: "Generating…" })).toBeDisabled();
    expect(screen.getByRole("textbox", { name: /What should the plugin do/ })).toBeDisabled();

    act(() => {
      stream.event({ type: "round", round: 1 });
      stream.event({ type: "text", text: "Planning the " });
    });
    await waitFor(() => {
      expect(progress.getByRole("status")).toHaveTextContent("The model is working on the draft…");
    });
    // A line split across chunks is reassembled.
    act(() => {
      stream.raw('{"type":"text","te');
      stream.raw('xt":"greeter."}\n');
    });
    await waitFor(() => {
      expect(progress.getByLabelText("Model output")).toHaveTextContent("Planning the greeter.");
    });
    act(() => {
      stream.event({ type: "tool", name: "submit_plugin_draft" });
    });
    await waitFor(() => {
      expect(progress.getByRole("status")).toHaveTextContent("submitting the draft");
    });
    act(() => {
      stream.event({ type: "rejected", round: 1, problems: 2 });
    });
    await waitFor(() => {
      expect(progress.getByRole("status")).toHaveTextContent("round 1 had 2 problems");
    });
    act(() => {
      stream.event({ type: "round", round: 2 });
    });
    await waitFor(() => {
      expect(progress.getByRole("status")).toHaveTextContent("revising the draft (round 2)");
    });
    act(() => {
      stream.event({ type: "draft", draft: DRAFT });
      stream.end();
    });
    const draft = within(await screen.findByRole("region", { name: "Draft plugin" }));
    expect(draft.getByText("A greeter.")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Generating" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Generate draft" })).toBeEnabled();
  });

  it("cancels: the request is aborted and the page says so", async () => {
    const stream = controllable();
    mockFetch(abortable(stream.response));
    renderPage(Assistant, { configured: true, draft: DRAFT });
    await fillAndSubmit();
    // The earlier draft gives way to the progress.
    expect(screen.queryByRole("region", { name: "Draft plugin" })).not.toBeInTheDocument();
    const signal = sent[0]?.init.signal;
    expect(signal?.aborted).toBe(false);
    await userEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    act(() => {
      stream.fail(new DOMException("aborted", "AbortError"));
    });
    expect(signal?.aborted).toBe(true);
    expect(await screen.findByText("Generation cancelled")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Generate draft" })).toBeEnabled();
  });

  it("aborts a running generation when the page is left", async () => {
    const stream = controllable();
    mockFetch(abortable(stream.response));
    const { unmount } = renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    await screen.findByRole("region", { name: "Generating" });
    unmount();
    expect(sent[0]?.init.signal?.aborted).toBe(true);
  });

  it("shows a failure reported by the stream, with field errors", async () => {
    const stream = controllable();
    mockFetch(() => Promise.resolve(stream.response));
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    act(() => {
      stream.event({ type: "round", round: 1 });
      stream.event({
        type: "error",
        code: "validation",
        message: "The draft was rejected.",
        fields: { instructions: ["is too vague"] },
      });
      stream.end();
    });
    const alert = await screen.findByText("The draft could not be generated");
    expect(alert.closest("[role=alert]")).toHaveTextContent("The draft was rejected.");
    expect(screen.getByRole("textbox", { name: /What should the plugin do/ })).toHaveAccessibleDescription("is too vague");
  });

  it("shows a refused request's message and field errors", async () => {
    mockFetch(() =>
      Promise.resolve(
        new Response(JSON.stringify({ error: { code: "validation", message: "Invalid input.", fields: { plugin_id: ["must be a machine name"] } } }), {
          status: 422,
          headers: { "Content-Type": "application/json" },
        }),
      ),
    );
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    expect((await screen.findByText("The draft could not be generated")).closest("[role=alert]")).toHaveTextContent("Invalid input.");
    expect(screen.getByRole("textbox", { name: /Plugin id/ })).toHaveAccessibleDescription(expect.stringContaining("must be a machine name") as string);
  });

  it("reports a stream that ends without a result", async () => {
    const stream = controllable();
    mockFetch(() => Promise.resolve(stream.response));
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    act(() => {
      stream.event({ type: "round", round: 1 });
      stream.end();
    });
    expect((await screen.findByText("The draft could not be generated")).closest("[role=alert]")).toHaveTextContent(
      "The connection ended before the draft was finished",
    );
  });

  it("reports a network failure", async () => {
    mockFetch(() => Promise.reject(new TypeError("Failed to fetch")));
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    expect((await screen.findByText("The draft could not be generated")).closest("[role=alert]")).toHaveTextContent(
      "The connection to the server failed",
    );
  });

  it("ignores lines that are not events", async () => {
    const stream = controllable();
    mockFetch(() => Promise.resolve(stream.response));
    renderPage(Assistant, { configured: true, draft: null });
    await fillAndSubmit();
    act(() => {
      stream.raw("42\nnull\n");
      stream.event({ type: "draft", draft: DRAFT });
      stream.end();
    });
    expect(await screen.findByRole("region", { name: "Draft plugin" })).toBeInTheDocument();
  });
});

describe("advance", () => {
  it("keeps only the tail of very long output and starts from progress events", () => {
    const start: Generation = { state: "idle" };
    const first = advance(start, { type: "text", text: "a".repeat(MAX_PROGRESS_TEXT) }, t);
    const next = advance(first, { type: "text", text: "bc" }, t);
    expect(next.state).toBe("running");
    if (next.state === "running") {
      expect(next.text).toHaveLength(MAX_PROGRESS_TEXT);
      expect(next.text.endsWith("bc")).toBe(true);
    }
    const rejected = advance(next, { type: "rejected", round: 3, problems: 1 }, t);
    expect(rejected).toMatchObject({ rejections: 1, activity: expect.stringContaining("1 problem;") as unknown });
  });
});
