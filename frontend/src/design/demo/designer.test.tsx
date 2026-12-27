/** The designer as the demo sets it up, on the demo's own page and with the demo's own answers. */
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import DesignEdit from "../../pages/Admin/Design/Edit";
import { setUploader } from "../../lib/upload";
import { loadCanvas, type TestCanvas } from "../../test/canvas";
import { renderWithPage } from "../../test/harness";
import { TrialProvider } from "../trial";
import { shutOff } from "./answers";
import { KEPT_AS, Keeper } from "./keep";
import { START_URL } from "./links";
import { Failed, Rescue, trialOf } from "./parts";
import { demoProps, ITEM, SHARED } from "./props";
import { samplePage } from "./sample";

const OWN = new URL("https://example.org/page-designer/try/");
const network = vi.fn(() => Promise.resolve(new Response("", { status: 404 })));
const again = vi.fn();

beforeEach(() => {
  window.localStorage.clear();
});
afterEach(() => {
  expect(network).not.toHaveBeenCalled();
  setUploader();
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

function open(keeper = new Keeper(), saveAfter = 0): TestCanvas {
  const view = { fetch: network, navigator: {} } as unknown as Window & typeof globalThis;
  shutOff(view, ITEM, keeper, OWN);
  vi.stubGlobal("fetch", view.fetch.bind(view));
  const props = demoProps(keeper.read()?.value ?? samplePage(), { tokens: "/tokens.css", theme: "/theme.css" }, OWN.href);
  renderWithPage(
    <TrialProvider value={{ title: "Try it", back: { href: "/page-designer", label: "Back to corlith.org" }, saveAfter, ...trialOf(keeper, again) }}>
      <DesignEdit {...props} />
    </TrialProvider>,
    { ...SHARED, ...props },
  );
  return loadCanvas();
}
const key = (canvas: TestCanvas, name: string, more: object = {}) => {
  fireEvent.keyDown(canvas.stop(), { key: name, ...more });
};
const kept = () => JSON.parse(window.localStorage.getItem(KEPT_AS) ?? "null") as { value: unknown } | null;

describe("the designer without a site", () => {
  it("has one way on in the place of all that needs a site", () => {
    open();
    expect(document.title).toBe("Try it");
    expect(screen.getByText("Go on, change it.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Start your own site" })).toHaveAttribute("href", START_URL);
    expect(screen.getByRole("link", { name: "Back to corlith.org" })).toHaveAttribute("href", "/page-designer");
    for (const name of ["Publish", "Preview", "History", "More ways to save"]) {
      expect(screen.queryByRole("button", { name }), name).toBeNull();
    }
    fireEvent.click(screen.getByRole("button", { name: "Close this hint" }));
    expect(screen.queryByText("Go on, change it.")).toBeNull();
  });

  it("keeps a change in this browser, and has it again the next time", async () => {
    const canvas = open();
    const before = canvas.ids();
    key(canvas, "End");
    key(canvas, "Delete");
    const after = canvas.ids();
    expect(after.length).toBeLessThan(before.length);
    expect(await screen.findAllByText("Kept in this browser")).not.toHaveLength(0);
    cleanup();
    expect(open().ids()).toEqual(after);
  });

  it("keeps the last change of who leaves at once, and asks them nothing", async () => {
    const canvas = open(new Keeper(), 60_000);
    key(canvas, "End");
    key(canvas, "Delete");
    const leaving = new Event("beforeunload", { cancelable: true });
    act(() => {
      window.dispatchEvent(leaving);
      window.dispatchEvent(new Event("pagehide"));
    });
    expect(leaving.defaultPrevented).toBe(false);
    // Promises alone are waited for, as a browser does after a listener: no timer runs once the page goes.
    for (let turn = 0; turn < 20; turn += 1) {
      await Promise.resolve();
    }
    expect(kept()).not.toBeNull();
    await screen.findAllByText("Kept in this browser");
  });

  it("says so where the browser stores nothing, and works on", async () => {
    const canvas = open(new Keeper(null));
    key(canvas, "End");
    key(canvas, "Delete");
    expect(await screen.findAllByText("Not kept: this browser stores nothing")).not.toHaveLength(0);
  });

  it("starts again only once that is confirmed", () => {
    open();
    fireEvent.click(screen.getByRole("button", { name: "Start again" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(again).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Start again" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Start again" }));
    expect(again).toHaveBeenCalledOnce();
  });

  it("offers the drawings and no file of the visitor, dropped ones neither", async () => {
    const canvas = open();
    const paste = new Event("paste", { bubbles: true, cancelable: true });
    Object.assign(paste, { clipboardData: { files: [new File(["x"], "holiday.jpg", { type: "image/jpeg" })], items: [], types: ["Files"], getData: () => "" } });
    act(() => { canvas.stop().dispatchEvent(paste); });
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByText(/Your own pictures come with your own site/)).toBeInTheDocument();
    expect(within(dialog).queryByText("holiday.jpg")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Choose from the media library" }));
    await waitFor(() => { expect(document.querySelectorAll(".design-files li").length).toBeGreaterThan(3); });
    expect(document.querySelector("input[type=file]")).toBeNull();
  });
});

describe("a designer that fails", () => {
  it("leaves the visitor a way to the first page", () => {
    vi.spyOn(console, "error").mockImplementation(() => undefined);
    const Broken = () => { throw new Error("broken"); };
    renderWithPage(<Rescue fallback={<Failed again={again} />}><Broken /></Rescue>);
    expect(screen.getByRole("alert")).toHaveTextContent("That did not work");
    fireEvent.click(screen.getByRole("button", { name: "Start again" }));
    expect(again).toHaveBeenCalledOnce();
    vi.mocked(console.error).mockRestore();
  });
});
