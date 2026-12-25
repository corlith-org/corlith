import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderWithPage, spyVisits, visit } from "../../test/harness";
import type { UiDocument, UiNode } from "../../types/ui-document";
import "../parts/basic/atHand";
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
    expect(within(screen.getByRole("table")).getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["2", "0"]);
  });

  it("names its series, shortens long labels and writes only those that fit", () => {
    const labels = Array.from({ length: 50 }, (_, at) => `A rather long label ${String(at)}`);
    const series = Array.from({ length: 9 }, (_, at) => ({ name: `S${String(at)}`, values: [at] }));
    const { container } = show({ type: "chart", kind: "line", title: "Many", labels, series });
    // More than eight could not be told apart: the rest are in the table only.
    expect(container.querySelectorAll(".ui-legend li")).toHaveLength(8);
    expect(screen.getByRole("columnheader", { name: "S8" })).toBeInTheDocument();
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
    words_below: true,
    thumbnails: true,
    autoplay_seconds: 5,
    slides: [{ picture: picture("one"), href: "/plugins/fairs/one" }, { href: "/plugins/fairs/two", seconds: 9 }],
  };
  const button = (name: string) => screen.getByRole("button", { name });
  /** jsdom lays nothing out: each slide is 100 wide, and the row goes where it is sent. */
  const layOut = () => {
    const row = screen.getByRole("group", { name: "Views" });
    Object.defineProperty(row, "clientWidth", { value: 100, configurable: true });
    [...row.children].forEach((slide, index) => {
      Object.defineProperty(slide, "offsetLeft", { value: index * 100, configurable: true });
    });
    row.scrollTo = ((options: ScrollToOptions) => {
      row.scrollLeft = options.left ?? 0;
      fireEvent.scroll(row);
    }) as never;
  };

  it("links each slide under its picture's words or its place, and goes to the chosen one", async () => {
    const { container } = show(slides);
    layOut();
    expect(screen.getByRole("link", { name: "one" })).toHaveAttribute("href", "/plugins/fairs/one");
    expect(container.querySelector(".ui-slides")).toHaveClass("ui-slides--full", "ui-slides--fade", "ui-slides--below");
    await userEvent.click(button("2 of 2"));
    expect(button("2 of 2")).toHaveAttribute("aria-pressed", "true");
    expect(container.querySelector("[data-now]")).toContainElement(screen.getByRole("link", { name: "2 of 2" }));
    expect(button("1 of 2").querySelector("img")).toHaveAttribute("alt", "");
    expect(button("2 of 2")).toHaveTextContent("2");
  });

  it("stand still while the reader is at them or has paused them, and each as long as it says", () => {
    vi.useFakeTimers();
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: vi.fn(), removeEventListener: vi.fn() }));
    const { container } = show(slides);
    layOut();
    const section = container.querySelector(".ui-slides")!;
    const wait = (seconds: number) => {
      act(() => {
        vi.advanceTimersByTime(seconds * 1000);
      });
    };
    const isAt = (name: string) => {
      expect(button(name)).toHaveAttribute("aria-pressed", "true");
    };
    fireEvent.pointerEnter(section);
    wait(6);
    isAt("1 of 2");
    fireEvent.pointerLeave(section);
    fireEvent.click(button("Pause"));
    wait(6);
    isAt("1 of 2");
    fireEvent.click(button("Play"));
    wait(5);
    isAt("2 of 2");
    wait(8);
    isAt("2 of 2");
    wait(1);
    isAt("1 of 2");
  });

  it("begin again after the last, unless they stop there", async () => {
    const { unmount } = show(slides);
    layOut();
    await userEvent.click(button("Previous"));
    expect(button("2 of 2")).toHaveAttribute("aria-pressed", "true");
    unmount();
    show({ ...slides, stops: true });
    layOut();
    expect(button("Previous")).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(button("Previous"));
    expect(button("1 of 2")).toHaveAttribute("aria-pressed", "true");
  });

  it("offer no controls for one slide, or for as many as stand beside one another", () => {
    const { unmount } = show({ type: "slides", label: "One", slides: [{ picture: picture("one") }] });
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
    unmount();
    const { container } = show({ type: "slides", label: "Two", across: 2, slides: [{ picture: picture("one") }, { picture: picture("two") }] });
    expect(container.querySelector(".ui-slides")).toHaveClass("part-carousel--across-2");
    expect(screen.queryByRole("button", { name: "Next" })).not.toBeInTheDocument();
  });
});

