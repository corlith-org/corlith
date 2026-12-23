import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { renderToString } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { renderWithPage, spyVisits, visit } from "../../test/harness";
import type { UiDocument, UiNode } from "../../types/ui-document";
import { UiDocumentView } from "../UiDocumentView";

const doc = (...body: unknown[]): UiDocument => ({ version: 1, title: "T", body: body as UiNode[] });
const show = (...body: unknown[]) => renderWithPage(<UiDocumentView pluginId="fairs" document={doc(...body)} />);
const inAdmin = (...body: unknown[]) => renderWithPage(<UiDocumentView pluginId="fairs" document={doc(...body)} admin />);
const picture = (name: string) => ({ src: `/files/${name}.png`, alt: name });

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

/** What a drag carries, kept as a browser would between picking up and dropping. */
function transfer(initial?: string) {
  const kept = new Map<string, string>(initial === undefined ? [] : [["text/plain", initial]]);
  return { setData: (kind: string, data: string) => kept.set(kind, data), getData: (kind: string) => kept.get(kind) ?? "" };
}

describe("the schedule", () => {
  const talk = { id: "7", title: "Talk", starts: "2027-01-05T10:00:00Z", ends: "2027-01-06T11:00:00Z", level: "warning", href: "/plugins/fairs/talk", ticket: "a" };
  const fair = { id: "8", title: "Fair", starts: "2027-01-07", level: "loud", ticket: "b" };
  const schedule = (more: object) => ({ type: "schedule", view: "week", from: "2027-01-04", entries: [talk, fair], ...more });
  const column = (day: RegExp) => screen.getByRole("region", { name: day });

  it("shows an entry on each day it lasts, with its level said and its page linked", () => {
    show(schedule({}));
    for (const day of [/Tuesday/, /Wednesday/]) {
      const entry = within(column(day)).getByRole("listitem");
      expect(entry).toHaveTextContent("Attention: Talk");
      expect(within(entry).getByRole("link", { name: "Talk" })).toHaveAttribute("href", "/plugins/fairs/talk");
      expect(entry).toHaveClass("ui-entry--warning");
      expect(entry).toHaveAttribute("draggable", "false");
    }
    // A level the host does not know is not a class of its own.
    expect(within(column(/Thursday/)).getByRole("listitem").className).toBe("ui-entry");
    expect(column(/Monday/)).toHaveTextContent("Nothing planned.");
  });

  it("lists only the days from the first on that have entries, and says when there are none", () => {
    const early = { id: "1", title: "Gone", starts: "2027-01-01", ticket: "c" };
    const { unmount } = show(schedule({ view: "list", entries: [fair, early, { id: "2", title: "Never", starts: "soon", ticket: "d" }] }));
    expect(screen.getAllByRole("region")).toHaveLength(1);
    expect(column(/Thursday/)).toHaveTextContent("Fair");
    expect(screen.queryByText("Gone")).not.toBeInTheDocument();
    expect(screen.queryByText("Never")).not.toBeInTheDocument();
    unmount();
    show(schedule({ view: "list", entries: [] }));
    expect(screen.getByText("Nothing planned.")).toBeInTheDocument();
  });

  it("shows nothing when it does not say where it begins", () => {
    const { container } = show(schedule({ from: "someday" }));
    expect(container.querySelector(".ui-schedule")).toBeNull();
  });

  it("leaves a month to the calendar unless its entries can be moved", () => {
    const { container, unmount } = show(schedule({ view: "month" }));
    expect(container.querySelector(".ui-schedule")).toBeNull();
    expect(screen.getByRole("table")).toBeInTheDocument();
    unmount();
    const later = { id: "9", title: "Spring", starts: "2027-03-01", ticket: "e" };
    show(schedule({ view: "month", moves: "/plugins/fairs/move", entries: [fair, later] }));
    expect(screen.getAllByRole("region")).toHaveLength(1);
    expect(screen.queryByText("Spring")).not.toBeInTheDocument();
  });

  it("offers a date alone for an entry of a whole day, and its lane among the lanes", () => {
    const { container } = show(schedule({ view: "day", from: "2027-01-07", moves: "/plugins/fairs/move", lanes: ["Hall", "Yard"], entries: [{ ...fair, lane: "Yard" }] }));
    const form = container.querySelector("form")!;
    expect(container.querySelector("input[name=starts]")).toHaveAttribute("type", "date");
    expect(Object.fromEntries(new FormData(form))).toEqual({ _ticket: "b", id: "8", starts: "2027-01-07", ends: "", lane: "Yard" });
  });

  it("sends a move through the app in the administration", async () => {
    const visits = spyVisits();
    inAdmin(schedule({ view: "day", from: "2027-01-07", moves: "/plugins/fairs/move", entries: [fair] }));
    await userEvent.click(screen.getByText("Move", { selector: "summary" }));
    await userEvent.click(screen.getByRole("button", { name: "Move" }));
    expect(visit(visits)).toMatchObject({ url: "/plugins/fairs/move", method: "post", data: { id: "8", starts: "2027-01-07" } });
  });

  it("fills in the lane an entry is dropped on, and sends its form", () => {
    const submit = vi.spyOn(HTMLFormElement.prototype, "requestSubmit").mockImplementation(() => undefined);
    const entry = { id: "7", title: "Talk", starts: "2027-01-05T10:00:00Z", ticket: "a", lane: "" };
    const { container } = show(schedule({ view: "timeline", from: "2027-01-05", moves: "/plugins/fairs/move", lanes: ["Hall"], entries: [entry] }));
    const [hall, none] = [...container.querySelectorAll(".ui-lane")];
    expect(none).toHaveTextContent("Not assigned");
    const dataTransfer = transfer();
    fireEvent.dragStart(screen.getByRole("listitem"), { dataTransfer });
    fireEvent.dragOver(hall!, { dataTransfer });
    expect(hall).toHaveClass("ui-schedule--over");
    fireEvent.dragLeave(hall!);
    expect(hall).not.toHaveClass("ui-schedule--over");
    // Put down where it was: nothing to send.
    fireEvent.drop(none!, { dataTransfer });
    expect(submit).not.toHaveBeenCalled();
    fireEvent.drop(hall!, { dataTransfer });
    expect(submit).toHaveBeenCalledOnce();
    expect(Object.fromEntries(new FormData(container.querySelector("form")!))).toMatchObject({ starts: "2027-01-05T10:00", ends: "", lane: "Hall" });
  });

  it("ignores whatever else is dropped on a day", () => {
    const submit = vi.spyOn(HTMLFormElement.prototype, "requestSubmit").mockImplementation(() => undefined);
    show(schedule({ moves: "/plugins/fairs/move" }));
    const friday = column(/Friday/);
    fireEvent.dragOver(friday, { dataTransfer: transfer() });
    expect(friday).toHaveClass("ui-schedule--over");
    for (const dropped of ["some words", JSON.stringify(["99", "2027-01-05"]), JSON.stringify(["7"]), "{}"]) {
      fireEvent.drop(friday, { dataTransfer: transfer(dropped) });
    }
    expect(friday).not.toHaveClass("ui-schedule--over");
    fireEvent.drop(column(/Thursday/), { dataTransfer: transfer(JSON.stringify(["8", "2027-01-07"])) });
    expect(submit).not.toHaveBeenCalled();
  });
});

