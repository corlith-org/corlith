import axe from "axe-core";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { setPage } from "../../../test/harness";
import { EVERY_KIND, PARTS_CONTEXT, PICTURE, FILM, ROUND, TALL } from "../../../test/parts";
import type { RenderTree } from "../../../types/contract";
import type { ShownBehind, ShownDesignedPart } from "../../../types/design";
import { TABLE } from "../../../design/compile/compile";
import { RenderTreeView } from "../../RenderTree";
import { ANOTHER, chunk, icons, places, viewer } from "./chunk";
import { isDesigned, late, partsOf } from "./late";
import { addressKind } from "./drawing";
import { USUAL } from "./icons";
import { ICONS } from "./more-icons";
import { choices, room } from "./Picture";
import "./atHand";

const PLAIN = ["paragraph", "heading", "list", "quote", "code", "separator", "media", "embed", "columns", "group", "table"];
const KINDS = [...PLAIN.map((name) => ({ name, designed: false })), ...Object.keys(TABLE.kinds).filter((name) => ![...PLAIN, "page", "image", "file"].includes(name)).map((name) => ({ name, designed: true }))];

function tree(parts: ShownDesignedPart[], props = PARTS_CONTEXT) {
  const shown = { entity_type: "content", subtype: "article", id: "x", presentation: "full", items: [{ kind: "field", key: "body", field: "body", label: "Body", label_position: "none", multiple: false, values: [{ kind: "composition", parts }] }] };
  return <RenderTreeView tree={shown as unknown as RenderTree} context={props} />;
}

const play = vi.fn(() => Promise.resolve());
const pause = vi.fn();

beforeEach(() => {
  setPage({ layout: ROUND });
  play.mockClear();
  pause.mockClear();
  vi.spyOn(HTMLMediaElement.prototype, "play").mockImplementation(play);
  vi.spyOn(HTMLMediaElement.prototype, "pause").mockImplementation(pause);
  vi.stubGlobal("matchMedia", () => matching(false));
});

const matching = (matches: boolean) => ({ matches, addEventListener: () => undefined, removeEventListener: () => undefined });
/** What the browser answers, by what is in the question. */
const answers = (holds: (query: string) => boolean) => { vi.stubGlobal("matchMedia", (query: string) => matching(holds(query))); };
const behind = (layer: ShownBehind): ShownDesignedPart[] => [{ part: "box", look: { behind: [layer] }, parts: [] }];
const node = (file: string) => ({ kind: "image" as const, file, alt: "" });

