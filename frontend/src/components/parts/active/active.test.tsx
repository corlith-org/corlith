import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../basic/atHand";
import { EVERY_KIND, PARTS_CONTEXT } from "../../../test/parts";
import type { RenderTree } from "../../../types/contract";
import type { ShownDesignedPart } from "../../../types/design";
import { RenderTreeView } from "../../RenderTree";
import { watchArrivals } from "./arrive";

const tree = (parts: ShownDesignedPart[]) => {
  const values = [{ kind: "composition", parts, styles: { sheets: [], frame: "theme", hide_title: false } }];
  const shown = { entity_type: "content", subtype: "article", id: "x", presentation: "full", items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "none", multiple: false, values }] };
  return <RenderTreeView tree={shown as unknown as RenderTree} context={PARTS_CONTEXT} />;
};
const kind = (name: string, at?: number) => { const parts = EVERY_KIND[name] ?? []; return render(tree(at === undefined ? parts : parts.slice(at, at + 1))); };
const text = (words: string): ShownDesignedPart => ({ part: "paragraph", runs: [{ text: words }] });

/** What the browser answers, by what is in the question. */
let answers: (query: string) => boolean;
const asking = new Set<() => void>();
/** What is watched for coming into the window. */
let watched: { element: Element; arrives: () => void }[];
let height: number;
const revealed = vi.fn();
const scrolled = vi.fn();

beforeEach(() => {
  answers = () => false;
  watched = [];
  // Every element is at the top, so a window of no height has all of them below it.
  height = 768;
  asking.clear();
  vi.stubGlobal("matchMedia", (query: string) => ({ get matches() { return answers(query); }, addEventListener: (_: string, tell: () => void) => asking.add(tell), removeEventListener: (_: string, tell: () => void) => asking.delete(tell) }));
  vi.stubGlobal("IntersectionObserver", class {
    private readonly tell: (entries: { isIntersecting: boolean }[]) => void;
    constructor(tell: (entries: { isIntersecting: boolean }[]) => void) { this.tell = tell; }
    observe(element: Element) { this.tell([{ isIntersecting: false }]); watched.push({ element, arrives: () => { this.tell([{ isIntersecting: true }]); } }); }
    disconnect() { watched = []; }
  });
  vi.spyOn(window, "innerHeight", "get").mockImplementation(() => height);
  revealed.mockClear();
  Element.prototype.scrollTo = () => undefined;
  Element.prototype.scrollIntoView = revealed;
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  location.hash = "";
});
/** In small steps, as time passes: React draws between them. */
const later = (time: number) => {
  for (let left = time; left > 0; left -= 50) {
    act(() => { vi.advanceTimersByTime(Math.min(50, left)); });
  }
};

