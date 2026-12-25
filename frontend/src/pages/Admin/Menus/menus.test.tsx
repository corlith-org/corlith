import { router } from "@inertiajs/react";
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { MenuLinkInput, MenusFormProps, MenusIndexProps } from "../../../types/contract";
import MenusForm from "./Form";
import MenusIndex from "./Index";

describe("Admin/Menus/Index", () => {
  const props: MenusIndexProps = {
    menus: [
      { name: "main", label: "Main menu", links: 3, built_in: true },
      { name: "side", label: "Side menu", links: 0, built_in: false },
    ],
  };

  it("lists the menus; only custom ones can be deleted", () => {
    renderPage(MenusIndex, props);
    expect(document.title).toBe("Menus");
    expect(screen.getByRole("link", { name: "Main menu" })).toHaveAttribute("href", "/admin/menus/main");
    expect(screen.getByRole("link", { name: "Side menu" })).toHaveAttribute("href", "/admin/menus/side");
    expect(screen.getByText("Built in")).toBeInTheDocument();
    expect(screen.getByText("Custom")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Delete the menu Main menu" })).not.toBeInTheDocument();
  });

  it("deletes a custom menu after confirmation", async () => {
    const visits = spyVisits();
    renderPage(MenusIndex, props);
    await userEvent.click(screen.getByRole("button", { name: "Delete the menu Side menu" }));
    expect(visits).not.toHaveBeenCalled();
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/menus/side", method: "delete" });
  });

  it("creates a menu and shows errors", async () => {
    const visits = spyVisits();
    renderPage(MenusIndex, props, { errors: { name: "the name is taken" } });
    const form = screen.getByRole("form", { name: "Add a menu" });
    expect(within(form).getByRole("textbox", { name: /^Key/ })).toHaveAccessibleDescription(/the name is taken/);
    await userEvent.type(within(form).getByRole("textbox", { name: "Name shown" }), "Help");
    await userEvent.type(within(form).getByRole("textbox", { name: /^Key/ }), "help");
    await userEvent.click(within(form).getByRole("button", { name: "Add menu" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/menus", method: "post", data: { name: "help", label: "Help" } });
  });

  it("has an empty state", () => {
    renderPage(MenusIndex, { menus: [] });
    expect(screen.getByText("There are no menus.")).toBeInTheDocument();
  });
});

function link(id: string, title: string, children: MenuLinkInput[] = []): MenuLinkInput {
  return { id, title, target: { kind: "path", path: `/${id}` }, position: 9, enabled: true, children };
}

function formProps(overrides: Partial<MenusFormProps> = {}): MenusFormProps {
  return {
    menu_definition: { name: "main", label: "Main menu", links: [link("about", "About"), link("team", "Team"), link("contact", "Contact")] },
    limits: { max_depth: 3, max_links: 50 },
    items: {},
    ...overrides,
  };
}

const button = (name: string) => screen.getByRole("button", { name });

describe("Admin/Menus/Form", () => {
  it("shows the menu's links in a tree editor", () => {
    renderPage(MenusForm, formProps());
    expect(document.title).toBe("Menu: Main menu");
    expect(screen.getByRole("textbox", { name: /Name shown/ })).toHaveValue("Main menu");
    expect(screen.getByRole("group", { name: "Link About" })).toBeInTheDocument();
    expect(screen.getByText("3 of 50 links, up to 3 levels deep.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Back to the menus" })).toHaveAttribute("href", "/admin/menus");
  });

  it("names what a link by key leads to, and says when that is nothing the editor can see", async () => {
    const visits = spyVisits();
    const keyed = (id: string, kind: "item" | "term", name: string): MenuLinkInput => ({ ...link(id, ""), target: { kind, id: name } });
    const links = [keyed("a", "item", "key:page/about"), keyed("b", "term", "key:page/about"), keyed("c", "item", "key:page/secret")];
    const shown = { entity_type: "content" as const, title: "About us", path: "/about", published: true };
    renderPage(
      MenusForm,
      formProps({
        menu_definition: { name: "main", label: "Main menu", links },
        items: { "content/key:page/about": shown, "term/key:page/about": { ...shown, entity_type: "term", title: "About, the term" } },
      }),
    );
    expect(screen.getByText("Item: About us")).toBeInTheDocument();
    expect(screen.getByText(/About, the term/, { selector: ".menu-tree__target" })).toBeInTheDocument();
    expect(screen.getByText("Item: key:page/secret, which names nothing you can see")).toBeInTheDocument();
    await userEvent.click(button("Edit: About us"));
    expect(screen.getByText("About us", { selector: ".reference-picker__current strong" })).toBeInTheDocument();
    await userEvent.click(button("Save"));
    const saved = (visit(visits).data as { links: MenuLinkInput[] }).links;
    expect(saved.map((item) => item.target)).toEqual(links.map((item) => item.target));
  });

  it("saves the whole tree with each position set to its index among its siblings", async () => {
    const visits = spyVisits();
    renderPage(MenusForm, formProps());
    await userEvent.click(button("Move up: Contact"));
    await userEvent.click(button("Indent: Contact"));
    await userEvent.click(button("Move up: Team"));
    await userEvent.click(button("Save"));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/menus/main", method: "put" });
    const { label, links } = sent.data as { label: string; links: MenuLinkInput[] };
    expect(label).toBe("Main menu");
    expect(links.map((item) => [item.id, item.position])).toEqual([
      ["team", 0],
      ["about", 1],
    ]);
    expect(links[1]?.children.map((item) => [item.id, item.position])).toEqual([["contact", 0]]);
    expect(links[1]?.children[0]).toEqual({ id: "contact", title: "Contact", target: { kind: "path", path: "/contact" }, position: 0, enabled: true, children: [] });
  });

  it("saves a new name and a link added with a generated id", async () => {
    const visits = spyVisits();
    renderPage(MenusForm, formProps({ menu_definition: { name: "main", label: "Main menu", links: [link("link-2", "Two")] } }));
    const name = screen.getByRole("textbox", { name: /Name shown/ });
    await userEvent.clear(name);
    await userEvent.type(name, "Primary");
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links to" }), "url");
    await userEvent.type(screen.getByRole("textbox", { name: "Link text" }), "Docs");
    await userEvent.type(screen.getByRole("textbox", { name: "Web address" }), "https://example.org/");
    await userEvent.click(button("Add link"));
    await userEvent.click(button("Save"));
    const { label, links } = visit(visits).data as { label: string; links: MenuLinkInput[] };
    expect(label).toBe("Primary");
    expect(links.map((item) => [item.id, item.title, item.position])).toEqual([
      ["link-2", "Two", 0],
      ["link-3", "Docs", 1],
    ]);
  });

  it("says that a link just added is not saved, and asks before the page is left", async () => {
    renderPage(MenusForm, formProps());
    const unsaved = "These changes are not saved yet. Press Save to keep them.";
    expect(screen.queryByText(unsaved)).not.toBeInTheDocument();
    const closing = () => {
      const event = new Event("beforeunload", { cancelable: true });
      window.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(closing()).toBe(false);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links to" }), "url");
    await userEvent.type(screen.getByRole("textbox", { name: "Link text" }), "Docs");
    await userEvent.type(screen.getByRole("textbox", { name: "Web address" }), "https://example.org/");
    await userEvent.click(button("Add link"));
    expect(screen.getByText(unsaved)).toBeInTheDocument();
    expect(closing()).toBe(true);
    act(() => {
      router.visit("/admin/menus");
    });
    const dialog = await screen.findByRole("dialog", { name: "Leave without saving?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => {
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });
    act(() => {
      router.visit("/admin/menus");
    });
    const visits = spyVisits();
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Leave without saving" }));
    expect(visits.mock.calls[0]?.[0]).toMatchObject({ pathname: "/admin/menus" });
  });

  it("shows the errors of the menu, the tree and single links", () => {
    renderPage(MenusForm, formProps(), { errors: { label: "the name is empty", links: "too many links", "links.team": "the path is reserved" } });
    expect(screen.getByRole("textbox", { name: /Name shown/ })).toHaveAccessibleDescription("the name is empty");
    expect(screen.getByText("too many links")).toBeInTheDocument();
    expect(within(screen.getByRole("group", { name: "Link Team" })).getByRole("alert")).toHaveTextContent("the path is reserved");
  });

  it("labels item links by the item's title", () => {
    renderPage(
      MenusForm,
      formProps({
        menu_definition: { name: "main", label: "Main menu", links: [{ ...link("x", ""), target: { kind: "item", id: "i1" } }] },
        items: { i1: { entity_type: "content", title: "Hello item", path: "/hello", published: true } },
      }),
    );
    expect(screen.getByRole("group", { name: "Link Hello item" })).toBeInTheDocument();
    expect(screen.getByText("Item: Hello item")).toBeInTheDocument();
  });
});