describe("what moves behind a part", () => {
  const film = (more: object = {}) => behind({ film: { file: FILM, picture: node(PICTURE), ...more } });
  const video = () => document.querySelector("video");

  it("a film plays without sound over its picture, begins again, and stops when asked", () => {
    render(tree(film({ start: 2, end: 9 })));
    const element = video()!;
    expect(play).toHaveBeenCalledOnce();
    expect(element.muted).toBe(true);
    expect(element.closest("[aria-hidden]")).not.toBeNull();
    Object.defineProperty(element, "paused", { value: false });
    element.currentTime = 9;
    fireEvent.timeUpdate(element);
    expect(element.currentTime).toBe(2);
    fireEvent.play(element);
    pause.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    expect(pause).toHaveBeenCalledOnce();
    fireEvent.pause(element);
    element.currentTime = 9;
    play.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(element.currentTime).toBe(2);
    expect(play).toHaveBeenCalled();
  });

  it("a film that is shown once stays at its end", () => {
    render(tree(film({ loop: "no" })));
    play.mockClear();
    fireEvent.ended(video()!);
    expect(play).not.toHaveBeenCalled();
    expect(pause).toHaveBeenCalled();
  });

  it("stands still where less motion was asked for, until it is asked for", () => {
    answers((query) => query.includes("reduced-motion"));
    render(tree(film()));
    expect(video()).toBeNull();
    expect(document.querySelector("img")).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    expect(play).toHaveBeenCalled();
    expect(video()).not.toBeNull();
  });

  it("is only a picture on the screens it is not on", () => {
    answers((query) => query === "(max-width: 767px), (min-width: 1600px)");
    render(tree(film({ not_on: [{ max: 767 }, { min: 1600 }] })));
    expect(video()).toBeNull();
    expect(play).not.toHaveBeenCalled();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("without a picture shows the film's first one", () => {
    answers((query) => query.includes("reduced-motion"));
    render(tree(behind({ film: { file: FILM, start: 3 } })));
    expect(video()).toHaveAttribute("src", `/files/${FILM}#t=3`);
    expect(video()).toHaveAttribute("preload", "metadata");
    expect(play).not.toHaveBeenCalled();
  });

  it("pictures take turns, each fetched one ahead, and stop when asked", () => {
    vi.useFakeTimers();
    const files = [PICTURE, TALL, PICTURE, TALL].map(node);
    render(tree(behind({ slideshow: { nodes: files, every: 3000 } })));
    const all = () => [...document.querySelectorAll(".part-slides__one")];
    const now = () => all().findIndex((one) => one.classList.contains("part-slides__one--now"));
    expect([all().length, now()]).toEqual([2, 0]);
    act(() => { vi.advanceTimersByTime(3000); });
    expect([all().length, now()]).toEqual([3, 1]);
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    act(() => { vi.advanceTimersByTime(9000); });
    expect(now()).toBe(1);
    fireEvent.click(screen.getByRole("button", { name: "Play" }));
    act(() => { vi.advanceTimersByTime(9000); });
    expect([all().length, now()]).toEqual([4, 0]);
    vi.useRealTimers();
  });

  it("pictures stand still where less motion was asked for, and only the first is fetched", () => {
    vi.useFakeTimers();
    answers((query) => query.includes("reduced-motion"));
    render(tree(behind({ slideshow: { nodes: [node(PICTURE), node(TALL)], every: 3000 } })));
    act(() => { vi.advanceTimersByTime(9000); });
    expect(document.querySelectorAll("img")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Play" })).toBeInTheDocument();
    vi.useRealTimers();
  });

  it("a film that cannot be played leaves its picture and no button", () => {
    render(tree(film()));
    fireEvent.error(video()!);
    expect(document.querySelector("video, button")).toBeNull();
    expect(document.querySelector("img")).not.toBeNull();
  });

  it("files that are gone leave no button", () => {
    render(tree([...film(), ...behind({ slideshow: { nodes: [node(PICTURE), node(TALL)], every: 3000 } })], { ...PARTS_CONTEXT, media: {} }));
    expect(document.querySelector("img, video, button")).toBeNull();
  });
});

describe.each(Object.entries(EVERY_KIND))("%s", (_, parts) => {
  it("is taken over in the browser as the server drew it, without a style attribute", async () => {
    const errors = vi.spyOn(console, "error");
    const markup = renderToString(tree(parts));
    expect(markup).not.toMatch(/ style="|<script|autoplay/i);
    const root = document.createElement("div");
    document.body.append(root);
    root.append(document.createRange().createContextualFragment(markup));
    // As a browser does for the attribute, and jsdom does not.
    root.querySelectorAll("video[muted]").forEach((video) => ((video as HTMLVideoElement).muted = true));
    const first = root.querySelector(".composition");
    expect(first).not.toBeNull();
    const problem = vi.fn();
    const app = await act(async () => Promise.resolve(hydrateRoot(root, tree(parts), { onRecoverableError: problem })));
    expect(problem).not.toHaveBeenCalled();
    expect(errors).not.toHaveBeenCalled();
    expect(root.querySelector(".composition")).toBe(first);
    act(() => {
      app.unmount();
    });
    root.remove();
  });

  it("has no automated accessibility violations", async () => {
    const { container } = render(tree(parts));
    const { violations } = await axe.run(container, {
      runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"] },
      // Need layout, or a whole page: checked in `e2e/design-parts.spec.ts`.
      rules: { "color-contrast": { enabled: false }, "target-size": { enabled: false }, region: { enabled: false } },
    });
    expect(violations.map(({ id, nodes }) => `${id}: ${nodes.map((node) => node.html).join()}`)).toEqual([]);
  });
});

describe("the look of a part", () => {
  it("goes on its root element and on its areas", () => {
    const { container } = render(
      tree([
        { part: "heading", level: 0, runs: [{ text: "Not a heading" }], look: { class: "d-a s-b", anchor: "here" } },
        { part: "list", ordered: false, items: [[{ text: "One" }]], look: { areas: { entry: "d-entry" } } },
        { part: "paragraph", runs: [{ text: "Once" }], look: { class: "d-t", areas: { first_letter: "d-letter" } } },
        { part: "button", text: "Go", link: { href: "/go" }, icon: { name: "check" }, look: { class: "d-c", areas: { icon: "d-icon" } } },
        { part: "media", node: { kind: "image", file: PICTURE, alt: "A" }, look: { class: "d-m", areas: { picture: "d-p" } } },
      ]),
    );
    expect(container.querySelector("p#here.d-a.s-b")).toHaveTextContent("Not a heading");
    expect(container.querySelector("li.d-entry")).not.toBeNull();
    expect(container.querySelector("a.d-c > .d-icon svg")).not.toBeNull();
    expect(container.querySelector("figure.d-m > img.d-p")).not.toBeNull();
  });

  it("never makes a second main element", () => {
    const { container } = render(tree([{ part: "box", parts: [], look: { element: "main" } }, { part: "box", parts: [], look: { element: "aside", label: "More" } }]));
    expect(container.querySelector("main")).toBeNull();
    expect(screen.getByRole("complementary", { name: "More" })).toBeInTheDocument();
  });
});

describe("links of parts", () => {
  it.each([
    ["/about", "visit"],
    ["/files/abc", "plain"],
    ["#boats", "plain"],
    ["tel:+49(30)12-34", "plain"],
    ["mailto:a@example.org", "plain"],
    ["https://example.org/", "web"],
    ["javascript:alert(1)", null],
    ["//evil.example", null],
    ["tel:1;alert", null],
    ["#A b", null],
    ["data:text/html,x", null],
  ])("%s is %s", (href, kind) => {
    expect(addressKind(href)).toBe(kind);
  });

  it("say when they open a tab, carry what was chosen, and are words when the address is not allowed", () => {
    render(
      tree([
        { part: "button", text: "Shop", link: { href: "https://example.org/", new_tab: true, rel: ["nofollow", "sponsored"] } },
        { part: "button", text: "Bad", link: { href: "javascript:alert(1)" } },
      ]),
    );
    const shop = screen.getByRole("link", { name: "Shop (opens in a new tab)" });
    expect(shop).toHaveAttribute("rel", "noopener noreferrer nofollow sponsored");
    expect(shop).toHaveAttribute("target", "_blank");
    expect(screen.queryByRole("link", { name: "Bad" })).toBeNull();
    expect(screen.getByText("Bad")).toBeInTheDocument();
  });
});

describe("pictures", () => {
  const view = PARTS_CONTEXT.media[PICTURE]!;

  it("are offered in every size of the same proportions", () => {
    expect(choices(view, undefined, [1200, 800])).toBe(`/files/renditions/small/${PICTURE}?sig=abc 300w, /files/renditions/medium/${PICTURE}?sig=abc 600w, /files/${PICTURE} 1200w`);
    // A chosen rendition never brings the original, which may be very large.
    expect(choices(view, "small", [300, 200])).not.toContain("1200w");
    expect(choices(view, "square", [200, 200])).toBeUndefined();
    expect(choices({ ...view, rendition_sizes: undefined }, undefined, [1200, 800])).toBeUndefined();
  });

  it("may be others on small screens, with their own sizes and the same words", () => {
    const { container } = render(tree([{ part: "media", node: { kind: "image", file: PICTURE, alt: "The harbour" }, small: { node: { kind: "image", file: TALL, alt: "" }, max: 767 }, look: { areas: { picture: "a" } } }]));
    const other = container.querySelector("picture > source")!;
    expect(other).toHaveAttribute("media", "(max-width: 767px)");
    expect(other.getAttribute("srcset")).toContain(`/files/${TALL} 800w`);
    expect([other.getAttribute("width"), other.getAttribute("height")]).toEqual(["800", "1200"]);
    expect(screen.getByRole("img", { name: "The harbour" })).toHaveClass("a");
    // One that is gone, or is no picture, leaves the first alone.
    for (const file of [FILM, "0190b000-0000-7000-8000-0000000000ff"]) {
      const { container: without } = render(tree([{ part: "media", node: { kind: "image", file: PICTURE, alt: "" }, small: { node: { kind: "image", file, alt: "" }, max: 767 } }]));
      expect(without.querySelector("picture")).toBeNull();
      expect(without.querySelector("img")).not.toBeNull();
    }
  });

  it("are loaded in the turn their design says", () => {
    const media = (loads?: "first" | "late"): ShownDesignedPart => ({ part: "media", node: { kind: "image", file: PICTURE, alt: "" }, ...(loads && { look: { loads } }) });
    const { container } = render(tree([media("late"), media(), media("first")]));
    expect([...container.querySelectorAll("img")].map((one) => [one.getAttribute("loading"), one.getAttribute("fetchpriority")])).toEqual([["lazy", null], ["lazy", null], [null, "high"]]);
  });

  it("say how much room they have", () => {
    expect(room(300, {})).toBe("min(300px, 100vw)");
    expect(room(300, { share: 0.5 })).toBe("(min-width: 48rem) min(300px, 50vw), min(300px, 100vw)");
    expect(room(300, { share: 0.5, stretches: true, late: true })).toBe("auto, (min-width: 72rem) 36rem, 100vw");
  });

  it("of a designed page are loaded late but for the first, and always have a size", () => {
    const image: ShownDesignedPart = { part: "media", node: { kind: "image", file: PICTURE, alt: "A" }, look: {} };
    render(tree([image, { ...image, node: { ...image.node } }]));
    const [first, second] = screen.getAllByRole("img");
    expect(first).not.toHaveAttribute("loading");
    expect(second).toHaveAttribute("loading", "lazy");
    expect(second).toHaveAttribute("height", "800");
  });
});

describe("what scripts add", () => {
  it("opens pictures large, goes round them and closes", async () => {
    render(tree(EVERY_KIND.gallery!));
    fireEvent.click(screen.getByRole("link", { name: "Show larger: The harbour" }), { ctrlKey: true });
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.click(screen.getByRole("link", { name: "Show larger: The harbour" }));
    expect(await screen.findByRole("dialog", { name: "The harbour" })).toHaveTextContent("1 of 4");
    fireEvent.click(screen.getByRole("button", { name: "Previous" }));
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
    expect(screen.getByRole("dialog", { name: "A mast" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).toBeNull();
    });
  });

  it("starts a film by itself only where motion is welcome, muted, with a pause button", () => {
    const film: ShownDesignedPart[] = [{ part: "video", source: { file: FILM }, title: "Waves", plays_itself: true }];
    const { container, unmount } = render(tree(film));
    const video = container.querySelector("video")!;
    expect(video.muted).toBe(true);
    expect(play).toHaveBeenCalledOnce();
    fireEvent.play(video);
    fireEvent.click(screen.getByRole("button", { name: "Pause" }));
    expect(pause).toHaveBeenCalled();
    fireEvent.pause(video);
    expect(screen.queryByRole("button", { name: "Pause" })).toBeNull();
    unmount();
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    render(tree(film));
    expect(play).toHaveBeenCalledOnce();
  });

  it("a film that plays goes on in a corner when it is scrolled past, and is put back paused", () => {
    let tell: (entries: { isIntersecting: boolean }[]) => void = () => undefined;
    vi.stubGlobal("IntersectionObserver", class {
      constructor(told: typeof tell) { tell = told; }
      observe() { /* told below */ }
      disconnect() { /* nothing is kept */ }
    });
    const shows = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "showPopover", { configurable: true, value: shows });
    const { container } = render(tree([{ part: "video", source: { file: FILM }, title: "Waves", corner: true }]));
    const video = container.querySelector("video")!;
    fireEvent.play(video);
    act(() => { tell([{ isIntersecting: true }]); });
    expect(shows).not.toHaveBeenCalled();
    act(() => { tell([{ isIntersecting: false }]); });
    expect(shows).toHaveBeenCalledOnce();
    expect(screen.getByRole("group", { name: "Waves" })).toContainElement(video);
    fireEvent.click(screen.getByRole("button", { name: "Pause the video and put it back" }));
    expect(pause).toHaveBeenCalled();
    fireEvent.pause(video);
    expect(screen.queryByRole("group", { name: "Waves" })).toBeNull();
    expect(container.querySelector<HTMLElement>(".part-video")!.style.height).toBe("");
    Reflect.deleteProperty(HTMLElement.prototype, "showPopover");
  });

  it("copies code without the numbers of its lines, and marks it where the browser refuses", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { container } = render(tree([{ part: "code", text: "a\nb\n", file_name: "a.txt", numbers: true, copies: true }]));
    expect(container.querySelector(".part-code__numbers")).toHaveTextContent("1 2");
    expect(screen.getByRole("figure")).toHaveTextContent("a.txt");
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => { expect(screen.getByRole("status")).toHaveTextContent("Copied"); });
    expect(writeText).toHaveBeenCalledWith("a\nb\n");
    writeText.mockImplementation(() => Promise.reject(new Error("refused")));
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => { expect(screen.getByRole("status")).toHaveTextContent(/^Marked/); });
    expect(document.getSelection()?.toString()).toBe("a\nb\n");
    vi.stubGlobal("navigator", {});
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await waitFor(() => { expect(screen.getByRole("status")).toHaveTextContent(/^Marked/); });
    vi.unstubAllGlobals();
  });

  it("lets a notice be closed", () => {
    render(tree([{ part: "notice", tone: "warning", text: [{ text: "Wind" }], closes: true }]));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss message" }));
    expect(screen.queryByText("Wind")).toBeNull();
  });
});