describe("tabs", () => {
  const tabs = () => screen.getAllByRole("tab");
  const chosen = () => tabs().findIndex((tab) => tab.getAttribute("aria-selected") === "true");
  const key = (name: string) => { fireEvent.keyDown(document.activeElement!, { key: name }); };

  it("choose with a press and with every key of the pattern", () => {
    kind("tabs", 0);
    fireEvent.click(tabs()[1]!);
    expect(chosen()).toBe(1);
    tabs()[1]!.focus();
    for (const [name, at] of [["ArrowRight", 2], ["ArrowRight", 0], ["ArrowLeft", 2], ["Home", 0], ["End", 2], ["a", 2], ["ArrowDown", 2]] as const) {
      key(name);
      expect([name, chosen()]).toEqual([name, at]);
    }
    tabs()[0]!.focus();
    key(" ");
    expect(chosen()).toBe(0);
    expect(tabs()[0]).toHaveAttribute("aria-controls", document.querySelector(".part-tabs__item--open > [role=tabpanel]")!.id);
  });

  it("go up and down at the side, and the other way from right to left", () => {
    kind("tabs", 1);
    tabs()[0]!.focus();
    key("ArrowDown");
    expect(chosen()).toBe(1);
    key("ArrowUp");
    expect(chosen()).toBe(0);
    document.documentElement.style.direction = "rtl";
    screen.getByRole("tablist").style.direction = "rtl";
    key("ArrowLeft");
    expect(chosen()).toBe(1);
    document.documentElement.style.direction = "";
  });

  it("on a ring go every way", () => {
    render(tree([{ part: "tabs", label: "Boats", ring: true, items: [{ title: "One", parts: [text("1")] }, { title: "Two", parts: [text("2")] }] }]));
    expect(document.querySelector(".part-tabs")).toHaveClass("part-tabs--ring");
    tabs()[0]!.focus();
    key("ArrowDown");
    expect(chosen()).toBe(1);
    key("ArrowLeft");
    expect(chosen()).toBe(0);
  });

  it("fold: each title opens and closes its own panel, and one is open again beside one another", () => {
    let narrow = true;
    answers = (query) => query === "(max-width: 767px)" && narrow;
    kind("tabs", 0);
    const fold = (name: string) => screen.getByRole("button", { name });
    fireEvent.click(fold("Yawls"));
    expect(fold("Yawls")).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(fold("Yawls"));
    expect(document.querySelector(".part-tabs__item--open")).toBeNull();
    narrow = false;
    act(() => { asking.forEach((tell) => { tell(); }); });
    expect(document.querySelector(".part-tabs--folded")).toBeNull();
    expect(chosen()).toBe(0);
  });

  it("open where an address leads", () => {
    location.hash = "#weather";
    kind("tabs", 0);
    expect(chosen()).toBe(1);
    later(50);
    expect(revealed).toHaveBeenCalled();
    location.hash = "#nowhere";
    act(() => { window.dispatchEvent(new Event("hashchange")); });
    expect(chosen()).toBe(1);
  });
});

it("an accordion needs nothing but the browser, and has headings only where asked", () => {
  kind("accordion");
  const [first, second, strip, other, , third] = [...document.querySelectorAll("details")];
  expect([first!.open, second!.open, third!.open]).toEqual([true, false, false]);
  expect(first!.getAttribute("name")).toBe(second!.getAttribute("name"));
  expect(third).not.toHaveAttribute("name");
  expect(screen.getAllByRole("heading", { level: 2 })).toHaveLength(2);
  // Of strips one is open, whatever was chosen, each over its picture, which says nothing.
  expect(strip!.getAttribute("name")).toBe(other!.getAttribute("name"));
  expect(strip!.getAttribute("name")).not.toBe(first!.getAttribute("name"));
  expect(strip!.querySelector(".part-accordion__picture img")).toHaveAttribute("alt", "");
  expect(within(third!).queryByRole("heading")).toBeNull();
});

it("questions tell search engines what they are, in the markup, and other panels do not", () => {
  kind("accordion");
  const asked = document.querySelector('[itemtype="https://schema.org/FAQPage"]')!;
  const questions = [...asked.querySelectorAll('[itemprop="mainEntity"][itemtype="https://schema.org/Question"]')];
  expect(questions.map((one) => one.querySelector('[itemprop="name"]')?.textContent)).toEqual(["How long does it take?", "Do you repair?"]);
  expect(questions.map((one) => one.querySelector('[itemprop="acceptedAnswer"][itemtype="https://schema.org/Answer"] [itemprop="text"]')?.textContent)).toEqual(["A winter.", "Wooden boats of any age."]);
  expect(document.querySelectorAll("[itemscope]")).toHaveLength(5);
});

