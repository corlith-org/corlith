import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { field } from "../test/fixtures";
import type { FieldDefinition, ValidationErrors } from "../types/contract";
import type { JsonValue } from "../types/json";
import { FieldInput } from "./FieldInput";

function Controlled({ def, initial, errors = {}, spy }: { def: FieldDefinition; initial: JsonValue; errors?: ValidationErrors; spy?: (v: JsonValue) => void }) {
  const [value, setValue] = useState<JsonValue>(initial);
  return (
    <FieldInput
      field={def}
      value={value}
      errors={errors}
      onChange={(next) => {
        setValue(next);
        spy?.(next);
      }}
    />
  );
}

describe("FieldInput single values", () => {
  it("renders text with max length, required and errors", () => {
    const spy = vi.fn();
    render(
      <Controlled
        def={field({ name: "title2", label: "Subtitle", required: true, description: "Short.", settings: { max_length: 20 } })}
        initial=""
        errors={{ "fields.title2": "Too long." }}
        spy={spy}
      />,
    );
    const input = screen.getByRole("textbox", { name: /Subtitle/ });
    expect(input).toHaveAttribute("maxlength", "20");
    expect(input).toBeRequired();
    expect(input).toHaveAccessibleDescription("Short. Too long.");
    fireEvent.change(input, { target: { value: "Hi" } });
    expect(spy).toHaveBeenCalledWith("Hi");
  });

  it.each([
    ["email", "email"],
    ["url", "url"],
  ])("renders %s inputs", (type, inputType) => {
    render(<Controlled def={field({ field_type: type, label: "Link" })} initial="x" />);
    expect(screen.getByRole("textbox", { name: "Link" })).toHaveAttribute("type", inputType);
  });

  it("renders long text as a textarea", () => {
    render(<Controlled def={field({ field_type: "long_text", label: "Body" })} initial="Para" />);
    expect(screen.getByRole("textbox", { name: "Body" }).tagName).toBe("TEXTAREA");
  });

  it("renders integers with bounds and decimals with any step", () => {
    const spy = vi.fn();
    render(
      <>
        <Controlled def={field({ name: "n", field_type: "integer", label: "Count", settings: { min: 1, max: 5 } })} initial={3} spy={spy} />
        <Controlled def={field({ name: "d", field_type: "decimal", label: "Price" })} initial="not a number" />
      </>,
    );
    const count = screen.getByRole("spinbutton", { name: "Count" });
    expect(count).toHaveAttribute("min", "1");
    expect(count).toHaveAttribute("max", "5");
    expect(count).toHaveValue(3);
    fireEvent.change(count, { target: { value: "4" } });
    expect(spy).toHaveBeenCalledWith(4);
    const price = screen.getByRole("spinbutton", { name: "Price" });
    expect(price).toHaveAttribute("step", "any");
    expect(price).toHaveValue(null);
  });

  it("renders booleans as a checkbox", async () => {
    const spy = vi.fn();
    render(<Controlled def={field({ field_type: "boolean", label: "Featured", description: "Show first." })} initial={false} spy={spy} />);
    const box = screen.getByRole("checkbox", { name: "Featured" });
    expect(box).toHaveAccessibleDescription("Show first.");
    await userEvent.click(box);
    expect(spy).toHaveBeenCalledWith(true);
    expect(box).toBeChecked();
  });

  it("renders datetimes", () => {
    const spy = vi.fn();
    render(<Controlled def={field({ field_type: "datetime", label: "When" })} initial="2026-01-02T03:04:00Z" spy={spy} />);
    const input = screen.getByLabelText("When");
    expect(input).toHaveValue("2026-01-02T03:04");
    fireEvent.change(input, { target: { value: "2026-02-03T04:05" } });
    expect(spy).toHaveBeenCalledWith("2026-02-03T04:05:00.000Z");
  });

  it("renders lists as a select of allowed values", async () => {
    const spy = vi.fn();
    render(<Controlled def={field({ field_type: "list", label: "Colour", settings: { allowed_values: ["red", "green"] } })} initial="" spy={spy} />);
    const select = screen.getByRole("combobox", { name: "Colour" });
    expect(within(select).getAllByRole("option").map((o) => o.textContent)).toEqual(["- Select -", "red", "green"]);
    await userEvent.selectOptions(select, "green");
    expect(spy).toHaveBeenCalledWith("green");
  });

  it("renders entity references with a target type as a search picker with a hint", () => {
    render(
      <Controlled
        def={field({ field_type: "entity_reference", label: "Author", settings: { target_type: "user" } })}
        initial={42}
      />,
    );
    const input = screen.getByRole("searchbox", { name: "Author" });
    expect(input).toHaveValue("");
    expect(input).toHaveAccessibleDescription("Search for a user item by title.");
    expect(screen.getByText("Nothing selected.")).toBeInTheDocument();
  });

  it("omits the reference hint without a target type", () => {
    render(<Controlled def={field({ field_type: "entity_reference", label: "Ref" })} initial="" />);
    expect(screen.getByRole("textbox", { name: "Ref" })).not.toHaveAttribute("aria-describedby");
  });

  it.each(["json", "geo_point"])("edits %s values as JSON", (type) => {
    const spy = vi.fn();
    render(<Controlled def={field({ field_type: type, label: "Data" })} initial={{ a: 1 }} spy={spy} />);
    const area = screen.getByRole("textbox", { name: "Data" });
    expect(area).toHaveValue('{\n  "a": 1\n}');
    fireEvent.change(area, { target: { value: "[2]" } });
    expect(spy).toHaveBeenCalledWith([2]);
  });
});