describe("files that are not there", () => {
  it("leave nothing behind, and no error", () => {
    const { container } = render(tree(Object.values(EVERY_KIND).flat().filter(({ part }) => ["audio", "video", "gallery", "compare", "media"].includes(part)), { markup: {}, urls: {}, media: {} }));
    expect(container.querySelector("img, video, audio")).toBeNull();
  });
});

it("kinds of a later version keep the parts inside", () => {
  render(tree([{ part: "of_a_later_version" as "box", parts: [{ part: "paragraph", runs: [{ text: "Inside" }] }] }]));
  expect(screen.getByText("Inside")).toBeInTheDocument();
});

it("every icon is path data and nothing else", () => {
  for (const [name, path] of Object.entries(ICONS)) {
    expect(path, name).toMatch(/^M[MmLlHhVvCcSsAaZz0-9 .-]+$/);
  }
});

it("the icons of the second file are fetched when a page has one of them", () => {
  for (const name of Object.keys(ICONS)) {
    expect(ANOTHER.test(JSON.stringify({ part: "button", icon: { name } })), name).toBe(!(name in USUAL));
  }
});

describe("chunks", () => {
  it("are fetched before a page is drawn, and only those it needs", async () => {
    const [designed, pictures] = [late.designed, late.pictures];
    const loads = [vi.spyOn(places, "load"), vi.spyOn(icons, "load"), vi.spyOn(viewer, "load")];
    const asked = async (props: unknown) => {
      delete late.designed;
      delete late.pictures;
      loads.forEach((load) => load.mockClear());
      await partsOf(props, document);
      return ["pictures" in late, "designed" in late, ...loads.map((load) => load.mock.calls.length > 0)];
    };
    const [no, yes] = [false, true];
    const words = (run: object) => ({ parts: [{ part: "paragraph", runs: [{ text: "a", ...run }] }] });
    expect(await asked(undefined)).toEqual([no, no, no, no, no]);
    expect(await asked(words({ text: '"look":{ "part":"box" "colour":"', link: "/a", marks: ["strong"] }))).toEqual([no, no, no, no, no]);
    expect(await asked({ media: PARTS_CONTEXT.media })).toEqual([yes, no, no, no, no]);
    for (const run of [{ colour: "accent" }, { marks: ["raised"] }, { link: "tel:123" }, { link: "#here" }]) {
      expect(await asked(words(run))).toEqual([no, yes, no, no, no]);
    }
    expect(await asked({ parts: [{ part: "paragraph", runs: [], look: {} }] })).toEqual([no, yes, no, no, no]);
    const medium = { part: "media", node: { kind: "image", file: "a", alt: "" } };
    expect(await asked({ parts: [{ ...medium, small: { node: medium.node, max: 767 } }] })).toEqual([yes, yes, no, no, no]);
    expect(await asked({ parts: [{ ...medium, look: { loads: "first" } }] })).toEqual([yes, yes, no, no, no]);
    expect(await asked({ media: { a: { renditions: { small: "/files/a" } } } })).toEqual([no, no, no, no, no]);
    expect(await asked({ parts: EVERY_KIND.map })).toEqual([no, yes, yes, yes, no]);
    expect(await asked({ parts: EVERY_KIND.icon })).toEqual([no, yes, no, yes, no]);
    Object.assign(late, { designed, pictures });
  });

  it("are asked for by every kind of designed part, and by none of the others", () => {
    for (const { name, designed } of KINDS) {
      expect(isDesigned([{ part: name }]), name).toBe(designed);
    }
  });

  it("are asked for by a design of plain parts too, so that adding a box changes no heading", async () => {
    const node = { kind: "composition", parts: [{ part: "paragraph", runs: [{ text: "a" }] }], styles: { sheets: [], frame: "theme", hide_title: false } };
    expect(isDesigned(node.parts)).toBe(false);
    expect(isDesigned(node.parts, node.styles)).toBe(true);
    const { designed } = late;
    delete late.designed;
    await partsOf({ display: { fields: [{ values: [node] }] } }, document);
    expect(late.designed).toBeDefined();
    late.designed = designed;
  });

  it("come with the parts' stylesheet in the head, once, and wait for it", async () => {
    const sheet = Object.assign(document.createElement("link"), { rel: "stylesheet", href: "/build/assets/once.css" });
    sheet.dataset.precedence = "parts";
    document.body.append(sheet);
    const kept = () => document.head.querySelector('link[href="/build/assets/once.css"]');
    let ready = false;
    const first = partsOf({ parts: [{ part: "spacer" }] }, document).then(() => { ready = true; });
    await vi.waitFor(() => { expect(kept()).not.toBeNull(); });
    await new Promise((done) => setTimeout(done, 20));
    expect(ready).toBe(false);
    kept()?.dispatchEvent(new Event("load"));
    await first;
    await partsOf({ parts: [{ part: "spacer" }] }, document);
    expect(document.head.querySelectorAll('link[href="/build/assets/once.css"]')).toHaveLength(1);
    sheet.remove();
  });

  it("that cannot be reached are asked for again", async () => {
    const fetch = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue("module");
    const wanted = chunk<string>(fetch);
    await expect(wanted.load()).rejects.toThrow("offline");
    await expect(wanted.arrival()).resolves.toBe("module");
    expect(wanted.loaded).toBe("module");
  });
});