describe("slides", () => {
  const button = (name: string | RegExp) => screen.getByRole("button", { name });
  const row = () => document.querySelector<HTMLElement>(".part-carousel__row")!;
  const pressed = () => [...document.querySelectorAll(".part-carousel__dot")].map((dot) => dot.getAttribute("aria-pressed") === "true").indexOf(true);
  /** The browser scrolls the row at once. */
  const scrolls = () => {
    Object.defineProperty(row(), "clientWidth", { value: 100, configurable: true });
    [...row().children].forEach((slide, index) => { Object.defineProperty(slide, "offsetLeft", { value: index * 100, configurable: true }); });
    row().scrollTo = ((options: ScrollToOptions) => { scrolled(options); row().scrollLeft = options.left ?? 0; fireEvent.scroll(row()); }) as never;
  };

  it("play, round and round, wait while they are used and stop for good when asked", () => {
    kind("slides", 0);
    scrolls();
    later(2000);
    expect(pressed()).toBe(1);
    later(4000);
    expect(pressed()).toBe(0);
    const all = screen.getByRole("region", { name: "From the yard" });
    fireEvent.pointerEnter(all);
    later(5000);
    expect(pressed()).toBe(0);
    fireEvent.pointerLeave(all);
    fireEvent.focus(button("Pause"));
    later(5000);
    expect(pressed()).toBe(0);
    fireEvent.blur(button("Pause"));
    fireEvent.click(button("Pause"));
    later(5000);
    expect(pressed()).toBe(0);
    fireEvent.click(button("Play"));
    later(2000);
    expect(pressed()).toBe(1);
    // Pressing an arrow is a reader's own pace.
    fireEvent.click(button("Next"));
    expect(screen.getByRole("status")).toHaveTextContent("Planks (3 of 3)");
    fireEvent.click(button("Next"));
    expect(pressed()).toBe(0);
    fireEvent.click(button("Previous"));
    expect(pressed()).toBe(2);
    fireEvent.click(button(/^Frames/));
    expect(pressed()).toBe(1);
    later(5000);
    expect(pressed()).toBe(1);
  });

  it("stand still where less motion is asked for, and come to an end without a loop", () => {
    answers = (query) => query.includes("reduced-motion");
    const [first] = EVERY_KIND.slides as [Extract<ShownDesignedPart, { part: "slides" }>];
    render(tree([{ ...first, loop: false }]));
    scrolls();
    later(5000);
    expect(pressed()).toBe(0);
    expect(button("Previous")).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(button("Previous"));
    expect(pressed()).toBe(0);
    fireEvent.click(button("Play"));
    later(8000);
    expect(pressed()).toBe(2);
    expect(button("Play")).toBeVisible();
    expect(scrolled).toHaveBeenLastCalledWith({ left: 200, behavior: "instant" });
  });

  it("beside one another end when the last is in sight, however many this window shows", () => {
    const wide = (slide: number) => {
      Object.defineProperty(row(), "clientWidth", { value: 300, configurable: true });
      [...row().children].forEach((one, index) => { Object.defineProperty(one, "offsetLeft", { value: index * slide, configurable: true }); });
      act(() => { window.dispatchEvent(new Event("resize")); });
    };
    kind("slides", 1);
    scrolls();
    expect(screen.getByRole("region", { name: "Side by side" })).toHaveClass("part-carousel--across-3", "part-carousel--on-tablet-2", "part-carousel--on-phone-1");
    wide(100);
    fireEvent.click(button("Next"));
    fireEvent.click(button("Next"));
    expect(pressed()).toBe(2);
    expect(button("Next")).toHaveAttribute("aria-disabled", "true");
    wide(300);
    expect(button("Next")).not.toHaveAttribute("aria-disabled");
  });

  it("keep their buttons while the stylesheet that puts them beside one another is still coming", () => {
    kind("slides", 0);
    Object.defineProperty(row(), "clientWidth", { value: 300, configurable: true });
    [...row().children].forEach((slide) => { Object.defineProperty(slide, "offsetLeft", { value: 0, configurable: true }); });
    act(() => { window.dispatchEvent(new Event("resize")); });
    expect(button("Next")).toBeVisible();
    expect(document.querySelectorAll(".part-carousel__dot:not([hidden])")).toHaveLength(3);
  });

  it("without buttons are a row that is scrolled", () => {
    kind("slides", 2);
    expect(screen.queryAllByRole("button")).toEqual([]);
    expect(row()).toHaveAttribute("tabindex", "0");
    expect(row()).toHaveClass("part-carousel__row--bar");
  });
});

