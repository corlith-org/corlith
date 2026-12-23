import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderWithPage } from "../../test/harness";
import type { UiDocument, UiNode } from "../../types/ui-document";
import { UiDocumentView } from "../UiDocumentView";
import { maskPattern } from "./fields";
import { movedBy } from "./ScheduleView";

const doc = (...body: unknown[]): UiDocument => ({ version: 1, title: "T", body: body as UiNode[] });
const show = (...body: unknown[]) => renderWithPage(<UiDocumentView pluginId="fairs" document={doc(...body)} />);
const written = (...body: unknown[]) => renderToString(<UiDocumentView pluginId="fairs" document={doc(...body)} />);
const picture = (name: string) => ({ src: `/files/${name}.png`, alt: name });

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the larger nodes without scripts", () => {
  it("are all there, with nothing that needs a script", () => {
    const html = written(
      { type: "slides", label: "Views", slides: [{ picture: picture("one") }, { picture: picture("two"), layers: [{ place: "top", children: [{ type: "text", text: "On top" }] }] }] },
      { type: "pdf", title: "Plan", src: "/files/plan.pdf" },
      { type: "audio", title: "Talk", src: "/files/a.mp3", chapters: [{ title: "End", seconds: 90 }], transcript: "Hello all" },
      { type: "compare", label: "Change", before: picture("old"), after: picture("new") },
      { type: "map", title: "Places", markers: [{ title: "Quay", latitude: 1, longitude: 2 }, { title: "Mill", latitude: 2, longitude: 3 }] },
      { type: "floating", corner: "top_left", children: [{ type: "text", text: "Help" }] },
      { type: "pictures", layout: "masonry", per_page: 1, pictures: [picture("a"), picture("b")] },
      { type: "region", id: "r", children: [{ type: "text", text: "Now" }] },
    );
    for (const there of ["one.png", "two.png", "On top", "plan.pdf", "a.mp3#t=90", "Hello all", "old.png", "new.png", "Quay", "Help", "a.png", "b.png", "Now"]) {
      expect(html).toContain(there);
    }
    expect(html).not.toContain("<button");
    expect(html).not.toContain(" style=");
    expect(html).not.toMatch(/<(iframe|object|embed|script)/);
  });

  it("take nothing from elsewhere", () => {
    const far = { src: "https://evil.example/a.png", alt: "far" };
    const { container } = show(
      { type: "slides", label: "x", slides: [{ picture: far, href: "javascript:alert(1)" }] },
      { type: "pdf", title: "Far plan", src: "https://evil.example/a.pdf" },
      { type: "audio", title: "Far talk", src: "//evil.example/a.mp3" },
      { type: "compare", label: "x", before: far, after: far },
      { type: "map", title: "x", markers: [{ title: "m", latitude: 0, longitude: 0, href: "javascript:alert(1)" }] },
    );
    expect(container.innerHTML).not.toContain("evil.example");
    expect(container.innerHTML).not.toContain("javascript:");
    expect(container.querySelector("img, audio, a")).toBeNull();
  });
});