describe("pictures with choices", () => {
  const pictures = {
    type: "pictures",
    layout: "grid",
    viewer: true,
    columns: 3,
    shape: "square",
    caption_place: "none",
    pictures: [{ ...picture("a"), caption: "First" }, picture("b"), picture("c")],
    links: ["", "/plugins/fairs/b", "javascript:alert(1)"],
  };

  it("have their columns and shape, and lead where their link says instead of opening large", () => {
    const { container } = show(pictures);
    expect(container.querySelector(".ui-gallery")).toHaveClass("ui-gallery--columns-3", "ui-gallery--square");
    expect(screen.queryByText("First")).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "b" })).toHaveAttribute("href", "/plugins/fairs/b");
    expect(screen.getByRole("link", { name: "Open larger: c" })).toHaveAttribute("href", "/files/c.png");
  });

  it("open large with their caption, and go on with a key or a finger", async () => {
    show(pictures);
    await userEvent.click(screen.getByRole("link", { name: "Open larger: a" }));
    const dialog = await screen.findByRole("dialog", { name: "a" });
    expect(dialog).toHaveTextContent("1 of 3");
    expect(within(dialog).getByText("First")).toBeInTheDocument();
    fireEvent.keyDown(dialog, { key: "ArrowRight" });
    expect(dialog).toHaveTextContent("2 of 3");
    const swipe = (x: number, y = 0) => {
      fireEvent.touchStart(dialog, { touches: [{ clientX: 200, clientY: 100 }] });
      fireEvent.touchEnd(dialog, { changedTouches: [{ clientX: 200 + x, clientY: 100 + y }] });
    };
    swipe(-90);
    expect(dialog).toHaveTextContent("3 of 3");
    swipe(-90);
    expect(dialog).toHaveTextContent("1 of 3");
    swipe(90);
    expect(dialog).toHaveTextContent("3 of 3");
    // Too short, or rather down than across.
    swipe(20);
    swipe(60, 90);
    expect(dialog).toHaveTextContent("3 of 3");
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
    expect(container.querySelector<HTMLElement>(".part-compare")!.style.getPropertyValue("--at")).toBe("30%");
    expect([...container.querySelectorAll("figcaption")].map((each) => each.textContent)).toEqual(["In May", "After"]);
  });

  it("starts where it is asked to, with a line that lies across", () => {
    const { container } = show({ type: "compare", label: "Change", before: picture("old"), after: picture("new"), start: 20, upright: true });
    expect(screen.getByRole("slider")).toHaveValue("20");
    expect(container.querySelector(".part-compare")).toHaveClass("part-compare--upright");
  });

  it("puts links side by side, with their words where only an icon is seen", () => {
    show({
      type: "links",
      label: "Share",
      links: [
        { text: "Elsewhere", href: "https://example.com/s", icon: "share", lines: "M1 1h2", icon_only: true },
        { text: "By mail", href: "mailto:?subject=A%20page" },
        { text: "Call", href: "tel:+31-20-1234567", button: "secondary" },
        { text: "Not a link", href: "javascript:alert(1)" },
        { text: "Nor this", href: "mailto:a@example.com?bcc=b@example.com" },
      ],
    });
    const row = within(screen.getByRole("list", { name: "Share" }));
    expect(row.getAllByRole("link").map((link) => link.getAttribute("href"))).toEqual(["https://example.com/s", "mailto:?subject=A%20page", "tel:+31-20-1234567"]);
    expect(row.getByRole("link", { name: "Elsewhere" })).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(row.getByRole("link", { name: "Call" })).toHaveClass("btn--secondary");
    expect(row.getByText("Not a link")).toBeInTheDocument();
  });

  it("shows who somebody is, without a quotation or an empty box", () => {
    const { container, unmount } = show({
      type: "person",
      name: "Ann",
      href: "/people/ann",
      role: "Editor",
      text: "Writes.",
      picture: { src: "/files/a.png", alt: "" },
      links: [{ text: "Mail", href: "mailto:ann@example.com" }],
    });
    expect(screen.getByRole("link", { name: "Ann" })).toHaveAttribute("href", "/people/ann");
    expect(screen.getByText("Editor")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "Ann" })).getByRole("link", { name: "Mail" })).toHaveAttribute("href", "mailto:ann@example.com");
    expect(container.querySelector("blockquote")).toBeNull();
    unmount();
    const bare = show({ type: "person", name: "Bob" });
    expect(bare.container.querySelectorAll(".ui-person p, .ui-person ul, .ui-person img")).toHaveLength(1);
  });

  it("draws the site's icons from their lines and nothing else", () => {
    const { container } = show(
      { type: "icon", icon: "star", lines: "M1 1h2", label: "Favourite" },
      { type: "icon", icon: "truck", lines: "M1 1h3", text: "Free delivery", size: "large" },
      { type: "icon", icon: "x", lines: "M1\"/><script>", text: "Plain" },
    );
    expect(Array.from(container.querySelectorAll("path"), (path) => path.getAttribute("d"))).toEqual(["M1 1h2", "M1 1h3"]);
    expect(screen.getByText("Favourite")).toHaveClass("visually-hidden");
    expect(screen.getByText("Free delivery")).toBeInTheDocument();
    expect(screen.getByText("Plain")).toBeInTheDocument();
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

describe("one button in the corner", () => {
  const help = { type: "floating", corner: "bottom_left", distance: "far", screens: "phones", button: { text: "Ask us", icon: "chat", round: true }, children: [{ type: "text", text: "We answer until six." }] };

  // jsdom knows no popovers and takes what floats for hidden, without focus.
  const shown = document.createElement("style");
  shown.textContent = "[popover] { display: flex !important; }";
  beforeEach(() => {
    document.head.append(shown);
  });
  afterEach(() => {
    shown.remove();
  });

  it("opens its window beside itself and gives the focus back", async () => {
    const { container } = show(help);
    expect(container.querySelector(".ui-floating")).toHaveClass("ui-floating--bottom_left", "ui-floating--far", "ui-floating--on-phones", "ui-floating--button");
    const button = screen.getByRole("button", { name: "Ask us" });
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("We answer until six.")).not.toBeInTheDocument();
    await userEvent.click(button);
    const opened = screen.getByRole("dialog", { name: "Ask us" });
    expect(opened).toHaveFocus();
    expect(opened).toHaveTextContent("We answer until six.");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(button).toHaveFocus();
    await userEvent.click(button);
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(button).toHaveFocus();
  });

  it("is a link when it leads somewhere, and nothing when that is no address", () => {
    const { container, unmount } = show({ ...help, children: [], button: { text: "Ask us", href: "/plugins/fairs/ask" } });
    expect(screen.getByRole("link", { name: "Ask us" })).toHaveAttribute("href", "/plugins/fairs/ask");
    expect(container.querySelector(".ui-corner--round")).toBeNull();
    unmount();
    show({ ...help, children: [], button: { text: "Ask us", href: "javascript:alert(1)" } });
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
  });

  it("stands in its place as something to unfold where no scripts run", () => {
    const html = renderToString(<UiDocumentView pluginId="fairs" document={doc(help)} />);
    expect(html).toContain("<summary>Ask us</summary>");
    expect(html).toContain("We answer until six.");
    expect(html).not.toContain("<button");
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
