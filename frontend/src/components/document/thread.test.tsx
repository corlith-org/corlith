import axe from "axe-core";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { renderWithPage, setPage } from "../../test/harness";
import type { UiEntry, UiNode } from "../../types/ui-document";
import { UiDocumentView } from "../UiDocumentView";

const answer: UiEntry = {
  name: "Mirela Foss",
  time: { at: "2027-01-02T03:04:05Z", show: "date_time" },
  detail: "Answer to Edda Brook",
  children: [{ type: "text", text: "Once a month." }],
};
const full: UiEntry = {
  name: "Edda Brook",
  href: "https://example.org",
  time: { at: "2027-01-02T03:04:05Z", show: "relative", href: "at/1" },
  mark: "Team",
  picture: { src: "/files/1", alt: "" },
  children: [{ type: "text", text: "How often?" }],
  actions: [
    { type: "button", text: "Answer", href: "at/1?answer=1", style: "secondary" },
    { type: "form", action: "vote", submit_label: "Helpful", quiet: true, fields: [{ name: "id", label: "id", input: { kind: "hidden", value: "1" } }] },
  ],
  opened: [{ type: "text", text: "Opened" }],
  answers: [answer],
  rest: { text: "2 more answers", href: "at/1?whole=1" },
};
const view = (...entries: UiEntry[]) => {
  const node: UiNode = { type: "thread", label: "Comments", entries };
  return <UiDocumentView pluginId="shop" document={{ version: 1, title: "T", body: [node] }} />;
};

describe("a thread", () => {
  it("is a list, with the answers as a list in the entry they belong to", () => {
    const { container } = renderWithPage(view(full, answer));
    const outer = container.querySelector("ul.ui-thread");
    expect(outer).toHaveAttribute("aria-label", "Comments");
    expect(outer?.children).toHaveLength(2);
    const inner = outer?.querySelectorAll("li > ul > li");
    expect(inner).toHaveLength(1);
    expect(inner?.[0]).toHaveTextContent("Answer to Edda Brook");
  });

  it("says just now for what was written less than a minute ago", () => {
    const at = new Date(Date.now() - 53_000).toISOString();
    const { container } = renderWithPage(view({ ...full, time: { at, show: "relative" } }));
    const time = container.querySelector(`time[datetime="${at}"]`);
    expect(time).toHaveTextContent("just now");
  });

  it("says who, when and what can be done", () => {
    const { container } = renderWithPage(view(full));
    const who = container.querySelector(".ui-post__who");
    expect(who).toHaveTextContent("Team");
    expect(who?.querySelector("strong a")).toHaveAttribute("rel", "noopener noreferrer nofollow ugc");
    const time = who?.querySelector('a[href="/plugins/shop/at/1"] time');
    expect(time).toHaveAttribute("datetime", "2027-01-02T03:04:05Z");
    const img = who?.querySelector("img");
    expect(img).toHaveAttribute("alt", "");
    expect(img).toHaveAttribute("loading", "lazy");
    const actions = container.querySelector(".ui-post__actions");
    expect(actions?.querySelector("a.btn")).toHaveTextContent("Answer");
    expect(actions?.querySelector("form button")).toHaveTextContent("Helpful");
    expect(container.querySelector('a[href="/plugins/shop/at/1?whole=1"]')).toHaveTextContent("2 more answers");
  });

  it("leaves no space for what it has not, and draws no picture of another site", () => {
    const { container } = renderWithPage(view({ name: "Sam", children: [], picture: { src: "https://elsewhere.example/a.png", alt: "" } }));
    expect(container.querySelector("img, a, time, .badge, .ui-post__actions, .ui-post__opened, .ui-post__answers")).toBeNull();
  });

  it("is complete without scripts, with the time in UTC, and never markup", () => {
    setPage({});
    const markup = renderToString(view({ ...full, name: "<b>x</b>" }));
    expect(markup).toContain("&lt;b&gt;x&lt;/b&gt;");
    expect(markup).toContain("UTC");
    expect(markup).toContain('action="/plugins/shop/vote"');
    expect(markup).toContain('method="post"');
  });

  it("stops at the deepest level the format has", () => {
    let entry: UiEntry = { name: "deepest", children: [] };
    for (let level = 0; level < 12; level++) {
      entry = { name: `level ${String(level)}`, children: [], answers: [entry] };
    }
    const { container } = renderWithPage(view(entry));
    expect(container.querySelectorAll("li")).toHaveLength(9);
  });

  it("has nothing axe objects to", async () => {
    const { container } = renderWithPage(view(full, answer));
    const found = await axe.run(container, { rules: { "color-contrast": { enabled: false }, region: { enabled: false } } });
    expect(found.violations).toEqual([]);
  });
});
