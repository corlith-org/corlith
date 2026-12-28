import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { ListingCriterion, ListingFieldOption, ListingOptions, ListingVisitorFilter } from "../types/contract";
import { CriteriaEditor, SortList, VisitorFiltersEditor } from "./ListingEditor";

const OPTIONS: ListingOptions = {
  entity_types: [],
  languages: [{ code: "en", name: "English" }],
  properties: [
    { name: "title", operators: ["contains"] },
    { name: "updated", operators: ["gte"] },
    { name: "language", operators: ["eq"] },
  ],
  limits: {
    max_subtypes: 10,
    max_criteria: 30,
    max_depth: 3,
    max_sorts: 3,
    max_page_size: 50,
    max_visitor_filters: 8,
    max_visitor_sorts: 6,
    max_shown_fields: 12,
    max_within_days: 3650,
    max_followed: 3,
    max_totals: 6,
    max_groups: 100,
  },
};

const RATING: ListingFieldOption = { name: "rating", label: "Rating", field_type: "integer", kind: "integer", operators: ["eq", "gte"], sortable: true, terms: false, groupable: true, multiple: false, target: null };
const NOTE: ListingFieldOption = { name: "note", label: "Note", field_type: "formatted_text", kind: "opaque", operators: [], sortable: false, terms: false, groupable: false, multiple: false, target: null };

const none = () => [];

describe("CriteriaEditor", () => {
  it("shows empty controls for values not set yet, and offers no field without selectable ones", () => {
    const items: ListingCriterion[] = [
      { kind: "condition", on: "title", op: "contains" },
      { kind: "condition", on: "updated", op: "gte" },
      { kind: "condition", on: "language", op: "eq" },
      { kind: "condition", on: "field", op: "eq" },
    ];
    render(<CriteriaEditor matching="all" items={items} path={[]} depth={1} fields={[NOTE]} options={OPTIONS} errors={none} total={4} onChange={vi.fn()} />);
    expect(within(screen.getByRole("group", { name: "Condition 1" })).getByRole("textbox", { name: "Value" })).toHaveValue("");
    expect(within(screen.getByRole("group", { name: "Condition 2" })).getByLabelText("Value")).toHaveValue("");
    expect(within(screen.getByRole("group", { name: "Condition 3" })).getByRole("combobox", { name: "Value" })).toHaveValue("page");
    const field = within(screen.getByRole("group", { name: "Condition 4" }));
    expect(field.queryByRole("option", { name: "A field" })).not.toBeInTheDocument();
    expect(field.getByRole("combobox", { name: "Field" })).toHaveValue("");
    expect(field.getByRole("combobox", { name: "Comparison" })).toBeEmptyDOMElement();
  });

  it("keeps a value whose control stays the same when the operator changes", async () => {
    const onChange = vi.fn();
    render(
      <CriteriaEditor
        matching="all"
        items={[{ kind: "condition", on: "field", field: "rating", op: "eq", value: 4 }]}
        path={[]}
        depth={1}
        fields={[RATING]}
        options={OPTIONS}
        errors={none}
        total={1}
        onChange={onChange}
      />,
    );
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Comparison" }), "gte");
    expect(onChange).toHaveBeenLastCalledWith("all", [{ kind: "condition", on: "field", field: "rating", op: "gte", value: 4 }]);
  });
});

describe("VisitorFiltersEditor", () => {
  it("names a filter by its key until it has a label, and offers fields only when some can be filtered", async () => {
    const onChange = vi.fn();
    const filters: ListingVisitorFilter[] = [{ key: "q", label: "", on: "title", op: "contains", choices: [] }];
    const { unmount } = render(<VisitorFiltersEditor filters={filters} fields={[NOTE]} max={1} errors={none} onChange={onChange} />);
    const group = within(screen.getByRole("group", { name: "q" }));
    expect(group.queryByRole("option", { name: "A field" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Add a visitor filter" })).toBeDisabled();
    await userEvent.selectOptions(group.getByRole("combobox", { name: "About" }), "author");
    expect(onChange).toHaveBeenLastCalledWith([{ key: "q", label: "", on: "author", op: "eq", choices: [] }]);
    unmount();
    // A field filter naming a field that is gone: no field chosen, no comparison offered.
    render(<VisitorFiltersEditor filters={[{ key: "f", label: "F", on: "field", op: "eq", choices: [] }]} fields={[RATING]} max={8} errors={none} onChange={onChange} />);
    const field = within(screen.getByRole("group", { name: "F" }));
    expect(field.getByRole("combobox", { name: "Field" })).toHaveValue("");
    await userEvent.selectOptions(field.getByRole("combobox", { name: "Field" }), "rating");
    expect(onChange).toHaveBeenLastCalledWith([{ key: "f", label: "F", on: "field", field: "rating", op: "eq", choices: [] }]);
    await userEvent.selectOptions(field.getByRole("combobox", { name: "Field" }), "");
    expect(onChange).toHaveBeenLastCalledWith([{ key: "f", label: "F", on: "field", field: "", op: "eq", choices: [] }]);
  });
});

describe("SortList", () => {
  it("shows a field sort without its field as unchosen, and stops at the bound", () => {
    render(<SortList id="s" sorts={[{ by: "field", descending: false }]} fields={[RATING]} max={1} errors={[]} onChange={vi.fn()} />);
    expect(screen.getByRole("combobox", { name: "Sort key 1" })).toHaveValue("created");
    expect(screen.getByRole("button", { name: "Add a sort key" })).toBeDisabled();
  });
});
