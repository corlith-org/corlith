import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ENTITY_ID, fileView, FILE_ID, renderTree } from "../test/fixtures";
import type { RenderContext, RenderTree, ShownPart } from "../types/contract";
import { RenderTreeView } from "./RenderTree";

function tree(parts: ShownPart[]): RenderTree {
  return renderTree({
    items: [{ kind: "field", key: "field:story", field: "story", label: "Story", label_position: "none", multiple: false, values: [{ kind: "composition", parts }] }],
  });
}

const CONTEXT: RenderContext = { markup: {}, urls: { [ENTITY_ID]: "/hello" }, media: { [FILE_ID]: fileView() } };

describe("compositions in a render tree", () => {
  it("render every kind of part with its own element, text always as text", () => {
    const { container } = render(
      <RenderTreeView
        tree={tree([
          { part: "heading", level: 1, runs: [{ text: "Title" }], anchor: "text-title" },
          { part: "paragraph", runs: [{ text: "<img src=x onerror=alert(1)>" }, { text: " bold", marks: ["strong", "emphasis"] }, { text: " code", marks: ["code"] }] },
          { part: "list", ordered: true, items: [[{ text: "one" }], [{ text: "two" }]] },
          { part: "quote", runs: [{ text: "Said" }], citation: "Someone" },
          { part: "code", text: "<script>alert(1)</script>", language: "html" },
          { part: "separator" },
          { part: "media", node: { kind: "image", file: FILE_ID, alt: "A picture" }, caption: [{ text: "Caption" }] },
          { part: "embed", node: { kind: "item", entity_type: "content", id: ENTITY_ID, title: "Hello item", link: true } },
          { part: "columns", columns: [[{ part: "paragraph", runs: [{ text: "Left" }] }], [{ part: "group", label: "Aside", parts: [{ part: "paragraph", runs: [{ text: "Right" }] }] }]] },
          { part: "table", header: true, rows: [[[{ text: "Head" }]], [[{ text: "Cell" }]]] },
        ])}
        context={CONTEXT}
      />,
    );
    // A level-1 heading part is shown as level 2: the page title is the only level 1.
    expect(screen.getByRole("heading", { level: 2, name: "Title" })).toHaveAttribute("id", "text-title");
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(container.querySelector("img[src='x'], script")).toBeNull();
    expect(container.querySelector("strong em, em strong")?.textContent).toBe(" bold");
    expect(container.querySelector("code")?.textContent).toBe(" code");
    expect(container.querySelectorAll("ol li")).toHaveLength(2);
    expect(screen.getByText("Someone").tagName).toBe("FIGCAPTION");
    expect(screen.getByText("<script>alert(1)</script>").closest("pre")).toHaveAttribute("data-language", "html");
    expect(container.querySelector("hr")).not.toBeNull();
    expect(screen.getByRole("img", { name: "A picture" })).toBeInTheDocument();
    expect(screen.getByText("Caption").tagName).toBe("FIGCAPTION");
    expect(screen.getByRole("link", { name: "Hello item" })).toHaveAttribute("href", "/hello");
    expect(screen.getByRole("region", { name: "Aside" })).toHaveTextContent("Right");
    expect(screen.getByRole("columnheader", { name: "Head" })).toBeInTheDocument();
    expect(screen.getByRole("cell", { name: "Cell" })).toBeInTheDocument();
  });

  it("link only addresses that pass the checks", () => {
    render(
      <RenderTreeView
        tree={tree([
          {
            part: "paragraph",
            runs: [
              { text: "safe", link: "https://example.com/" },
              { text: " site", link: "/about" },
              { text: " mail", link: "mailto:a@example.com" },
              { text: " evil", link: "javascript:alert(1)" },
              { text: " data", link: "data:text/html,x" },
              { text: " other", link: "//evil.example" },
            ],
          },
        ])}
        context={CONTEXT}
      />,
    );
    expect(screen.getByRole("link", { name: "safe" })).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(screen.getByRole("link", { name: "site" })).toHaveAttribute("href", "/about");
    expect(screen.getByRole("link", { name: "mail" })).toHaveAttribute("href", "mailto:a@example.com");
    for (const name of ["evil", "data", "other"]) {
      expect(screen.queryByRole("link", { name })).toBeNull();
    }
    // The text stays, as text.
    expect(document.querySelector(".composition__paragraph")).toHaveTextContent("safe site mail evil data other");
  });
});