it("a box turns by its button, and back", () => {
  kind("flip", 0);
  const button = screen.getByRole("button", { name: "Turn over" });
  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-pressed", "true");
  expect(document.querySelector(".part-flip--turned")).not.toBeNull();
  fireEvent.click(button);
  expect(button).toHaveAttribute("aria-pressed", "false");
});

describe("a panel at the side", () => {
  it("opens over the page and closes by its button, beside it and where a link leads away", () => {
    kind("side_panel");
    const dialog = document.querySelector("dialog")!;
    dialog.showModal = vi.fn(() => { dialog.setAttribute("open", ""); });
    dialog.close = vi.fn(() => { dialog.removeAttribute("open"); fireEvent(dialog, new Event("close")); });
    dialog.getBoundingClientRect = () => new DOMRect(200, 0, 100, 500);
    const button = screen.getByRole("button", { name: "All boats" });
    const closed = (press: () => void) => {
      fireEvent.click(button);
      expect(button).toHaveAttribute("aria-expanded", "true");
      press();
      return button.getAttribute("aria-expanded") === "false";
    };
    expect(closed(() => { fireEvent.click(screen.getByRole("button", { name: "Close" })); })).toBe(true);
    expect(closed(() => { fireEvent.click(dialog, { clientX: 20, clientY: 20 }); })).toBe(true);
    expect(closed(() => { fireEvent.click(dialog, { clientX: 250, clientY: 20 }); })).toBe(false);
    expect(closed(() => { fireEvent.click(screen.getByRole("heading")); })).toBe(false);
    expect(closed(() => { fireEvent.click(screen.getByRole("link", { name: "The cutter" }), { ctrlKey: true }); })).toBe(true);
  });
});

describe("a hint", () => {
  it("is shown by pointer and focus, kept in the window, and put away with Escape", () => {
    kind("hint", 0);
    const hint = document.querySelector<HTMLElement>(".part-hint")!;
    const bubble = screen.getByRole("tooltip");
    expect(hint).toHaveAttribute("tabindex", "0");
    bubble.getBoundingClientRect = () => new DOMRect(window.innerWidth - 50, -20, 100, 40);
    fireEvent.pointerEnter(hint);
    expect(hint).toHaveClass("part-hint--shown");
    expect(bubble).toHaveClass("part-hint__bubble--below");
    expect(bubble.style.getPropertyValue("--over")).toBe("-58px");
    fireEvent.keyDown(document, { key: "a" });
    expect(hint).toHaveClass("part-hint--shown");
    fireEvent.keyDown(document, { key: "Escape" });
    expect(hint).not.toHaveClass("part-hint--shown");
    bubble.getBoundingClientRect = () => new DOMRect(-12, 100, 100, 40);
    fireEvent.focus(hint);
    expect(bubble.style.getPropertyValue("--over")).toBe("20px");
    expect(bubble).not.toHaveClass("part-hint__bubble--below");
    fireEvent.blur(hint);
    fireEvent.pointerEnter(hint);
    fireEvent.pointerLeave(hint);
    expect(hint).not.toHaveClass("part-hint--shown");
  });

  it("belongs to what in it takes the focus", () => {
    kind("hint", 1);
    expect(document.querySelector(".part-hint")).not.toHaveAttribute("tabindex");
    expect(screen.getByRole("link", { name: "Book a sail" })).toHaveAccessibleDescription("Opens in spring.");
  });
});

