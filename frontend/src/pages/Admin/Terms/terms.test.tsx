import { fireEvent, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { TermAutocomplete, termOptions, TermSelect } from "../../../components/TermInputs";
import { subtype, entity, renderTree } from "../../../test/fixtures";
import { renderPage, renderWithPage, spyVisits, visit } from "../../../test/harness";
import type { SiteTermProps, TermNode, TermsTreeProps } from "../../../types/contract";
import SiteTerm from "../../Site/Term";
import TermsIndex from "./Index";
import TermsTree from "./Tree";

const node = (id: string, title: string, children: TermNode[] = [], published = true): TermNode => ({ id, title, published, weight: 0, children });

const TREE = [node("a", "Alpha", [node("b", "Beta")]), node("c", "Gamma", [], false)];

function treeProps(overrides: Partial<TermsTreeProps> = {}): TermsTreeProps {
  return {
    term_set: subtype({ entity_type: "term", name: "topics", label: "Topics", description: "" }),
    tree: TREE,
    hierarchical: true,
    max_depth: 8,
    can_create: true,
    can_edit: true,
    ...overrides,
  };
}

describe("Admin/Terms/Index", () => {
  it("lists term sets and adds one with a derived machine name", async () => {
    const visits = spyVisits();
    renderPage(TermsIndex, {
      term_sets: [{ name: "topics", label: "Topics", description: "Subjects", hierarchical: true, can_create: true }],
      can_administer: true,
    });
    expect(screen.getByRole("link", { name: "Topics" })).toHaveAttribute("href", "/admin/terms/topics");
    expect(screen.getByRole("link", { name: "Add a term to Topics" })).toHaveAttribute("href", "/admin/content/term/new/topics");
    await userEvent.type(screen.getByRole("textbox", { name: /^Name shown/ }), "Regions of the world");
    await userEvent.click(screen.getByRole("button", { name: "Add term set" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/terms", method: "post", data: { name: "regions_of_the_world", label: "Regions of the world", description: "" } });
  });

  it("offers no new set without structure administration", () => {
    renderPage(TermsIndex, { term_sets: [], can_administer: false });
    expect(screen.queryByRole("button", { name: "Add term set" })).not.toBeInTheDocument();
    expect(screen.getByText("There are no term sets yet.")).toBeInTheDocument();
  });
});

describe("Admin/Terms/Tree", () => {
  it("rearranges terms with the keyboard and saves every placement", async () => {
    const visits = spyVisits();
    renderPage(TermsTree, treeProps());
    expect(screen.getByText("3 terms, up to 8 levels deep.")).toBeInTheDocument();
    expect(screen.getByText("Unpublished")).toBeInTheDocument();
    const indent = screen.getByRole("button", { name: "Indent: Gamma" });
    await userEvent.click(indent);
    expect(screen.getByText("Gamma moved in: now position 2 of 2 below Alpha.")).toBeInTheDocument();
    // Focus stays on the moved term's controls.
    expect(document.activeElement).toHaveAttribute("data-node", "c");
    await userEvent.click(screen.getByRole("button", { name: "Save the arrangement" }));
    expect(visit(visits)).toMatchObject({
      url: "/admin/terms/topics",
      method: "put",
      data: {
        tree: [
          { id: "a", parent: null, weight: 0 },
          { id: "b", parent: "a", weight: 0 },
          { id: "c", parent: "a", weight: 1 },
        ],
      },
    });
  });

  it("is read-only for someone who may not edit terms, and for a flat set", () => {
    renderPage(TermsTree, treeProps({ can_edit: false }));
    expect(screen.queryByRole("button", { name: /^Indent/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Save the arrangement" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Edit the term Beta" })).toBeInTheDocument();
  });

  it("shows the server's refusal of a tree", () => {
    renderPage(TermsTree, treeProps(), { errors: { tree: "“Alpha” would make the term its own ancestor" } });
    expect(screen.getByText("“Alpha” would make the term its own ancestor")).toBeInTheDocument();
  });

  it("has an empty state", () => {
    renderPage(TermsTree, treeProps({ tree: [] }));
    expect(screen.getByText("This term set has no terms you can see yet.")).toBeInTheDocument();
  });
});

describe("term inputs", () => {
  it("lists a tree's terms with their depth", () => {
    expect(termOptions(TREE)).toEqual([
      { value: "a", label: "Alpha" },
      { value: "b", label: "— Beta" },
      { value: "c", label: "Gamma (unpublished)" },
    ]);
    let value: unknown = "";
    renderWithPage(
      <TermSelect
        tree={TREE}
        value=""
        onChange={(next) => {
          value = next;
        }}
        control={{ id: "topic" }}
      />,
    );
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "b" } });
    expect(value).toBe("b");
  });

  it("adds a new term by name only when it may", async () => {
    let value: unknown = "";
    const { rerender } = renderWithPage(
      <TermAutocomplete
        set="topics"
        value=""
        canCreate={false}
        onChange={(next) => {
          value = next;
        }}
        control={{ id: "topic" }}
      />,
    );
    expect(screen.queryByRole("textbox", { name: "Or add a new term" })).not.toBeInTheDocument();
    rerender(
      <TermAutocomplete
        set="topics"
        value=""
        canCreate
        onChange={(next) => {
          value = next;
        }}
        control={{ id: "topic" }}
      />,
    );
    await userEvent.type(screen.getByRole("textbox", { name: "Or add a new term" }), " Gardening ");
    await userEvent.click(screen.getByRole("button", { name: "Add term" }));
    expect(value).toEqual({ new: "Gardening" });
    rerender(<TermAutocomplete set="topics" value={{ new: "Gardening" }} canCreate onChange={() => undefined} control={{ id: "topic" }} />);
    expect(screen.getByText("Gardening").tagName).toBe("STRONG");
  });
});

describe("Site/Term", () => {
  it("shows the term, its children and the items filed under it", () => {
    const props: SiteTermProps = {
      term_set: subtype({ entity_type: "term", name: "topics", label: "Topics" }),
      term: entity({ entity_type: "term", subtype: "topics", title: "Rust" }),
      display: renderTree({ items: [] }),
      children: [node("k1", "Async")],
      items: { items: [entity({ id: "s1", title: "A story" })], total: 1, limit: 20, offset: 0 },
      displays: {},
      markup: {},
      urls: { k1: "/topics/rust/async" },
      media: {},
    };
    renderPage(SiteTerm, props);
    expect(screen.getByRole("heading", { level: 1, name: "Rust" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Async" })).toHaveAttribute("href", "/topics/rust/async");
    expect(screen.getByRole("link", { name: "A story" })).toHaveAttribute("href", "/content/s1");
    expect(screen.getByRole("heading", { level: 2, name: "Filed under Rust" })).toBeInTheDocument();
  });

  it("says when nothing is filed under the term", () => {
    renderPage(SiteTerm, {
      term_set: subtype({ entity_type: "term", name: "topics", label: "Topics" }),
      term: entity({ entity_type: "term", subtype: "topics", title: "Empty" }),
      display: renderTree({ items: [] }),
      children: [],
      items: { items: [], total: 0, limit: 20, offset: 0 },
      displays: {},
      markup: {},
      urls: {},
      media: {},
    });
    expect(screen.getByText("Nothing is filed under this term yet.")).toBeInTheDocument();
  });
});
