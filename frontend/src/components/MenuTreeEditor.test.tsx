import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type SubmitEvent } from "react";
import { describe, expect, it, vi } from "vitest";
import type { MenuLinkInput } from "../types/contract";
import { MenuTreeEditor } from "./MenuTreeEditor";

function link(id: string, title: string, children: MenuLinkInput[] = [], extra: Partial<MenuLinkInput> = {}): MenuLinkInput {
  return { id, title, target: { kind: "path", path: `/${id}` }, position: 0, enabled: true, children, ...extra };
}

const ITEMS = {
  "item-1": { entity_type: "content" as const, title: "Hello item", path: "/hello", published: true },
  "term-1": { entity_type: "term" as const, title: "Weather", path: "/topics/weather", published: true },
};

function Harness({
  initial,
  maxDepth = 3,
  maxLinks = 20,
  errors = {},
  onTree,
}: {
  initial: MenuLinkInput[];
  maxDepth?: number;
  maxLinks?: number;
  errors?: Record<string, string>;
  onTree?: (links: MenuLinkInput[]) => void;
}) {
  const [links, setLinks] = useState(initial);
  return (
    <MenuTreeEditor
      links={links}
      maxDepth={maxDepth}
      maxLinks={maxLinks}
      items={ITEMS}
      errors={errors}
      onChange={(next) => {
        setLinks(next);
        onTree?.(next);
      }}
    />
  );
}

const button = (name: string) => screen.getByRole("button", { name });

