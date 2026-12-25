import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { toEditable, type EditableField } from "../lib/field-settings";
import { field } from "../test/fixtures";
import { ANONYMOUS, renderWithPage } from "../test/harness";
import type { ValidationErrors } from "../types/contract";
import { FieldDefinitionEditor } from "./FieldDefinitionEditor";

const TYPES = [
  { name: "text", label: "Text" },
  { name: "integer", label: "Integer" },
  { name: "decimal", label: "Decimal" },
  { name: "list", label: "List" },
  { name: "entity_reference", label: "Entity reference" },
  { name: "file", label: "File" },
  { name: "image", label: "Image" },
  { name: "boolean", label: "Boolean" },
  { name: "geo_point", label: "Geo point" },
];

function Harness({ initial, errors = {}, spy }: { initial: EditableField[]; errors?: ValidationErrors; spy: (f: EditableField[]) => void }) {
  const [fields, setFields] = useState(initial);
  return (
    <FieldDefinitionEditor
      fields={fields}
      fieldTypes={TYPES}
      errors={errors}
      onChange={(next) => {
        setFields(next);
        spy(next);
      }}
    />
  );
}

const last = (spy: ReturnType<typeof vi.fn>): EditableField[] => spy.mock.lastCall?.[0] as EditableField[];