describe("the grid", () => {
  const columns = [
    { name: "on", label: "On", input: { kind: "checkbox" } },
    { name: "size", label: "Size", input: { kind: "select", options: [{ value: "s", label: "Small" }, { value: "l", label: "Large" }] } },
    { name: "must", label: "Must", required: true, input: { kind: "select", options: [{ value: "x", label: "X" }] } },
    { name: "code", label: "Code", input: { kind: "masked", mask: "99-aa" } },
    { name: "tint", label: "Tint", input: { kind: "colour" } },
    { name: "day", label: "Day", input: { kind: "date", min: "2027-01-01", max: "2027-12-31" } },
    { name: "count", label: "Count", step: 3, input: { kind: "number", max: 9 } },
    { name: "note", label: "Note", input: { kind: "text", max_length: 8 } },
  ];
  const grid = (more: object = {}) => ({
    type: "grid",
    action: "/plugins/fairs/stock",
    key: "k",
    ticket: "sealed",
    columns,
    rows: [{ id: "a", label: "Apples", values: { on: "true", size: "l" } }, { id: "b", label: "Beans" }],
    ...more,
  });

  it("gives each column its own kind of control with its limits", () => {
    show(grid({ cards: true }));
    expect(screen.getByRole("checkbox", { name: "Apples: On" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Beans: On" })).not.toBeChecked();
    expect(screen.getByRole("combobox", { name: "Apples: Size" })).toHaveValue("l");
    // Only a choice that may be left empty offers the empty one.
    expect(within(screen.getByRole("combobox", { name: "Apples: Size" })).getAllByRole("option")).toHaveLength(3);
    expect(within(screen.getByRole("combobox", { name: "Apples: Must" })).getAllByRole("option")).toHaveLength(1);
    const code = screen.getByLabelText("Apples: Code");
    expect(code).toHaveAttribute("placeholder", "99-aa");
    expect(code).toHaveAttribute("pattern");
    expect(screen.getByLabelText("Apples: Tint")).toHaveAttribute("pattern", "#[0-9a-f]{6}");
    const day = screen.getByLabelText("Apples: Day");
    expect(day).toHaveAttribute("type", "date");
    expect(day).toHaveAttribute("min", "2027-01-01");
    expect(day).toHaveAttribute("max", "2027-12-31");
    expect(screen.getByRole("spinbutton", { name: "Apples: Count" })).toHaveAttribute("step", "3");
    expect(screen.getByRole("textbox", { name: "Apples: Note" })).toHaveAttribute("maxlength", "8");
    expect(screen.getByRole("button", { name: "Submit" }).closest("form")).toHaveClass("ui-grid--cards");
  });

  it("says why nothing was saved, only on the grid that was sent", () => {
    const errors = { "a.note": "Too long" };
    const { unmount } = renderWithPage(<UiDocumentView pluginId="fairs" document={doc(grid())} />, { errors, old: { _form: "k" } });
    expect(screen.getByText("Nothing was saved: some cells need another value.")).toBeInTheDocument();
    unmount();
    const second = renderWithPage(<UiDocumentView pluginId="fairs" document={doc(grid())} />, { errors: { ...errors, form: "Closed today." }, old: { _form: "k" } });
    expect(screen.getByText("Closed today.")).toBeInTheDocument();
    second.unmount();
    renderWithPage(<UiDocumentView pluginId="fairs" document={doc(grid())} />, { errors, old: { _form: "other" } });
    expect(screen.queryByText("Too long")).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Apples: Note" })).not.toHaveAttribute("aria-invalid");
  });

  it("is sent through the app in the administration, under its own button", async () => {
    const visits = spyVisits();
    inAdmin(grid({ submit_label: "Keep", columns: [columns[7]] }));
    await userEvent.type(screen.getByRole("textbox", { name: "Beans: Note" }), "green");
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    expect(visit(visits)).toMatchObject({ url: "/plugins/fairs/stock", method: "post", data: { _ticket: "sealed", "b.note": "green" } });
  });

  it("is not drawn for another plugin's address, nor without rows", () => {
    const { unmount } = show(grid({ action: "/plugins/other/stock" }));
    expect(screen.getByText("A form was blocked because it does not submit to this plugin.")).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    unmount();
    show(grid({ rows: [] }));
    expect(screen.getByText("No rows.")).toBeInTheDocument();
  });
});

describe("a chart", () => {
  const titles = (container: HTMLElement) => [...container.querySelectorAll(".ui-chart__plot--wide title")].map((title) => title.textContent);

  it("draws a line through its values, taking a missing one as nothing", () => {
    const { container } = show({ type: "chart", kind: "line", title: "Visits", labels: ["Mon", "Tue"], series: [{ name: "2027", values: [2] }] });
    expect(titles(container)).toEqual(["2027 · Mon: 2", "2027 · Tue: 0"]);
    expect(container.querySelectorAll(".ui-chart__plot--wide polyline")).toHaveLength(1);
    // One series needs no legend.
    expect(container.querySelector(".ui-legend")).toBeNull();
    expect(within(screen.getByRole("table", { hidden: true })).getAllByRole("cell", { hidden: true }).map((cell) => cell.textContent)).toEqual(["2", "0"]);
  });

  it("names its series, shortens long labels and writes only those that fit", () => {
    const labels = Array.from({ length: 50 }, (_, at) => `A rather long label ${String(at)}`);
    const series = Array.from({ length: 9 }, (_, at) => ({ name: `S${String(at)}`, values: [at] }));
    const { container } = show({ type: "chart", kind: "line", title: "Many", labels, series });
    // More than eight could not be told apart: the rest are in the table only.
    expect(container.querySelectorAll(".ui-legend li")).toHaveLength(8);
    expect(screen.getByRole("columnheader", { name: "S8", hidden: true })).toBeInTheDocument();
    const written = [...container.querySelectorAll(".ui-chart__plot--wide text[text-anchor=middle]")];
    expect(written.length).toBeLessThan(50);
    expect(written[0]).toHaveTextContent("A rather long l…");
    expect(container.querySelector("circle")).toHaveAttribute("r", "2");
  });

  it("gives the parts of a whole their shares, with nothing for a negative one", () => {
    const { container } = show({ type: "chart", kind: "share", title: "Split", labels: ["In", "Out"], series: [{ name: "n", values: [3, -1] }] });
    expect([...container.querySelectorAll(".ui-legend--share li")].map((item) => item.textContent)).toEqual(["In 100%", "Out 0%"]);
    const none = show({ type: "chart", kind: "share", title: "Empty", labels: ["In"], series: [{ name: "n", values: [] }] });
    expect(none.container.querySelector(".ui-legend--share li")).toHaveTextContent("In 0%");
  });

  it("is not drawn without labels or series", () => {
    expect(show({ type: "chart", title: "x", labels: [], series: [{ name: "n", values: [] }] }).container.querySelector("figure")).toBeNull();
    expect(show({ type: "chart", title: "x", labels: ["a"], series: [] }).container.querySelector("figure")).toBeNull();
  });
});

describe("slides with choices", () => {
  const slides = {
    type: "slides",
    label: "Views",
    transition: "fade",
    full_width: true,
    thumbnails: true,
    autoplay_seconds: 5,
    slides: [{ picture: picture("one"), href: "/plugins/fairs/one" }, { href: "/plugins/fairs/two" }],
  };

  it("links each slide under its picture's words or its place, and fades to the chosen one", async () => {
    const { container } = show(slides);
    expect(screen.getByRole("link", { name: "one" })).toHaveAttribute("href", "/plugins/fairs/one");
    expect(container.querySelector(".ui-slides")).toHaveClass("ui-slides--full");
    const stage = container.querySelector(".ui-slides__stage")!;
    expect(stage).toHaveClass("ui-slides__stage--none");
    const second = screen.getByRole("button", { name: "Show slide 2" });
    await userEvent.click(second);
    expect(second).toHaveAttribute("aria-current", "true");
    expect(stage).toHaveClass("ui-slides__stage--fade");
    expect(screen.getByRole("link", { name: "2 of 2" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Show slide 1" }).querySelector("img")).toHaveAttribute("alt", "");
  });

  it("stand still while the reader points at them or is in them, and while paused", () => {
    vi.useFakeTimers();
    const { container } = show(slides);
    const section = container.querySelector(".ui-slides")!;
    const first = () => screen.getByRole("button", { name: "Show slide 1" });
    const wait = () => {
      act(() => {
        vi.advanceTimersByTime(5000);
      });
    };
    fireEvent.mouseEnter(section);
    wait();
    expect(first()).toHaveAttribute("aria-current", "true");
    fireEvent.mouseLeave(section);
    fireEvent.focus(first());
    wait();
    expect(first()).toHaveAttribute("aria-current", "true");
    fireEvent.blur(first());
    fireEvent.click(screen.getByRole("button", { name: "Pause the slides" }));
    wait();
    expect(first()).toHaveAttribute("aria-current", "true");
    fireEvent.click(screen.getByRole("button", { name: "Move the slides on" }));
    wait();
    expect(first()).not.toHaveAttribute("aria-current");
    fireEvent.click(screen.getByRole("button", { name: "Previous slide" }));
    expect(first()).toHaveAttribute("aria-current", "true");
  });

  it("offer no controls for one slide", () => {
    show({ type: "slides", label: "One", slides: [{ picture: picture("one") }] });
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });
});

describe("audio", () => {
  const audio = { type: "audio", title: "Talk", src: "/files/a.mp3", artwork: picture("cover"), chapters: [{ title: "Late", seconds: 3725 }] };

  it("jumps to a chapter and changes speed in the player", async () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockRejectedValue(new Error("not allowed"));
    const { container } = show(audio);
    const player = container.querySelector("audio")!;
    expect(screen.getByText("1:02:05")).toBeInTheDocument();
    expect(screen.queryByText("What is said")).not.toBeInTheDocument();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Speed" }), "1.5");
    expect(player.playbackRate).toBe(1.5);
    const chapter = screen.getByRole("link", { name: "Late" });
    expect(fireEvent.click(chapter)).toBe(false);
    expect(player.currentTime).toBe(3725);
    expect(play).toHaveBeenCalledOnce();
  });

  it("leaves a click with a modifier to the browser", () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, "play").mockResolvedValue(undefined);
    show(audio);
    const chapter = screen.getByRole("link", { name: "Late" });
    for (const held of [{ metaKey: true }, { ctrlKey: true }, { shiftKey: true }]) {
      fireEvent.click(chapter, held);
    }
    expect(play).not.toHaveBeenCalled();
  });
});

describe("comparing and places", () => {
  it("shows as much of the first picture as the slider says, under their captions", () => {
    const { container } = show({ type: "compare", label: "Change", before: { ...picture("old"), caption: "In May" }, after: picture("new") });
    const slider = screen.getByRole("slider", { name: "Change" });
    fireEvent.change(slider, { target: { value: "30" } });
    expect(slider).toHaveAttribute("aria-valuetext", "30 % of the first picture");
    expect(container.querySelector<HTMLElement>(".ui-compare__over")!.style.clipPath).toBe("inset(0px 70% 0px 0px)");
    expect(container.querySelector(".ui-compare__names")).toHaveTextContent("In MayAfter");
  });

  it("lists what is on the map, linked and described, with areas and lines", () => {
    const { container } = show({
      type: "map",
      title: "Places",
      markers: [{ title: "Quay", text: "By the river", href: "/plugins/fairs/quay" }],
      shapes: [{ title: "Park", closed: true, outline: [[1, 1], [2, 2], [1, 3]] }, { title: "Path", outline: [[1, 1], [3, 3]] }],
    });
    expect(screen.getByRole("link", { name: "Quay" })).toHaveAttribute("href", "/plugins/fairs/quay");
    expect(screen.getByText("By the river")).toBeInTheDocument();
    expect(container.querySelectorAll("polygon")).toHaveLength(1);
    expect(container.querySelectorAll("polyline")).toHaveLength(1);
    expect(screen.getByText("Park")).toBeInTheDocument();
  });

  it("draws no picture for a single place", () => {
    show({ type: "map", title: "Here", markers: [{ title: "Mill" }] });
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(screen.getByText("Mill")).toBeInTheDocument();
  });

  it("opens what floats in the corner asked for, over the page", () => {
    const open = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "showPopover", { value: open, configurable: true });
    const matches = vi.spyOn(Element.prototype, "matches").mockImplementation(() => false);
    try {
      const { container } = show({ type: "floating", children: [{ type: "text", text: "Help" }] });
      expect(container.querySelector(".ui-floating")).toHaveClass("ui-floating--bottom_right");
      expect(open).toHaveBeenCalledOnce();
    } finally {
      matches.mockRestore();
      Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
    }
  });
});

describe("what is sent in place", () => {
  const answer = (props: object, headers = new Headers()) => ({ ok: true, headers, json: () => Promise.resolve({ props }) });
  const inside = (...children: unknown[]) => ({ type: "region", id: "r", children: [{ type: "updates", region: "r", children }] });
  const find = (more: object = {}) => ({ type: "form", action: "/plugins/fairs/find", submit_label: "Find", ticket: "t", fields: [{ name: "q", label: "Q", input: { kind: "text", value: "pears" } }], ...more });

  it("says it did not work when the answer holds no document", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(answer({})));
    show(inside(find()));
    await userEvent.click(screen.getByRole("button", { name: "Find" }));
    expect(await screen.findByText("That did not work. Try again, or reload the page.")).toBeInTheDocument();
  });

  it("leaves the page where the site says to", async () => {
    const assign = vi.fn();
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(answer({}, new Headers({ "X-Inertia-Location": "/elsewhere" }))));
    show(inside(find()));
    vi.stubGlobal("location", { origin: window.location.origin, assign });
    await userEvent.click(screen.getByRole("button", { name: "Find" }));
    await waitFor(() => {
      expect(assign).toHaveBeenCalledWith("/elsewhere");
    });
  });

  it("asks a search by its address, once while it is under way", async () => {
    let done: (value: unknown) => void = () => undefined;
    const fetched = vi.fn().mockReturnValue(
      new Promise((resolve) => {
        done = resolve;
      }),
    );
    vi.stubGlobal("fetch", fetched);
    const { container } = show(inside(find({ method: "GET", action: "/plugins/fairs/find?old=1" })));
    const form = container.querySelector("form")!;
    fireEvent.submit(form);
    fireEvent.submit(form);
    expect(container.querySelector(".ui-updates")).toHaveAttribute("aria-busy", "true");
    expect(fetched).toHaveBeenCalledOnce();
    expect(String(fetched.mock.calls[0]?.[0])).toMatch(/^\/plugins\/fairs\/find\?.*q=pears/);
    expect(String(fetched.mock.calls[0]?.[0])).not.toContain("old=1");
    await act(async () => {
      done(answer({ document: { body: [{ type: "text", text: "Found" }] } }));
      await Promise.resolve();
    });
    expect(await screen.findByText("Found")).toBeInTheDocument();
  });

  it("follows its own buttons in place, and leaves other clicks to the browser", async () => {
    const fetched = vi.fn().mockResolvedValue(answer({ document: { body: [{ type: "text", text: "Page two" }] } }));
    vi.stubGlobal("fetch", fetched);
    const { container } = show(inside({ type: "text", text: "Page one" }));
    const box = container.querySelector(".ui-updates")!;
    box.insertAdjacentHTML("beforeend", '<a class="btn" href="/plugins/fairs/two">Two</a><a class="btn" href="/plugins/fairs/file" download>File</a><a class="btn" href="https://elsewhere.example/">Away</a>');
    const stopped = (name: string, held: object = {}) => !fireEvent.click(screen.getByText(name), held);
    expect(stopped("File")).toBe(false);
    expect(stopped("Away")).toBe(false);
    expect(stopped("Two", { ctrlKey: true })).toBe(false);
    expect(fetched).not.toHaveBeenCalled();
    expect(stopped("Two")).toBe(true);
    expect(await screen.findByText("Page two")).toBeInTheDocument();
    expect(String(fetched.mock.calls[0]?.[0])).toContain("/plugins/fairs/two");
  });

  it("does not ask for a region again while the reader is in it or the page is hidden", async () => {
    vi.useFakeTimers();
    const fetched = vi.fn().mockResolvedValue(answer({ document: { body: [] } }));
    vi.stubGlobal("fetch", fetched);
    show({ type: "region", id: "r", refresh: { href: "/plugins/fairs/now", seconds: 10 }, children: [{ type: "link", text: "Here", href: "/plugins/fairs/here" }] });
    screen.getByRole("link", { name: "Here" }).focus();
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    screen.getByRole("link", { name: "Here" }).blur();
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(fetched).not.toHaveBeenCalled();
  });

  it("is not written as running by itself on a page without scripts", () => {
    const html = renderToString(<UiDocumentView pluginId="fairs" document={doc(inside(find()))} />);
    expect(html).toContain('action="/plugins/fairs/find"');
    expect(html).toContain('aria-busy="false"');
  });
});