describe("MenuTreeEditor", () => {
  it("lists the links as nested lists with accessible buttons", () => {
    render(<Harness initial={[link("about", "About", [link("team", "Team")]), link("contact", "Contact")]} />);
    const about = screen.getByRole("group", { name: "Link About" });
    expect(within(about).getByText("Page: /about")).toBeInTheDocument();
    expect(button("Move up: About")).toBeDisabled();
    expect(button("Move down: About")).toBeEnabled();
    expect(button("Indent: About")).toBeDisabled();
    expect(button("Outdent: About")).toBeDisabled();
    expect(button("Outdent: Team")).toBeEnabled();
    expect(button("Move down: Team")).toBeDisabled();
    expect(button("Move up: Contact")).toBeEnabled();
    expect(screen.getByText("3 of 20 links, up to 3 levels deep.")).toBeInTheDocument();
  });

  it("moves with the keyboard, keeps focus on the pressed button and announces the move", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    render(<Harness initial={[link("a", "Alpha"), link("b", "Beta"), link("c", "Gamma")]} onTree={onTree} />);
    const down = button("Move down: Alpha");
    down.focus();
    await userEvent.keyboard("{Enter}");
    expect(button("Move down: Alpha")).toHaveFocus();
    expect(onTree.mock.lastCall?.[0].map((item) => item.id)).toEqual(["b", "a", "c"]);
    expect(screen.getByText(/Alpha moved down: now position 2 of 3 at the top level\./)).toBeInTheDocument();
    await userEvent.keyboard("{Enter}");
    expect(onTree.mock.lastCall?.[0].map((item) => item.id)).toEqual(["b", "c", "a"]);
    // Alpha is last: "Move down" is disabled now, so focus goes to another button of the same link.
    expect(button("Move down: Alpha")).toBeDisabled();
    expect(button("Move up: Alpha")).toHaveFocus();
  });

  it("indents and outdents, keeping focus although the link is a new element", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    render(<Harness initial={[link("a", "Alpha"), link("b", "Beta")]} onTree={onTree} />);
    await userEvent.click(button("Indent: Beta"));
    expect(onTree.mock.lastCall?.[0]).toMatchObject([{ id: "a", children: [{ id: "b" }] }]);
    expect(screen.getByText(/Beta moved in: now position 1 of 1 below Alpha\./)).toBeInTheDocument();
    expect(button("Indent: Beta")).toBeDisabled();
    expect(button("Outdent: Beta")).toHaveFocus();
    await userEvent.click(button("Outdent: Beta"));
    expect(onTree.mock.lastCall?.[0].map((item) => item.id)).toEqual(["a", "b"]);
    expect(screen.getByText(/Beta moved out: now position 2 of 2 at the top level\./)).toBeInTheDocument();
  });

  it("stops indenting at the deepest level", async () => {
    render(<Harness initial={[link("a", "Alpha"), link("b", "Beta"), link("c", "Gamma")]} maxDepth={2} />);
    await userEvent.click(button("Indent: Beta"));
    await userEvent.click(button("Indent: Gamma"));
    expect(button("Indent: Gamma")).toBeDisabled();
    expect(button("Outdent: Gamma")).toBeEnabled();
  });

  it("edits a link in place", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    render(<Harness initial={[link("a", "Alpha")]} onTree={onTree} />);
    await userEvent.click(button("Edit: Alpha"));
    expect(button("Edit: Alpha")).toHaveAttribute("aria-expanded", "true");
    const title = screen.getAllByRole("textbox", { name: "Link text" })[0] as HTMLElement;
    await userEvent.clear(title);
    await userEvent.type(title, "Omega");
    expect(onTree.mock.lastCall?.[0][0]).toMatchObject({ id: "a", title: "Omega" });
    await userEvent.click(screen.getAllByRole("checkbox", { name: "Show this link" })[0] as HTMLElement);
    expect(onTree.mock.lastCall?.[0][0]?.enabled).toBe(false);
    expect(screen.getByText("Hidden")).toBeInTheDocument();
    await userEvent.selectOptions(screen.getAllByRole("combobox", { name: "Links to" })[0] as HTMLElement, "url");
    await userEvent.type(screen.getByRole("textbox", { name: "Web address" }), "https://example.com/");
    expect(onTree.mock.lastCall?.[0][0]?.target).toEqual({ kind: "url", url: "https://example.com/" });
    await userEvent.click(button("Edit: Omega"));
    expect(screen.queryByRole("textbox", { name: "Web address" })).not.toBeInTheDocument();
  });

  it("removes a link, asking first when links are below it", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    render(<Harness initial={[link("a", "Alpha", [link("a1", "Child")]), link("b", "Beta")]} onTree={onTree} />);
    await userEvent.click(button("Remove: Beta"));
    expect(onTree.mock.lastCall?.[0].map((item) => item.id)).toEqual(["a"]);
    expect(screen.getByText("Beta removed.")).toBeInTheDocument();
    await userEvent.click(button("Remove: Alpha"));
    expect(onTree).toHaveBeenCalledTimes(1);
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
    expect(onTree.mock.lastCall?.[0]).toEqual([]);
    expect(screen.getByText("This menu has no links yet.")).toBeInTheDocument();
  });

  it("adds links with generated ids", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    render(<Harness initial={[link("link-3", "Existing")]} onTree={onTree} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links to" }), "path");
    expect(screen.getByRole("button", { name: "Add link" })).toBeDisabled();
    await userEvent.type(screen.getByRole("textbox", { name: "Path" }), "/news");
    expect(screen.getByRole("button", { name: "Add link" })).toBeDisabled();
    await userEvent.type(screen.getByRole("textbox", { name: "Link text" }), "News");
    await userEvent.keyboard("{Enter}");
    await userEvent.click(screen.getByRole("button", { name: "Add link" }));
    expect(onTree.mock.lastCall?.[0]).toMatchObject([{ id: "link-3" }, { id: "link-4", title: "News", target: { kind: "path", path: "/news" }, enabled: true }]);
    expect(screen.getByText("News added at the end of the top level.")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Link text" })).toHaveValue("");
  });

  it("adds an item link chosen with the reference picker, using the item's title when none is typed", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    const found = { id: "item-9", title: "Found item", subtype: "article", published: true };
    vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify({ items: [found] }), { status: 200 }));
    render(<Harness initial={[]} onTree={onTree} />);
    await userEvent.type(screen.getByRole("searchbox"), "Found");
    await userEvent.click(await screen.findByRole("button", { name: "Found item" }));
    await userEvent.click(screen.getByRole("button", { name: "Add link" }));
    expect(onTree.mock.lastCall?.[0][0]).toMatchObject({ id: "link-1", title: "", target: { kind: "item", id: "item-9" } });
  });

  it("adds a term link chosen with the term picker", async () => {
    const onTree = vi.fn<(links: MenuLinkInput[]) => void>();
    const found = { id: "term-9", title: "Rust", subtype: "topics", published: true };
    const fetched = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify({ items: [found] }), { status: 200 }));
    render(<Harness initial={[]} onTree={onTree} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links to" }), "term");
    expect(screen.getByRole("textbox", { name: "Link text" })).toHaveAccessibleDescription("Leave empty to show the title of the item or term.");
    await userEvent.type(screen.getByRole("searchbox"), "Rust");
    await userEvent.click(await screen.findByRole("button", { name: "Rust" }));
    const asked = fetched.mock.calls.map(([input]) => (typeof input === "string" ? input : input instanceof URL ? input.href : input.url));
    expect(asked.some((url) => url.includes("term"))).toBe(true);
    await userEvent.click(screen.getByRole("button", { name: "Add link" }));
    expect(onTree.mock.lastCall?.[0][0]).toMatchObject({ id: "link-1", title: "", target: { kind: "term", id: "term-9" } });
  });

  it("labels term links by the term's title", () => {
    render(
      <Harness
        initial={[
          link("a", "", [], { target: { kind: "term", id: "term-1" } }),
          link("b", "Hidden", [], { target: { kind: "term", id: "gone" } }),
          link("c", "Unchosen", [], { target: { kind: "term", id: "" } }),
        ]}
      />,
    );
    expect(screen.getByText("Term: Weather")).toBeInTheDocument();
    expect(screen.getByText("Term: an item you cannot see, or a missing one")).toBeInTheDocument();
    expect(screen.getByText("No term chosen")).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Link Weather" })).toBeInTheDocument();
  });

  it("does not add past the link limit", async () => {
    render(<Harness initial={[link("a", "Alpha")]} maxLinks={1} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links to" }), "url");
    await userEvent.type(screen.getByRole("textbox", { name: "Link text" }), "X");
    await userEvent.type(screen.getByRole("textbox", { name: "Web address" }), "https://example.com");
    expect(screen.getByRole("button", { name: "Add link" })).toBeDisabled();
  });

  it("shows the error of a link beside it, labels item links and keeps Enter from submitting the form", async () => {
    const submitted = vi.fn((event: SubmitEvent<HTMLFormElement>) => {
      event.preventDefault();
    });
    render(
      <form onSubmit={submitted}>
        <Harness
          initial={[link("a", "", [], { target: { kind: "item", id: "item-1" } }), link("b", "Beta", [], { target: { kind: "item", id: "gone" } })]}
          errors={{ "links.b": "The title is too long." }}
        />
      </form>,
    );
    expect(screen.getByText("Item: Hello item")).toBeInTheDocument();
    expect(screen.getByText("Item: an item you cannot see, or a missing one")).toBeInTheDocument();
    expect(within(screen.getByRole("group", { name: "Link Beta" })).getByRole("alert")).toHaveTextContent("The title is too long.");
    expect(screen.getByRole("group", { name: "Link Hello item" })).toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: "Link text" }), "x{Enter}");
    expect(submitted).not.toHaveBeenCalled();
  });

  it("describes a link with no title and no item", () => {
    render(<Harness initial={[link("a", "", [], { target: { kind: "url", url: "https://example.com" } })]} />);
    expect(screen.getByText("Address: https://example.com")).toBeInTheDocument();
    expect(button("Move up: Untitled link")).toBeInTheDocument();
  });
});
