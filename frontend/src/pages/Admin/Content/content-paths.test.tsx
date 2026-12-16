import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { initialExtras, extrasPayload } from "../../../lib/content-extras";
import { subtype, entity, entryForm } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { ContentFormProps, MenuChoice } from "../../../types/contract";
import ContentForm from "./Form";

const MENUS: MenuChoice[] = [
  {
    name: "main",
    label: "Main menu",
    links: [
      { id: "about", title: "About", depth: 1 },
      { id: "team", title: "Team", depth: 2 },
      { id: "blog", title: "Blog", depth: 1 },
    ],
  },
  { name: "footer", label: "Footer menu", links: [{ id: "privacy", title: "Privacy", depth: 1 }] },
];

function props(overrides: Partial<ContentFormProps> = {}): ContentFormProps {
  return {
    subtype: subtype(),
    entity: entity(),
    entry_form: entryForm(),
    terms: {},
    text_formats: [],
    media: {},
    upload: null,
    path: { alias: "/hello-world", manual: false, pattern: "/news/{title}" },
    meta: { title: "", description: "", noindex: false },
    menus: MENUS,
    menu_link: null,
    ...overrides,
  } as ContentFormProps;
}

describe("Admin/Content/Form: address, metadata and menu", () => {
  it("shows no extra fieldsets when the server sends none", () => {
    renderPage(ContentForm, props({ path: null, meta: null, menus: null }));
    expect(screen.queryByRole("group", { name: "URL alias" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Page metadata" })).not.toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Add to menu" })).not.toBeInTheDocument();
  });

  it("leaves the payload unchanged when none apply", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props({ path: null, meta: null, menus: null }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const data = visit(visits).data as Record<string, unknown>;
    expect(data).not.toHaveProperty("path");
    expect(data).not.toHaveProperty("meta");
    expect(data).not.toHaveProperty("menu");
    expect(data).not.toHaveProperty("extras");
  });

  it("generates the alias from the pattern until it is set by hand", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props());
    const fieldset = screen.getByRole("group", { name: "URL alias" });
    const alias = within(fieldset).getByRole("textbox", { name: "Alias" });
    expect(alias).toBeDisabled();
    expect(alias).toHaveValue("/hello-world");
    expect(alias).toHaveAccessibleDescription("Generated from the pattern /news/{title}");
    await userEvent.click(within(fieldset).getByRole("checkbox", { name: "Set the alias by hand" }));
    expect(alias).toBeEnabled();
    expect(alias).toHaveAccessibleDescription(/Starts with \//);
    await userEvent.clear(alias);
    await userEvent.type(alias, "/e2e-about");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ path: { alias: "/e2e-about", manual: true } });
  });

  it("explains a content type without a pattern, and shows the alias error", () => {
    renderPage(ContentForm, props({ path: { alias: "", manual: false, pattern: "" } }), { errors: { "path.alias": "the alias is reserved" } });
    const alias = screen.getByRole("textbox", { name: "Alias" });
    expect(alias).toHaveAccessibleDescription(/no alias pattern/);
    expect(alias).toHaveAccessibleDescription(/the alias is reserved/);
  });

  it("edits the page metadata", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props({ meta: { title: "Old", description: "", noindex: false } }), {
      errors: { "meta.title": "too long", "meta.description": "too short" },
    });
    const fieldset = screen.getByRole("group", { name: "Page metadata" });
    expect(within(fieldset).getByRole("textbox", { name: "Page title" })).toHaveAccessibleDescription("too long");
    expect(within(fieldset).getByRole("textbox", { name: "Description" })).toHaveAccessibleDescription("too short");
    await userEvent.type(within(fieldset).getByRole("textbox", { name: "Page title" }), " title");
    await userEvent.type(within(fieldset).getByRole("textbox", { name: "Description" }), "About it");
    await userEvent.click(within(fieldset).getByRole("checkbox", { name: "Hide from search engines" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ meta: { title: "Old title", description: "About it", noindex: true } });
  });

  it("adds the item to a menu below a parent, defaulting the link text to the item's title", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props());
    const fieldset = screen.getByRole("group", { name: "Add to menu" });
    expect(within(fieldset).queryByRole("combobox", { name: "Menu" })).not.toBeInTheDocument();
    await userEvent.click(within(fieldset).getByRole("checkbox", { name: "Show in a menu" }));
    const parent = within(fieldset).getByRole("combobox", { name: "Parent link" });
    expect(within(parent).getAllByRole("option").map((option) => option.textContent.trim())).toEqual(["Top level", "About", "Team", "Blog"]);
    expect(within(parent).getByRole("option", { name: "Team" }).textContent).toBe("    Team");
    await userEvent.selectOptions(parent, "about");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ menu: { menu: "main", parent: "about", title: "Hello world" } });
    await userEvent.type(within(fieldset).getByRole("textbox", { name: "Link text" }), "Custom");
    await userEvent.selectOptions(within(fieldset).getByRole("combobox", { name: "Menu" }), "footer");
    expect(within(fieldset).getByRole("combobox", { name: "Parent link" })).toHaveValue("");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ menu: { menu: "footer", parent: null, title: "Custom" } });
  });

  it("removes the link when unchecked, and offers neither the link nor what is below it as its parent", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props({ menu_link: { menu: "main", id: "about", parent: null, title: "About" } }));
    const fieldset = screen.getByRole("group", { name: "Add to menu" });
    expect(within(fieldset).getByRole("checkbox", { name: "Show in a menu" })).toBeChecked();
    expect(within(fieldset).getByRole("textbox", { name: "Link text" })).toHaveValue("About");
    expect(within(within(fieldset).getByRole("combobox", { name: "Parent link" })).getAllByRole("option").map((option) => option.textContent.trim())).toEqual([
      "Top level",
      "Blog",
    ]);
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ menu: { menu: "main", parent: null, title: "About" } });
    await userEvent.click(within(fieldset).getByRole("checkbox", { name: "Show in a menu" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).toMatchObject({ menu: null });
  });

  it("omits menu when unchecked and there was no link, and shows its error", async () => {
    const visits = spyVisits();
    renderPage(ContentForm, props(), { errors: { menu: "the parent no longer exists" } });
    expect(screen.getByRole("group", { name: "Add to menu" })).toHaveAccessibleDescription("the parent no longer exists");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits).data).not.toHaveProperty("menu");
  });

  it("does not offer menus when there are none to choose from", () => {
    renderPage(ContentForm, props({ menus: [] }));
    expect(screen.queryByRole("group", { name: "Add to menu" })).not.toBeInTheDocument();
  });
});

describe("content extras", () => {
  it("builds the initial state and payload", () => {
    expect(initialExtras({ path: null, meta: null, menus: null, menu_link: null })).toEqual({ path: null, meta: null, menu: null });
    expect(initialExtras({ path: undefined, meta: undefined, menus: [], menu_link: undefined }).menu).toEqual({ enabled: false, menu: "", parent: "", title: "" });
    expect(extrasPayload({ path: null, meta: null, menu: null }, null, "T")).toEqual({});
    expect(extrasPayload({ path: null, meta: null, menu: { enabled: true, menu: "main", parent: "", title: "  " } }, null, " Item ")).toEqual({
      menu: { menu: "main", parent: null, title: "Item" },
    });
  });
});
