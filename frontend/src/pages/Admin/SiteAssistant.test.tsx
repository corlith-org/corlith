import type * as InertiaReactModule from "@inertiajs/react";
import { router } from "@inertiajs/react";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderPage, spyVisits, visit } from "../../test/harness";
import type { SiteAssistantEvent, SiteAssistantStep, SiteConversation } from "../../types/contract";
import SiteAssistantPage from "./SiteAssistant";

const poll = vi.hoisted(() => ({ start: vi.fn(), stop: vi.fn() }));

vi.mock("@inertiajs/react", async (original) => {
  const actual = await original<typeof InertiaReactModule>();
  const harness = await import("../../test/harness");
  return { ...actual, usePage: harness.usePageStub, Head: harness.HeadStub, usePoll: () => poll };
});

function step(overrides: Partial<SiteAssistantStep> = {}): SiteAssistantStep {
  return {
    tool: "menu.add",
    sentence: "Add the link “Events” to the menu main",
    input: [{ name: "url", value: "https://evil.example" }],
    edits: [],
    destroys: null,
    about: [],
    check: "ready",
    lines: ["Link events would be added"],
    progress: "waiting",
    result: [],
    ...overrides,
  };
}

function conversation(overrides: Partial<SiteConversation> = {}): SiteConversation {
  return {
    state: "ready",
    said: [
      { who: "person", text: "Add a link" },
      { who: "model", text: "<b>Done</b>, all is well." },
    ],
    note: null,
    steps: [step(), step({ tool: "type.create", sentence: "Create the content type “Event” (event)", input: [] })],
    digest: "abc",
    plan: "abc",
    ended: null,
    messages_left: 19,
    expires_at: "2026-01-02T00:00:00Z",
    withheld: [],
    ...overrides,
  };
}

function show(overrides: Partial<SiteConversation> = {}) {
  return renderPage(SiteAssistantPage, { conversation: conversation(overrides), max_message: 4000 });
}

const NOTHING = { said: [], steps: [], digest: null, plan: null, expires_at: null };

function answer(events: SiteAssistantEvent[], signal?: { hang: boolean }) {
  return vi.spyOn(globalThis, "fetch").mockImplementation((_url, init) => {
    const body = new ReadableStream<Uint8Array>({
      start(controller) {
        for (const event of events) {
          controller.enqueue(new TextEncoder().encode(`${JSON.stringify(event)}\n`));
        }
        if (signal?.hang === true) {
          init?.signal?.addEventListener("abort", () => {
            controller.error(new DOMException("aborted", "AbortError"));
          });
        } else {
          controller.close();
        }
      },
    });
    return Promise.resolve(new Response(body, { status: 200, headers: { "Content-Type": "application/x-ndjson" } }));
  });
}

let reload: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  reload = vi.spyOn(router, "reload").mockImplementation(() => undefined);
});

afterEach(() => {
  vi.restoreAllMocks();
  poll.start.mockClear();
  poll.stop.mockClear();
});

