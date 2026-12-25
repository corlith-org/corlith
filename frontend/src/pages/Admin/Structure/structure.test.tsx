import { fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { subtype, field } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import StructureForm from "./Form";
import StructureIndex from "./Index";

const FIELD_TYPES = [
  { name: "text", label: "Text" },
  { name: "list", label: "List" },
];

describe("Admin/Structure/Index", () => {
  it("lists subtypes per entity type and deletes after confirmation", async () => {
    const visits = spyVisits();
    renderPage(StructureIndex, {
      entity_types: [
        { name: "content", label: "Content", subtypes: [subtype()] },
        { name: "term", label: "Term", subtypes: [] },
      ],
    });
    expect(document.title).toBe("Structure");
    expect(screen.getByRole("link", { name: "Article" })).toHaveAttribute("href", "/admin/structure/content/article/edit");
    const add = screen.getByRole("link", { name: "Add Content subtype" });
    expect(add).toHaveAttribute("href", "/admin/structure/content/new");
    // Label in name (WCAG 2.5.3): the visible text is the accessible name.
    expect(add).toHaveTextContent(/^Add Content subtype$/);
    expect(add).not.toHaveAttribute("aria-label");
    expect(screen.getByText("No Term subtypes yet.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Delete Article" }));
    await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/structure/content/article", method: "delete" });
  });
});

describe("Admin/Structure/Index, a site whose pages cannot be designed", () => {
  const name = "Add “Designed page”";
  const page = (fields: ReturnType<typeof field>[]) => ({ entity_types: [{ name: "content", label: "Content", subtypes: [subtype({ fields })] }, { name: "term", label: "Term", subtypes: [] }] });

  it("adds the type in one press, and offers it only while there is none", async () => {
    const visits = spyVisits();
    const { unmount } = renderPage(StructureIndex, page([field({ name: "body", field_type: "composition", settings: {} })]));
    const add = screen.getByRole("button", { name });
    expect(add).toHaveAccessibleDescription(/No content type here can be designed yet/);
    await userEvent.click(add);
    expect(visit(visits)).toMatchObject({ url: "/admin/structure/designed-page", method: "post" });
    unmount();
    renderPage(StructureIndex, page([field({ name: "body", field_type: "composition", settings: { design: true } })]));
    expect(screen.queryByRole("button", { name })).toBeNull();
  });
});

describe("Admin/Structure/Form", () => {
  it("creates a subtype with fields, deriving keys", async () => {
    const visits = spyVisits();
    renderPage(StructureForm, { entity_type: "content", subtype: null, field_types: FIELD_TYPES });
    expect(document.title).toBe("Add Content subtype");
    await userEvent.type(screen.getByRole("textbox", { name: /^Name/ }), "Blog post");
    expect(screen.getAllByRole("textbox", { name: /^Key/ })[0]!).toHaveValue("blog_post");
    fireEvent.change(screen.getByRole("textbox", { name: "Description" }), { target: { value: "Posts." } });
    await userEvent.click(screen.getByRole("button", { name: "Add field" }));
    const item = within(screen.getAllByRole("listitem")[0]!);
    await userEvent.type(item.getByRole("textbox", { name: /^Label/ }), "Colour");
    await userEvent.selectOptions(item.getByRole("combobox", { name: /Type/ }), "list");
    fireEvent.change(item.getByRole("textbox", { name: /Allowed values/ }), { target: { value: " red\n\ngreen " } });
    await userEvent.click(screen.getByRole("button", { name: "Save subtype" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/structure/content", method: "post" });
    expect(sent.data).toEqual({
      entity_type: "content",
      name: "blog_post",
      label: "Blog post",
      description: "Posts.",
      fields: [
        {
          name: "colour",
          label: "Colour",
          description: "",
          field_type: "list",
          required: false,
          cardinality: 1,
          settings: { allowed_values: ["red", "green"] },
        },
      ],
    });
  });

  it("stops deriving the key once edited", async () => {
    renderPage(StructureForm, { entity_type: "content", subtype: null, field_types: FIELD_TYPES });
    fireEvent.change(screen.getAllByRole("textbox", { name: /^Key/ })[0]!, { target: { value: "custom" } });
    await userEvent.type(screen.getByRole("textbox", { name: /^Name/ }), "Other");
    expect(screen.getAllByRole("textbox", { name: /^Key/ })[0]!).toHaveValue("custom");
  });

  it("edits an existing subtype with a fixed key", async () => {
    const visits = spyVisits();
    renderPage(
      StructureForm,
      { entity_type: "content", subtype: subtype({ fields: [field({ name: "body", label: "Body", settings: { max_length: 50 } })] }), field_types: FIELD_TYPES },
      { errors: { label: "Label taken." } },
    );
    expect(document.title).toBe("Edit Article");
    expect(screen.getAllByRole("textbox", { name: /^Key/ })[0]!).toHaveAttribute("readonly");
    expect(screen.getByRole("textbox", { name: /^Name/ })).toHaveAccessibleDescription("Label taken.");
    await userEvent.type(screen.getByRole("textbox", { name: /^Name/ }), "s");
    expect(screen.getAllByRole("textbox", { name: /^Key/ })[0]!).toHaveValue("article");
    await userEvent.click(screen.getByRole("button", { name: "Save subtype" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/structure/content/article", method: "put" });
    expect(sent.data).toMatchObject({ label: "Articles", fields: [{ name: "body", settings: { max_length: 50 } }] });
  });

  it("renames a subtype through its own action, with errors in place", async () => {
    const visits = spyVisits();
    renderPage(
      StructureForm,
      { entity_type: "content", subtype: subtype(), field_types: FIELD_TYPES },
      { errors: { new_name: "a subtype named `page` already exists" } },
    );
    expect(screen.getByRole("heading", { name: "Rename" })).toBeInTheDocument();
    const input = screen.getByRole("textbox", { name: /New key/ });
    expect(input).toHaveAccessibleDescription(/already exists/);
    const button = screen.getByRole("button", { name: "Rename subtype" });
    expect(button).toBeDisabled();
    await userEvent.type(input, "story");
    await userEvent.click(button);
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/structure/content/article/rename", method: "post" });
    expect(sent.data).toEqual({ new_name: "story" });
  });

  it("offers no rename for a new subtype", () => {
    renderPage(StructureForm, { entity_type: "content", subtype: null, field_types: FIELD_TYPES });
    expect(screen.queryByRole("heading", { name: "Rename" })).not.toBeInTheDocument();
  });
});