describe("FieldDefinitionEditor", () => {
  it("shows an empty state and adds a field whose name follows its label", async () => {
    const spy = vi.fn();
    render(<Harness initial={[]} spy={spy} />);
    expect(screen.getByText("This subtype has no fields yet.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Add field" }));
    const label = screen.getByRole("textbox", { name: /^Label/ });
    await userEvent.type(label, "Hero Image");
    expect(last(spy)[0]).toMatchObject({ label: "Hero Image", name: "hero_image", field_type: "text" });
    const name = screen.getByRole("textbox", { name: /^Key/ });
    expect(name).not.toHaveAttribute("readonly");
    fireEvent.change(name, { target: { value: "hero" } });
    await userEvent.type(label, "!");
    expect(last(spy)[0]).toMatchObject({ label: "Hero Image!", name: "hero" });
  });

  it("turns designing on and off for a composition, beside its other settings", async () => {
    const spy = vi.fn();
    const settings = { max_parts: 20 };
    render(<Harness initial={[toEditable(field({ name: "body", field_type: "composition", settings }))]} spy={spy} />);
    const design = screen.getByRole("checkbox", { name: "Pages can be designed" });
    expect(design).not.toBeChecked();
    await userEvent.click(design);
    expect(last(spy)[0]?.settings).toEqual({ max_parts: 20, design: true });
    fireEvent.change(screen.getByRole("textbox", { name: /^Settings/ }), { target: { value: '{"max_parts":30}' } });
    expect(last(spy)[0]?.settings).toEqual({ max_parts: 30, design: true });
    await userEvent.click(design);
    expect(last(spy)[0]?.settings).toEqual({ max_parts: 30 });
  });

  it("leads who may change permissions to those of designing, once it is turned on", async () => {
    const fields = [toEditable(field({ name: "body", field_type: "composition", settings: {} }))];
    const as = (permissions: string[]) => renderWithPage(<Harness initial={fields} spy={vi.fn()} />, { auth: { ...ANONYMOUS, permissions } });
    const administrator = as(["role.administer"]);
    expect(screen.queryByRole("link")).toBeNull();
    await userEvent.click(screen.getByRole("checkbox", { name: "Pages can be designed" }));
    expect(screen.getByRole("link", { name: /^Choose who may design/ })).toHaveAttribute("href", "/admin/people/permissions#permission-design.use");
    administrator.unmount();
    as([]);
    await userEvent.click(screen.getByRole("checkbox", { name: "Pages can be designed" }));
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("locks names of existing fields and confirms their removal", async () => {
    const spy = vi.fn();
    render(<Harness initial={[toEditable(field({ name: "body", label: "Body" }))]} spy={spy} />);
    expect(screen.getByRole("textbox", { name: /^Key/ })).toHaveAttribute("readonly");
    fireEvent.change(screen.getByRole("textbox", { name: /^Label/ }), { target: { value: "Text" } });
    expect(last(spy)[0]).toMatchObject({ name: "body", label: "Text" });
    await userEvent.click(screen.getByRole("button", { name: "Remove field Text" }));
    const dialog = screen.getByRole("dialog", { name: "Remove the Text field?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(last(spy)).toEqual([]);
  });

  it("edits type, cardinality, description, required and reorders", async () => {
    const spy = vi.fn();
    render(
      <Harness
        initial={[toEditable(field({ name: "a", label: "A" })), toEditable(field({ name: "b", label: "B", cardinality: null }))]}
        spy={spy}
      />,
    );
    const [first] = screen.getAllByRole("listitem");
    const scope = within(first!);
    await userEvent.selectOptions(scope.getByRole("combobox", { name: /Number of values/ }), "limited");
    expect(last(spy)[0]?.cardinality).toBe(2);
    const limit = scope.getByRole("spinbutton", { name: /Maximum number of values/ });
    fireEvent.change(limit, { target: { value: "4" } });
    expect(last(spy)[0]?.cardinality).toBe(4);
    fireEvent.change(limit, { target: { value: "" } });
    expect(last(spy)[0]?.cardinality).toBe(2);
    await userEvent.selectOptions(scope.getByRole("combobox", { name: /Number of values/ }), "unlimited");
    expect(last(spy)[0]?.cardinality).toBeNull();
    await userEvent.selectOptions(scope.getByRole("combobox", { name: /Number of values/ }), "single");
    expect(last(spy)[0]?.cardinality).toBe(1);
    fireEvent.change(scope.getByRole("textbox", { name: "Help text" }), { target: { value: "Help" } });
    await userEvent.click(scope.getByRole("checkbox", { name: "Required" }));
    expect(last(spy)[0]).toMatchObject({ description: "Help", required: true });
    await userEvent.selectOptions(scope.getByRole("combobox", { name: /Type/ }), "boolean");
    expect(last(spy)[0]).toMatchObject({ field_type: "boolean", settings: {} });
    await userEvent.click(screen.getByRole("button", { name: "Move field B up" }));
    expect(last(spy).map((f) => f.name)).toEqual(["b", "a"]);
  });

  it("edits per-type settings", () => {
    const spy = vi.fn();
    render(
      <Harness
        initial={[
          toEditable(field({ name: "t", label: "T", settings: { max_length: 10 } })),
          toEditable(field({ name: "i", label: "I", field_type: "integer" })),
          toEditable(field({ name: "l", label: "L", field_type: "list", settings: { allowed_values: ["x"] } })),
          toEditable(field({ name: "r", label: "R", field_type: "entity_reference" })),
          toEditable(field({ name: "g", label: "G", field_type: "geo_point" })),
        ]}
        spy={spy}
      />,
    );
    const items = screen.getAllByRole("listitem");
    const within_ = (i: number) => within(items[i]!);
    fireEvent.change(within_(0).getByRole("spinbutton", { name: "Maximum length" }), { target: { value: "20" } });
    expect(last(spy)[0]?.settings).toEqual({ max_length: 20 });
    fireEvent.change(within_(1).getByRole("spinbutton", { name: "Minimum" }), { target: { value: "1" } });
    fireEvent.change(within_(1).getByRole("spinbutton", { name: "Maximum" }), { target: { value: "9" } });
    expect(last(spy)[1]?.settings).toEqual({ min: 1, max: 9 });
    const allowed = within_(2).getByRole("textbox", { name: /Allowed values/ });
    expect(allowed).toHaveValue("x");
    fireEvent.change(allowed, { target: { value: "x\ny\n" } });
    expect(last(spy)[2]?.settings).toEqual({ allowed_values: ["x", "y", ""] });
    fireEvent.change(within_(3).getByRole("textbox", { name: /Target entity type/ }), { target: { value: "content" } });
    fireEvent.change(within_(3).getByRole("textbox", { name: /Target subtypes/ }), { target: { value: "a,b" } });
    expect(last(spy)[3]?.settings).toEqual({ target_type: "content", target_subtypes: ["a", "b"] });
    const onDelete = within_(3).getByRole("combobox", { name: /When the referenced item is deleted/ });
    expect(onDelete).toHaveValue("restrict");
    expect(within(onDelete).getAllByRole("option").map((o) => o.getAttribute("value"))).toEqual(["restrict", "set_null", "cascade"]);
    fireEvent.change(onDelete, { target: { value: "cascade" } });
    expect(last(spy)[3]?.settings).toEqual({ target_type: "content", target_subtypes: ["a", "b"], on_delete: "cascade" });
    const json = within_(4).getByRole("textbox", { name: /Settings \(JSON object\)/ });
    fireEvent.change(json, { target: { value: '{"precision": 6}' } });
    expect(last(spy)[4]?.settings).toEqual({ precision: 6 });
    fireEvent.change(json, { target: { value: "" } });
    expect(last(spy)[4]?.settings).toEqual({});
  });

  it("shows errors keyed by field index", () => {
    render(
      <Harness
        initial={[toEditable(field({ name: "a", label: "" }))]}
        errors={{ "fields.0.name": "Name taken.", "fields.0": "Broken field.", "fields.0.settings": "Bad settings." }}
        spy={vi.fn()}
      />,
    );
    expect(screen.getByRole("group", { name: "New field" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: /^Key/ })).toHaveAccessibleDescription("Cannot be changed. Name taken.");
    expect(screen.getByText("Broken field.")).toBeInTheDocument();
    expect(screen.getByText("Bad settings.")).toBeInTheDocument();
  });

  it("removes new fields without confirmation", async () => {
    const spy = vi.fn();
    render(<Harness initial={[]} spy={spy} />);
    await userEvent.click(screen.getByRole("button", { name: "Add field" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove field 1" }));
    expect(last(spy)).toEqual([]);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});

describe("file and image settings", () => {
  it("edits the allowed types, sizes and whether alternative text is required", () => {
    const spy = vi.fn();
    render(
      <Harness
        initial={[
          toEditable(field({ name: "d", label: "D", field_type: "file" })),
          toEditable(field({ name: "p", label: "P", field_type: "image", settings: { alt_required: false } })),
        ]}
        spy={spy}
      />,
    );
    const [doc, photo] = screen.getAllByRole("listitem").map((item) => within(item));
    fireEvent.change(doc!.getByRole("textbox", { name: "Allowed types" }), { target: { value: "application/pdf\ntext/plain" } });
    fireEvent.change(doc!.getByRole("spinbutton", { name: "Maximum size (bytes)" }), { target: { value: "5000" } });
    expect(last(spy)[0]?.settings).toEqual({ allowed_types: ["application/pdf", "text/plain"], max_size: 5000 });
    expect(doc!.queryByRole("checkbox", { name: "Alternative text is required" })).not.toBeInTheDocument();
    const alt = photo!.getByRole("checkbox", { name: "Alternative text is required" });
    expect(alt).not.toBeChecked();
    fireEvent.click(alt);
    fireEvent.change(photo!.getByRole("spinbutton", { name: "Maximum width (pixels)" }), { target: { value: "800" } });
    fireEvent.change(photo!.getByRole("spinbutton", { name: "Maximum height (pixels)" }), { target: { value: "600" } });
    expect(last(spy)[1]?.settings).toEqual({ alt_required: true, max_width: 800, max_height: 600 });
  });

  it("checks alternative text by default", () => {
    render(<Harness initial={[toEditable(field({ name: "p", label: "P", field_type: "image" }))]} spy={vi.fn()} />);
    expect(screen.getByRole("checkbox", { name: "Alternative text is required" })).toBeChecked();
  });
});

describe("FieldDefinitionEditor: translation per language", () => {
  it("marks a field as translated per language", async () => {
    const spy = vi.fn();
    render(<Harness initial={[toEditable(field({ name: "body", label: "Body" }))]} spy={spy} />);
    await userEvent.click(screen.getByRole("checkbox", { name: "Translated per language" }));
    expect(last(spy)[0]).toMatchObject({ per_language: true });
  });
});