describe("FieldInput multiple values", () => {
  const tags = field({ name: "tags", label: "Tags", cardinality: 3, required: true });

  it("adds, edits, reorders and removes items", async () => {
    const spy = vi.fn();
    render(<Controlled def={tags} initial={["a", "b"]} spy={spy} errors={{ "fields.tags.1": "Bad tag.", "fields.tags": "Fix tags." }} />);
    const group = screen.getByRole("group", { name: /^Tags/ });
    expect(group).toHaveAccessibleDescription("Accepts up to 3 values. Fix tags.");
    const second = screen.getByRole("textbox", { name: "Tags item 2" });
    expect(second).toHaveAccessibleDescription("Bad tag.");
    expect(screen.getByRole("textbox", { name: "Tags item 1" })).toBeRequired();
    expect(second).not.toBeRequired();

    await userEvent.click(screen.getByRole("button", { name: "Move Tags item 2 up" }));
    expect(spy).toHaveBeenLastCalledWith(["b", "a"]);

    await userEvent.click(screen.getByRole("button", { name: "Add another Tags" }));
    expect(spy).toHaveBeenLastCalledWith(["b", "a", ""]);
    expect(screen.getByRole("button", { name: "Add another Tags" })).toBeDisabled();

    fireEvent.change(screen.getByRole("textbox", { name: "Tags item 3" }), { target: { value: "c" } });
    expect(spy).toHaveBeenLastCalledWith(["b", "a", "c"]);

    await userEvent.click(screen.getByRole("button", { name: "Remove Tags item 1" }));
    expect(spy).toHaveBeenLastCalledWith(["a", "c"]);
    expect(screen.getAllByRole("listitem")).toHaveLength(2);
  });

  it("describes unlimited fields and wraps a scalar value", () => {
    render(<Controlled def={field({ name: "flags", label: "Flags", field_type: "boolean", cardinality: null, description: "Toggle." })} initial={true} />);
    expect(screen.getByRole("group", { name: "Flags" })).toHaveAccessibleDescription("Toggle. Accepts any number of values.");
    expect(screen.getByRole("checkbox", { name: "Flags item 1" })).toBeChecked();
  });
});