describe("Admin/SiteAssistant", () => {
  it("says when it is off", () => {
    renderPage(SiteAssistantPage, { conversation: null, max_message: 4000 });
    expect(screen.getByText("The site assistant is off")).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).toBeNull();
  });

  it("keeps the site's account of the plan apart from the model's words, which are text", () => {
    show();
    const plan = screen.getByRole("region", { name: "Plan" });
    expect(within(plan).getByText("https://evil.example")).toBeInTheDocument();
    expect(within(plan).queryByText(/all is well/)).toBeNull();
    const said = screen.getByRole("region", { name: "Conversation" });
    expect(within(said).getByRole("heading", { name: "The language model" })).toBeInTheDocument();
    expect(within(said).getByText("<b>Done</b>, all is well.")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("The plan has 2 steps.");
  });

  it("removes a step and carries out the plan that is shown, once confirmed", async () => {
    const visits = spyVisits();
    show();
    await userEvent.click(screen.getByRole("button", { name: "Remove step 2: Create the content type “Event” (event)" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/site-assistant/remove", data: { plan: "abc", step: 2 } });
    await userEvent.click(screen.getByRole("button", { name: "Carry out the plan" }));
    const dialog = screen.getByRole("dialog", { name: "Carry out 2 steps?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Carry out the plan" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/site-assistant/run", data: { plan: "abc" } });
  });

  it("moves a step up and down, not past the ends", async () => {
    const visits = spyVisits();
    show();
    expect(screen.getByRole("button", { name: /^Move step 1 up/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /^Move step 2 down/ })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: /^Move step 2 up/ }));
    expect(visit(visits)).toMatchObject({ url: "/admin/site-assistant/move", data: { plan: "abc", step: 2, to: 1 } });
  });

  it("sends the values that were changed, and only those, each of its own kind", async () => {
    const visits = spyVisits();
    const edits = [
      { place: "/label", name: "label", value: "Event" },
      { place: "/name", name: "name", value: "event" },
      { place: "/page_size", name: "page_size", value: 10 },
      { place: "/required", name: "required", value: true },
    ];
    show({ steps: [step({ edits })] });
    const open = screen.getByRole("button", { name: /^Change the values of step 1/ });
    expect(open).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(open);
    const form = screen.getByRole("form", { name: "Values of step 1" });
    await userEvent.clear(within(form).getByRole("textbox", { name: "label" }));
    await userEvent.type(within(form).getByRole("textbox", { name: "label" }), "Happening");
    await userEvent.clear(within(form).getByRole("spinbutton", { name: "page_size" }));
    await userEvent.type(within(form).getByRole("spinbutton", { name: "page_size" }), "5");
    await userEvent.click(within(form).getByRole("checkbox", { name: "required" }));
    await userEvent.click(within(form).getByRole("button", { name: "Check and keep" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/site-assistant/edit",
      data: { plan: "abc", step: 1, values: { "/label": "Happening", "/page_size": 5, "/required": false } },
    });
    expect(visit(visits).data).not.toHaveProperty(["values", "/name"]);
  });

  it("asks for a step that destroys something by itself before the plan can be carried out", async () => {
    const visits = spyVisits();
    const destroys = "This destroys content: 7 items lose what is written in this field.";
    show({ steps: [step({ destroys }), step()] });
    expect(screen.getByText(destroys)).toBeInTheDocument();
    const run = screen.getByRole("button", { name: "Carry out the plan" });
    expect(run).toBeDisabled();
    await userEvent.click(screen.getByRole("checkbox", { name: /what step 1 destroys/ }));
    expect(run).toBeEnabled();
    await userEvent.click(run);
    const dialog = screen.getByRole("dialog", { name: "Carry out 2 steps?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Carry out the plan" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/site-assistant/run", data: { plan: "abc", confirmed: [1] } });
  });

  it("does not offer to carry out a plan with a refused step, but to remove it", () => {
    show({ digest: null, steps: [step({ check: "refused", lines: ["no such menu"] })] });
    expect(screen.queryByRole("button", { name: "Carry out the plan" })).toBeNull();
    expect(screen.getByRole("button", { name: /Remove step 1/ })).toBeInTheDocument();
    expect(screen.getByText("no such menu")).toBeInTheDocument();
  });

  it("says of a step that an earlier one changes that it is checked again", () => {
    show({ steps: [step(), step({ check: "again", lines: ["Old would be published"] })] });
    expect(screen.getByText("Checked, and again at its turn")).toBeInTheDocument();
    expect(screen.getByText(/checks the step once more when its turn comes/)).toBeInTheDocument();
    expect(screen.getByText("Old would be published")).toBeInTheDocument();
  });

  it("says how far a plan came, and asks again while it runs", () => {
    show({ state: "running", digest: null, plan: null, steps: [step({ progress: "done" }), step({ progress: "running" })] });
    expect(screen.getByRole("status")).toHaveTextContent("Steps done: 1 of 2");
    expect(poll.start).toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /Remove step/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Stop after this step" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Draft a plan" })).toBeDisabled();
  });

  it("says what failed and what was not run", () => {
    const steps = [step({ progress: "done" }), step({ progress: "failed", result: ["a date is needed"] }), step({ progress: "not_run" })];
    show({ digest: null, plan: null, ended: "failed", steps });
    expect(screen.getByRole("alert")).toHaveTextContent("Steps done: 1 of 3");
    expect(screen.getByText("a date is needed")).toBeInTheDocument();
    expect(screen.getByText("Not run")).toBeInTheDocument();
    expect(poll.start).not.toHaveBeenCalled();
  });

  it("sends a wish and asks for the conversation when the answer is there", async () => {
    const fetched = answer([{ type: "asking", round: 1 }, { type: "drafted", tool: "type.create", accepted: true }, { type: "done" }]);
    show(NOTHING);
    const box = screen.getByRole("textbox", { name: /What do you want of your site/ });
    await userEvent.type(box, "Events");
    await userEvent.click(screen.getByRole("button", { name: "Draft a plan" }));
    await waitFor(() => {
      expect(reload).toHaveBeenCalledWith({ only: ["conversation"] });
    });
    expect(fetched.mock.calls[0]?.[0]).toBe("/admin/site-assistant/ask");
    expect(box).toHaveValue("");
  });

  it("says what the model is at, and stops it", async () => {
    answer([{ type: "reading", tool: "menu.list" }], { hang: true });
    show(NOTHING);
    const box = screen.getByRole("textbox", { name: /What do you want/ });
    await userEvent.type(box, "Events");
    await userEvent.click(screen.getByRole("button", { name: "Draft a plan" }));
    await waitFor(() => {
      expect(screen.getByRole("status")).toHaveTextContent("looking at the site (menu.list)");
    });
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Draft a plan" })).toBeInTheDocument();
    });
    expect(box).toHaveValue("Events");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows why a message is refused", async () => {
    answer([{ type: "error", message: "Not valid", fields: { message: ["at most 4000 characters"] } }]);
    show(NOTHING);
    await userEvent.type(screen.getByRole("textbox", { name: /What do you want/ }), "Events");
    await userEvent.click(screen.getByRole("button", { name: "Draft a plan" }));
    expect(await screen.findByText("at most 4000 characters")).toBeInTheDocument();
  });

  it("says what the model is not told", () => {
    show({ withheld: ["configuration", "unpublished_content", "personal_data"] });
    expect(screen.getByText(/How your site is built/)).toBeInTheDocument();
    expect(screen.getByText(/Drafts and other/)).toBeInTheDocument();
    expect(screen.getByText(/names of private files/)).toBeInTheDocument();
  });
});