describe("values", () => {
  it("a counter stands at its end, and counts only when it comes into view", () => {
    height = 0;
    kind("counter", 0);
    const number = document.querySelector(".part-counter__number")!;
    later(50);
    // While it waits it says what is true.
    expect(number.textContent).toBe("1,250 boats");
    act(() => { watched[0]!.arrives(); });
    later(300);
    expect(number.querySelector("[aria-hidden]")!.textContent).not.toBe("0 boats");
    later(1000);
    expect(number.querySelector("[aria-hidden]")).toBeNull();
    expect(number).toHaveTextContent("1,250 boats");
  });

  it("a counter whose page draws no frames, from the beginning or from the middle on, says what is true", () => {
    height = 0;
    const frames = vi.spyOn(window, "requestAnimationFrame").mockReturnValue(1);
    kind("counter", 0);
    kind("progress");
    later(5000);
    expect(watched).toEqual([]);
    expect(document.querySelector(".part-counter__number")!.textContent).toBe("1,250 boats");
    expect(document.querySelector(".part-progress--waits")).toBeNull();
    frames.mockRestore();
    cleanup();
    kind("counter", 0);
    later(50);
    act(() => { watched[0]!.arrives(); });
    later(200);
    const number = document.querySelector(".part-counter__number")!;
    expect(number.querySelector("[aria-hidden]")).not.toBeNull();
    const stopped = vi.spyOn(window, "requestAnimationFrame").mockReturnValue(1);
    later(3000);
    expect(number.textContent).toBe("1,250 boats");
    stopped.mockRestore();
  });

  it("nothing waits that is in the window, or where less motion is asked for", () => {
    kind("counter");
    kind("progress");
    height = 0;
    answers = () => true;
    kind("counter");
    kind("progress");
    expect(watched).toEqual([]);
    expect(document.body).toHaveTextContent("about 97.5 %");
    expect(document.querySelector(".part-progress--waits")).toBeNull();
  });

  it("a bar is filled to a tenth of a per cent, and waits empty", () => {
    height = 0;
    kind("progress");
    later(50);
    const drawings = [...document.querySelectorAll(".part-progress__drawing")].map((one) => one.className.replace("part-progress__drawing part-filled ", ""));
    expect(drawings).toEqual(["part-filled-a6 part-filled-b2 part-filled-c5", "part-filled-a4 part-filled-b0 part-filled-c0", "part-filled-a10 part-filled-b0 part-filled-c0"]);
    expect(document.querySelectorAll(".part-progress--waits")).toHaveLength(3);
    act(() => { watched[0]!.arrives(); });
    expect(document.querySelectorAll(".part-progress--waits")).toHaveLength(2);
    expect(document.body).toHaveTextContent("Hull 62.5%");
  });

  it("a rating is read as words", () => {
    kind("rating");
    expect(document.body).toHaveTextContent("4.3 out of 5from 48 owners");
    expect(document.body).toHaveTextContent("2 out of 3");
    expect(document.querySelectorAll(".part-rating__mark")).toHaveLength(16);
  });

  it("a chart has its numbers as words, and draws nothing of nothing", () => {
    kind("chart");
    expect(screen.getAllByRole("figure")[0]).toHaveTextContent("Boats a year2024 92025 12.5");
    expect([...document.querySelectorAll(".part-chart--pie circle")].map((one) => [one.getAttribute("stroke-dasharray"), one.getAttribute("stroke-dashoffset")])).toEqual([["60.00 100", "0.00"], ["30.00 100", "-60.00"], ["10.00 100", "-90.00"]]);
    expect([...document.querySelectorAll("[color]")].map((one) => one.getAttribute("color"))).toEqual(["#7a1f5c", "color-mix(in srgb,var(--corlith-muted,currentColor) 80%,transparent)", "color-mix(in srgb,var(--corlith-muted,currentColor) 80%,transparent)", "var(--corlith-colour-deep-sea)", "var(--corlith-colour-deep-sea)"]);
    const { container } = render(tree([{ part: "chart", form: "pie", title: "None", rows: [{ label: "A", value: 0 }] }]));
    expect(container.querySelector("circle, .part-chart__line")).toBeNull();
  });
});