describe("slides", () => {
  const slides = { type: "slides", label: "Views", autoplay_seconds: 5, slides: [{ picture: picture("one") }, { picture: picture("two") }] };

  it("show one at a time and move until the reader takes over", () => {
    vi.useFakeTimers();
    show(slides);
    expect(screen.getByRole("group", { name: "1 of 2" })).toBeVisible();
    act(() => {
      vi.advanceTimersByTime(5000);
    });
    expect(screen.getByRole("group", { name: "2 of 2" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Next slide" }));
    act(() => {
      vi.advanceTimersByTime(20_000);
    });
    expect(screen.getByRole("group", { name: "1 of 2" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Move the slides on" })).toBeInTheDocument();
  });

  it("never move for whoever wants less movement", () => {
    vi.useFakeTimers();
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    show(slides);
    act(() => {
      vi.advanceTimersByTime(30_000);
    });
    expect(screen.getByRole("group", { name: "1 of 2" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Pause the slides" })).not.toBeInTheDocument();
  });
});

it("a video has its captions once it plays", async () => {
  const { container } = show({ type: "video", title: "Film", src: "/files/f.mp4", captions: [{ language: "en", label: "English", src: "/files/f.vtt" }] });
  await userEvent.click(screen.getByRole("link"));
  expect(container.querySelector("track")).toHaveAttribute("src", "/files/f.vtt");
});

it("pictures come a page at a time", async () => {
  show({ type: "pictures", layout: "grid", per_page: 1, pictures: [picture("a"), picture("b")] });
  expect(screen.queryByAltText("b")).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: /Show more/ }));
  expect(screen.getByAltText("b")).toBeInTheDocument();
});

describe("a schedule", () => {
  const schedule = (more: object) => ({
    type: "schedule",
    view: "week",
    from: "2027-01-04",
    entries: [{ id: "7", title: "Talk", starts: "2027-01-05T10:00:00Z", ends: "2027-01-05T11:00:00Z", ticket: "sealed" }],
    ...more,
  });

  it("moves an entry with a form of its own, and by dragging", () => {
    const { container } = show(schedule({ moves: "/plugins/fairs/move" }));
    const form = container.querySelector("form");
    expect(form).toHaveAttribute("action", "/plugins/fairs/move");
    expect(Object.fromEntries(new FormData(form ?? undefined))).toEqual({ _ticket: "sealed", id: "7", starts: "2027-01-05T10:00", ends: "2027-01-05T11:00" });
    const submit = vi.spyOn(HTMLFormElement.prototype, "requestSubmit").mockImplementation(() => undefined);
    const kept = new Map<string, string>();
    const dataTransfer = { setData: (kind: string, data: string) => kept.set(kind, data), getData: (kind: string) => kept.get(kind) ?? "" };
    fireEvent.dragStart(screen.getByRole("listitem"), { dataTransfer });
    fireEvent.drop(screen.getByRole("region", { name: /Friday/ }), { dataTransfer });
    expect(submit).toHaveBeenCalledOnce();
    expect(new FormData(form ?? undefined).get("starts")).toBe("2027-01-08T10:00");
    submit.mockRestore();
  });

  it("moves nothing without a route, or to another plugin's", () => {
    expect(show(schedule({})).container.querySelector("form")).toBeNull();
    expect(show(schedule({ moves: "/plugins/other/move" })).container.querySelector("form")).toBeNull();
  });

  it("puts entries into their lanes", () => {
    show(schedule({ view: "timeline", from: "2027-01-05", lanes: ["Hall"], entries: [{ id: "1", title: "Talk", starts: "2027-01-05T10:00:00Z", lane: "Hall" }] }));
    expect(within(screen.getByText("Hall").parentElement ?? document.body).getByText(/Talk/)).toBeInTheDocument();
  });

  it("moves across a month and a change of clocks", () => {
    expect(movedBy("2027-03-27T10:00:00Z", 5)).toBe("2027-04-01T10:00");
    expect(movedBy("2027-02-28", 1)).toBe("2027-03-01");
  });
});

it("a table to type in names its cells and shows what was wrong with them", () => {
  const grid = {
    type: "grid",
    action: "/plugins/fairs/stock",
    submit_label: "Save",
    key: "k",
    ticket: "sealed",
    columns: [{ name: "stock", label: "Stock", input: { kind: "number", min: 0 } }],
    rows: [{ id: "pears", label: "Pears", values: { stock: "3" } }],
  };
  renderWithPage(<UiDocumentView pluginId="fairs" document={doc(grid)} />, { errors: { "pears.stock": "Too low" }, old: { _form: "k", "pears.stock": "-1" } });
  const cell = screen.getByRole("spinbutton", { name: "Pears: Stock" });
  expect(cell).toHaveAttribute("name", "pears.stock");
  expect(cell).toHaveValue(-1);
  expect(cell).toHaveAccessibleDescription("Too low");
});

describe("the newer inputs", () => {
  const form = (input: object) => ({ type: "form", action: "x", submit_label: "Go", fields: [{ name: "a", label: "A", input }] });

  it("say where a slider stands", () => {
    show(form({ kind: "range", min: 0, max: 10, step: 2, value: 4 }));
    fireEvent.change(screen.getByRole("slider", { name: "A" }), { target: { value: "8" } });
    expect(screen.getByRole("status")).toHaveTextContent("8");
  });

  it("take a colour typed or chosen, or none", () => {
    show(form({ kind: "colour" }));
    expect(screen.getByRole("textbox", { name: "A" })).toHaveValue("");
    fireEvent.change(screen.getByLabelText("Choose a colour"), { target: { value: "#00ff00" } });
    expect(screen.getByRole("textbox", { name: "A" })).toHaveValue("#00ff00");
  });

  it("check a mask in the browser as the server does", () => {
    const pattern = new RegExp(`^(?:${maskPattern("99-aa.(*)")})$`, "v");
    expect(pattern.test("12-éx.(7)")).toBe(true);
    expect(pattern.test("1a-éx.(7)")).toBe(false);
    expect(pattern.test("12-éxx(7)")).toBe(false);
  });

  it("send nothing for a connection", () => {
    const { container } = show(form({ kind: "connection", connection: "shop" }));
    expect(container.querySelector('[name="a"]')).toBeNull();
  });
});

describe("a region", () => {
  const page = (body: unknown[], errors = {}) => ({ ok: true, headers: new Headers(), json: () => Promise.resolve({ props: { errors, document: { body } } }) });
  const body = [
    { type: "region", id: "seats", children: [{ type: "text", text: "Before" }] },
    { type: "updates", region: "seats", children: [{ type: "form", action: "/plugins/fairs/find", submit_label: "Find", ticket: "t", fields: [{ name: "q", label: "Q", input: { kind: "text", value: "pears" } }] }] },
  ];

  it("takes the answer of a form in place, sent as the browser would", async () => {
    const fetched = vi.fn().mockResolvedValue(page([{ type: "text", text: "After" }]));
    vi.stubGlobal("fetch", fetched);
    show(...body);
    await userEvent.click(screen.getByRole("button", { name: "Find" }));
    await waitFor(() => {
      expect(screen.getByText("After").closest("[aria-live=polite]")).not.toBeNull();
    });
    expect(screen.queryByText("Before")).not.toBeInTheDocument();
    const [url, init] = fetched.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/plugins/fairs/find");
    expect((init.body as URLSearchParams).toString()).toBe("_ticket=t&contact-website=&q=pears");
  });

  it("keeps what it shows when something is wrong, and says so", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(page([], { q: ["Too short"] })));
    show(...body);
    await userEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByText("Too short")).toBeInTheDocument();
    expect(screen.getByText("Before")).toBeInTheDocument();
  });

  it("says at the form that was pressed what is wrong with it", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(page([], { form: "That was very quick." })));
    const vote = (value: string) => ({ type: "form", action: "/plugins/fairs/vote", submit_label: `Helpful ${value}`, ticket: value, fields: [{ name: "on", label: "", input: { kind: "hidden", value } }] });
    show({ type: "region", id: "seats", children: [{ type: "updates", region: "seats", children: [vote("1"), vote("2"), vote("3")] }] });
    for (const value of ["2", "1"]) {
      await userEvent.click(screen.getByRole("button", { name: `Helpful ${value}` }));
      await waitFor(() => {
        expect(screen.getByText("That was very quick.").closest("form")).toContainElement(screen.getByRole("button", { name: `Helpful ${value}` }));
      });
      expect(screen.getByText("That was very quick.").closest(".ui-form__summary")).toHaveFocus();
      expect(screen.getByText("That was very quick.").closest("[role=alert]")).not.toBeNull();
    }
  });

  it("asks for itself again while it is looked at", async () => {
    vi.useFakeTimers();
    const fetched = vi.fn().mockResolvedValue(page([{ type: "text", text: "Fresh" }]));
    vi.stubGlobal("fetch", fetched);
    show({ type: "region", id: "r", children: [{ type: "text", text: "Old" }], refresh: { href: "/plugins/fairs/now", seconds: 10 } });
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(screen.getByText("Fresh")).toBeInTheDocument();
    expect(fetched).toHaveBeenCalledOnce();
    // The site must not take it for a person looking at a page.
    const [, init] = fetched.mock.calls[0] as [string, RequestInit];
    expect(init.headers).toMatchObject({ "X-Corlith-Region": "refresh" });
  });

  it("keeps what it shows when the site does not answer a refresh", async () => {
    vi.useFakeTimers();
    const busy = page([{ type: "text", text: "Too many requests" }]);
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ ...busy, ok: false, status: 429 }));
    show({ type: "region", id: "r", children: [{ type: "text", text: "Old" }], refresh: { href: "/plugins/fairs/now", seconds: 10 } });
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(screen.getByText("Old")).toBeInTheDocument();
    expect(screen.queryByText("Too many requests")).not.toBeInTheDocument();
  });
});

it("another package's piece links and posts below that package's address", () => {
  const { container } = show(
    { type: "piece", package: "tickets", piece: "buy" },
    { type: "piece", plugin: "tickets", document: { version: 1, title: "", body: [{ type: "form", action: "/plugins/tickets/buy", fields: [], submit_label: "Buy" }] } },
  );
  expect(container.querySelector("form")).toHaveAttribute("action", "/plugins/tickets/buy");
  expect(container.querySelectorAll(".ui-piece")).toHaveLength(1);
});
