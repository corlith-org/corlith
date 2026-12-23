import axe from "axe-core";
import { renderToString } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { renderWithPage, setPage } from "../../test/harness";
import type { UiNode } from "../../types/ui-document";
import { UiDocumentView } from "../UiDocumentView";

const full: UiNode = {
  type: "quote",
  title: "Good work",
  text: "They came the same week.\nThe roof holds.",
  name: "Ada Fisher",
  detail: "Harbour Bakery\nexample.org",
  href: "https://example.org",
  source: "Shortened",
  picture: { src: "/files/1", alt: "" },
  rating: 4,
};
const view = (node: UiNode) => <UiDocumentView pluginId="shop" document={{ version: 1, title: "T", body: [node] }} />;

describe("a quotation", () => {
  it("keeps the words alone in the blockquote and the source in the caption", () => {
    const { container } = renderWithPage(view(full));
    const quote = container.querySelector("figure.ui-quote blockquote");
    expect(quote?.textContent).toBe("They came the same week.\nThe roof holds.");
    const caption = container.querySelector("figure.ui-quote figcaption");
    expect(caption).toHaveTextContent("Ada Fisher");
    expect(caption).toHaveTextContent("Shortened");
    expect(caption).toHaveTextContent("4 out of 5");
    const link = caption?.querySelector("a");
    expect(link).toHaveTextContent("Harbour Bakery");
    expect(link).toHaveAttribute("rel", "noopener noreferrer nofollow");
  });

  it("draws the portrait small, late and as decoration", () => {
    const { container } = renderWithPage(view(full));
    const img = container.querySelector("img");
    expect(img).toHaveAttribute("alt", "");
    expect(img).toHaveAttribute("loading", "lazy");
    expect(img).toHaveAttribute("width", "56");
    expect(img).toHaveAttribute("height", "56");
  });

  it("leaves no space for what it has not", () => {
    const { container } = renderWithPage(view({ type: "quote", text: "Fine.", name: "Sam", picture: { src: "https://elsewhere.example/a.png", alt: "" } }));
    expect(container.querySelector("img, a, .ui-rating, .ui-quote__title, .ui-quote__source")).toBeNull();
  });

  it("is text, never markup, and complete without scripts", () => {
    setPage({});
    const markup = renderToString(view({ type: "quote", text: "<b>bold</b>", name: "<i>x</i>" }));
    expect(markup).toContain("&lt;b&gt;bold&lt;/b&gt;");
    expect(markup).not.toContain("<i>x</i>");
  });

  it("has nothing axe objects to", async () => {
    const { container } = renderWithPage(view(full));
    const found = await axe.run(container, { rules: { "color-contrast": { enabled: false }, region: { enabled: false } } });
    expect(found.violations).toEqual([]);
  });
});