describe("a countdown", () => {
  const at = (until: string, then: Extract<ShownDesignedPart, { part: "countdown" }>["then"], units: ("days" | "hours" | "minutes" | "seconds")[] = ["days", "hours", "minutes", "seconds"], over?: boolean) =>
    render(tree([{ part: "countdown", until, units, then, ...(over === undefined ? {} : { over }) }]));
  const units = () => [...document.querySelectorAll(".part-countdown__unit")].map((one) => one.textContent);

  it("says what is left, each second, then what was chosen", () => {
    vi.setSystemTime(new Date("2026-12-22T10:00:00Z"));
    const { container } = at("2026-12-23T11:01:02Z", { text: [{ text: "Now!" }] });
    expect(units()).toEqual(["1 day", "01 hour", "01 minute", "02 seconds"]);
    later(1100);
    expect(units().at(-1)).toBe("01 second");
    vi.setSystemTime(new Date("2026-12-23T11:01:03Z"));
    later(1100);
    expect(container).toHaveTextContent("Now!");
  });

  it("with seconds has a button that stops it, and goes on with the right time", () => {
    vi.setSystemTime(new Date("2026-12-22T10:00:00Z"));
    at("2026-12-22T10:01:00Z", { hide: true }, ["seconds"]);
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    later(3000);
    expect(units()).toEqual(["60 seconds"]);
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(units()).toEqual(["57 seconds"]);
  });

  it("puts what no larger unit takes into the largest there is", () => {
    vi.setSystemTime(new Date("2026-12-22T10:00:00Z"));
    at("2026-12-23T11:00:00Z", { hide: true }, ["minutes", "hours"]);
    expect(units()).toEqual(["25 hours", "00 minutes"]);
    vi.setSystemTime(new Date("2026-12-23T11:00:00Z"));
    later(1100);
    expect(document.querySelector(".part-countdown")).toBeNull();
  });

  it("leads on, and goes by the reader's clock when the page is an old copy", () => {
    kind("countdown", 2);
    expect(screen.getByRole("link", { name: "Continue" })).toHaveAttribute("href", "/launch");
    vi.setSystemTime(new Date("2026-12-22T10:00:00Z"));
    at("2027-12-23T11:00:00Z", { hide: true }, ["days"], true);
    expect(units()).toEqual([]);
  });
});

describe("words that change", () => {
  const now = () => [...document.querySelectorAll(".part-changing_text__words > span")].findIndex((one) => one.classList.contains("part-changing_text__now"));
  const typed = () => {
    const word = document.querySelector(".part-changing_text__now")!.textContent;
    return word.slice(0, word.length - (document.querySelector(".part-changing_text__rest")?.textContent.length ?? 0));
  };

  it("are typed letter by letter, round and round, until they are stopped", () => {
    kind("changing_text", 0);
    expect(screen.getByRole("heading", { level: 2 })).toHaveAccessibleName("Boats for fishing, sailing far, children and you");
    later(2600);
    expect([now(), typed()]).toEqual([1, ""]);
    later(200);
    expect(typed()).toBe("sa");
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    expect(typed()).toBe("sailing far");
    later(9000);
    expect(now()).toBe(1);
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    later(2600);
    expect(now()).toBe(2);
    later(3400);
    expect(now()).toBe(0);
  });

  it("stop at the last without a loop, begin again when asked, and do not move for who asks for less", () => {
    kind("changing_text", 1);
    later(2600);
    expect(now()).toBe(1);
    later(2600);
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(now()).toBe(0);
  });

  it("change whole where less motion is asked for, and only on request", () => {
    answers = () => true;
    kind("changing_text", 0);
    later(9000);
    expect(now()).toBe(0);
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    later(2600);
    expect([now(), typed()]).toEqual([1, "sailing far"]);
    expect(document.querySelector(".part-changing_text__words--typed")).toBeNull();
  });

  it("have no button when there is only one", () => {
    kind("changing_text", 2);
    expect(screen.queryByRole("button")).toBeNull();
    expect(document.querySelector("p")).toHaveTextContent("Alone");
  });
});

