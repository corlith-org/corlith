import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ENTITY_ID, fileView, FILE_ID, renderTree } from "../test/fixtures";
import type { RenderContext, RenderField, RenderTree } from "../types/contract";
import { RenderTreeView } from "./RenderTree";

const EMPTY: RenderContext = { markup: {}, urls: {}, media: {} };

function field(values: RenderField["values"], extra: Partial<RenderField> = {}): RenderTree {
  return renderTree({
    items: [{ kind: "field", key: "field:f", field: "f", label: "F", label_position: "top", multiple: false, values, ...extra }],
  });
}

describe("RenderTreeView", () => {
  it("shows fields in order with their label placement", () => {
    render(<RenderTreeView tree={renderTree()} context={EMPTY} />);
    expect(screen.getByText("Body")).toHaveClass("rendered-field__label");
    expect(screen.getByText("Rating:")).toHaveClass("rendered-field__label--beside");
    expect(screen.getByText("Some text")).toHaveClass("prewrap");
  });

  it("puts screen-reader labels out of sight and leaves none-labels out", () => {
    render(
      <RenderTreeView
        tree={renderTree({
          items: [
            { kind: "field", key: "field:a", field: "a", label: "Hidden label", label_position: "screen_reader", multiple: false, values: [{ kind: "text", text: "A" }] },
            { kind: "field", key: "field:b", field: "b", label: "No label", label_position: "none", multiple: false, values: [{ kind: "text", text: "B" }] },
          ],
        })}
        context={EMPTY}
      />,
    );
    expect(screen.getByText("Hidden label:")).toHaveClass("visually-hidden");
    expect(screen.queryByText("No label")).not.toBeInTheDocument();
  });

  it("never renders text as markup, and markup only from the server's sanitised prop", () => {
    const key = `${ENTITY_ID}:body:0:full`;
    const { container } = render(
      <RenderTreeView
        tree={renderTree({
          items: [
            { kind: "field", key: "field:t", field: "t", label: "T", label_position: "top", multiple: false, values: [{ kind: "text", text: "<img src=x onerror=alert(1)>" }] },
            { kind: "field", key: "field:body", field: "body", label: "Body", label_position: "none", multiple: false, values: [{ kind: "markup", key, field: "body", index: 0 }] },
            { kind: "field", key: "field:fake", field: "fake", label: "Fake", label_position: "none", multiple: false, values: [{ kind: "markup", key: "toString", field: "fake", index: 0 }] },
          ],
        })}
        context={{ ...EMPTY, markup: { [key]: { safe_html: "<p><strong>Kept</strong></p>" } } }}
      />,
    );
    expect(screen.getByText("<img src=x onerror=alert(1)>")).toBeInTheDocument();
    expect(container.querySelector("img")).toBeNull();
    expect(screen.getByText("Kept").tagName).toBe("STRONG");
    // `toString` is no own property of the markup map: nothing is placed for it.
    expect(container.querySelectorAll(".formatted-text")).toHaveLength(1);
  });

  it("links only to web addresses and to the addresses the server sent", () => {
    render(
      <RenderTreeView
        tree={field([
          { kind: "link", href: "javascript:alert(1)", text: "Bad" },
          { kind: "link", href: "https://example.org/", text: "Good" },
          { kind: "item", entity_type: "term", id: "t1", title: "Rust", link: true },
          { kind: "item", entity_type: "term", id: "t2", title: "No address", link: true },
          { kind: "item", entity_type: "term", id: "t1", title: "Unlinked", link: false },
        ], { multiple: true })}
        context={{ ...EMPTY, urls: { t1: "/topics/rust" } }}
      />,
    );
    expect(screen.queryByRole("link", { name: "Bad" })).not.toBeInTheDocument();
    expect(screen.getByText("Bad")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Good" })).toHaveAttribute("rel", "noopener noreferrer nofollow");
    expect(screen.getByRole("link", { name: "Rust" })).toHaveAttribute("href", "/topics/rust");
    expect(screen.queryByRole("link", { name: "No address" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Unlinked" })).not.toBeInTheDocument();
    expect(screen.getAllByRole("listitem")).toHaveLength(5);
  });

  it("shows images in their rendition and files as downloads, from the media prop only", () => {
    const view = fileView({ renditions: { thumbnail: "/files/renditions/thumbnail/x?sig=1" } });
    render(
      <RenderTreeView
        tree={field([
          { kind: "image", file: FILE_ID, rendition: "thumbnail", alt: "A cat" },
          { kind: "image", file: "unknown", alt: "Missing" },
          { kind: "file", file: FILE_ID },
        ], { multiple: true })}
        context={{ ...EMPTY, media: { [FILE_ID]: view } }}
      />,
    );
    expect(screen.getByRole("img", { name: "A cat" })).toHaveAttribute("src", "/files/renditions/thumbnail/x?sig=1");
    expect(screen.queryByRole("img", { name: "Missing" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "photo.png" })).toHaveAttribute("download", "photo.png");
  });

  it("groups sections under a heading and shows notes as text", () => {
    render(
      <RenderTreeView
        tree={renderTree({
          items: [
            {
              kind: "section",
              key: "section:meta",
              label: "About",
              note: "Checked",
              items: [{ kind: "field", key: "field:a", field: "a", label: "A", label_position: "top", multiple: false, values: [{ kind: "code", text: "{}" }], emphasis: "strong" }],
            },
          ],
        })}
        context={EMPTY}
      />,
    );
    expect(screen.getByRole("region", { name: "About" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 2, name: "About" })).toBeInTheDocument();
    expect(screen.getByText("Checked")).toBeInTheDocument();
    expect(screen.getByText("{}").tagName).toBe("CODE");
  });

  it("renders nothing for an empty tree", () => {
    const { container } = render(<RenderTreeView tree={renderTree({ items: [] })} context={EMPTY} />);
    expect(container).toBeEmptyDOMElement();
  });
});
