import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { watchReadingPosition } from "./reading-position";

const visit = (name: "start" | "navigate", url = "/") =>
  document.dispatchEvent(new CustomEvent(`inertia:${name}`, { detail: { visit: {}, page: { url, props: {} } } }));
const drawn = () => new Promise((done) => setTimeout(done, 60));

type Drawn = [tag: string, text?: string, id?: string];

/** Draw `parts` as the server's answer does, in place of what was there. */
function fill(region: Element | null, parts: readonly Drawn[]): void {
  region?.replaceChildren(
    ...parts.map(([tag, text = "", id = ""]) => {
      const element = document.createElement(tag);
      element.textContent = text;
      element.id = id;
      return element;
    }),
  );
}

/** Follow the menu's link to `url`, which draws `parts`. */
function follow(url: string, parts: readonly Drawn[], focus = "#menu"): void {
  document.querySelector<HTMLElement>(focus)?.focus();
  visit("start");
  fill(document.getElementById("main"), parts);
  visit("navigate", url);
}

describe("the reading position", () => {
  let stop = () => {};
  afterEach(() => {
    stop();
  });
  beforeEach(() => {
    window.history.replaceState({}, "", "/admin");
    fill(document.body, [["button", "Jobs", "menu"], ["main"]]);
    const main = document.querySelector("main");
    main?.setAttribute("id", "main");
    main?.setAttribute("tabindex", "-1");
    fill(main, [["h1", "Dashboard"], ["button", "Delete", "row"]]);
    (document.activeElement as HTMLElement | null)?.blur();
    stop = watchReadingPosition();
  });

  it("is left alone when the first page is drawn", async () => {
    visit("navigate", "/admin");
    await drawn();
    expect(document.body).toHaveFocus();
  });

  it("goes to the start of another page, by the name of its heading", async () => {
    follow("/admin/jobs?state=dead", [["h1", "Jobs"]]);
    await drawn();
    const main = document.getElementById("main");
    expect(main).toHaveFocus();
    expect(main).toHaveAccessibleName("Jobs");
    follow("/admin/other", [["p", "No heading"]]);
    await drawn();
    expect(main).not.toHaveAttribute("aria-label");
  });

  it("stays where it is on the same page, unless what had it is gone", async () => {
    follow("/admin?offset=20", [["h1", "Dashboard"]]);
    await drawn();
    expect(document.getElementById("menu")).toHaveFocus();
    follow("/admin", [["h1", "Dashboard"], ["button", "Delete", "row"]]);
    follow("/admin", [["h1", "Dashboard"]], "#row");
    await drawn();
    expect(document.getElementById("main")).toHaveFocus();
  });

  it("stays where the page itself put it", async () => {
    follow("/admin/new", [["h1", "New"], ["input", "", "title"]]);
    document.getElementById("title")?.focus();
    await drawn();
    expect(document.getElementById("title")).toHaveFocus();
  });

  it("needs a main region", async () => {
    vi.spyOn(console, "error");
    document.getElementById("main")?.remove();
    visit("start");
    visit("navigate", "/elsewhere");
    await drawn();
    expect(document.body).toHaveFocus();
    expect(console.error).not.toHaveBeenCalled();
  });
});