it("a part leans towards the mouse, not a finger, nor where less motion is asked for", async () => {
  const { unmount } = render(tree([{ part: "box", look: { tilts: true }, parts: [text("a")] }]));
  await act(async () => { await Promise.resolve(); });
  const part = document.querySelector<HTMLElement>(".tilts")!;
  part.getBoundingClientRect = () => new DOMRect(0, 0, 200, 100);
  const move = (pointerType: string, clientX: number, clientY: number) => {
    // jsdom has no pointer events of its own.
    const event = Object.assign(new MouseEvent("pointermove", { bubbles: true, clientX, clientY }), { pointerType });
    part.dispatchEvent(event);
    return part.style.rotate;
  };
  expect(move("touch", 200, 50)).toBe("");
  expect(move("mouse", 200, 50)).toMatch(/1(\.00)? 0 7(\.0)?deg$/);
  expect(move("mouse", 100, 50)).toBe("");
  move("mouse", 0, 0);
  part.dispatchEvent(new Event("pointerleave"));
  expect(part.style.rotate).toBe("");
  answers = () => true;
  expect(move("mouse", 200, 50)).toBe("");
  answers = () => false;
  move("mouse", 200, 50);
  unmount();
  expect(part.style.rotate).toBe("");
});

describe("parts that arrive", () => {
  const box = () => document.querySelector(".part-box")!;

  it("wait below the window and play as they come, or are left alone", async () => {
    height = 0;
    const { unmount } = kind("motion");
    await act(async () => { await Promise.resolve(); });
    later(50);
    expect(box()).toHaveClass("motion--waits");
    expect(document.querySelector("h2")).not.toHaveClass("motion--waits");
    act(() => { watched[0]!.arrives(); });
    expect(box()).toHaveClass("motion--now");
    expect(box()).not.toHaveClass("motion--waits");
    unmount();
    // Not on this screen, as the design says.
    answers = (query) => query === "(max-width: 767px)";
    kind("motion");
    await act(async () => { await Promise.resolve(); });
    later(50);
    expect(box()).not.toHaveClass("motion--waits");
  });

  it("that follow the scrolling stand still in windows of the site's own sizes, also when these change", async () => {
    render(tree([{ part: "box", look: { scroll: { follows: "slower", not_on: [{ max: 500 }] } }, parts: [text("a")] }]));
    await act(async () => { await Promise.resolve(); });
    expect(box()).not.toHaveClass("scrolls--still");
    answers = (query) => query === "(max-width: 500px)";
    fireEvent(window, new Event("resize"));
    expect(box()).toHaveClass("scrolls--still");
  });

  it("icons are drawn as they come into view, once or each time", async () => {
    height = 0;
    render(tree([{ part: "icon", icon: { name: "star" }, draws: { when: "seen" } }, { part: "icon", icon: { name: "sun" }, draws: { when: "seen", again: true } }]));
    await act(async () => { await Promise.resolve(); });
    later(50);
    const drawn = [...document.querySelectorAll(".draws")];
    expect(drawn.map((one) => one.classList.contains("draws--waits"))).toEqual([true, true]);
    act(() => { for (const { arrives } of [...watched]) { arrives(); } });
    expect(drawn.map((one) => one.classList.contains("draws--now"))).toEqual([true, true]);
    expect(document.querySelector(".draws--waits")).toBeNull();
    expect(document.querySelector(".draws path")).toHaveAttribute("pathLength", "1");
  });

  it("an icon is finished where less motion is asked for", async () => {
    answers = (query) => query.includes("reduced-motion");
    render(tree([{ part: "icon", icon: { name: "sun" }, draws: { when: "seen", again: true } }]));
    await act(async () => { await Promise.resolve(); });
    later(50);
    expect(document.querySelector(".draws--waits")).toBeNull();
  });

  it("are not touched any more when the page is left", () => {
    height = 0;
    render(tree([{ part: "box", look: { motion: { name: "rise", when: "seen", not_on: [{ min: 10, max: 20 }, {}] } }, parts: [text("a")] }]));
    answers = (query) => query === "all";
    const end = watchArrivals(document.body);
    end();
    expect(box()).toHaveClass("motion-not--");
  });
});
