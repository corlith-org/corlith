import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { followedBy, sameField } from "../lib/listing";
import { listingDescription } from "../test/fixtures";
import type { ListingDescription, ListingFieldOption, ListingGroups as Groups, ListingGroupsDefinition, ListingOptions, ListingSort, ListingVisitorFilter } from "../types/contract";
import { CriteriaEditor, SortList, VisitorFiltersEditor } from "./ListingEditor";
import { ListingGroups, groupUrl } from "./ListingGroups";
import { GroupsEditor } from "./ListingGroupsEditor";

const none = () => [];

function option(name: string, label: string, kind: ListingFieldOption["kind"], more: Partial<ListingFieldOption> = {}): ListingFieldOption {
  const operators: ListingFieldOption["operators"] = kind === "text" ? ["eq", "contains"] : ["eq"];
  return { name, label, field_type: kind, kind, operators, sortable: kind !== "reference", terms: false, groupable: kind !== "datetime", multiple: false, target: null, ...more };
}

const AUTHOR = option("author", "Author", "reference", { target: { entity_type: "content", subtypes: ["person"] } });
const RATING = option("rating", "Rating", "integer");
const DUE = option("due", "Due", "datetime");
const LIMITS: ListingOptions["limits"] = {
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
  max_totals: 2,
  max_groups: 100,
};
const OPTIONS: ListingOptions = {
  entity_types: [
    {
      name: "content",
      label: "Content",
      subtypes: [
        { name: "person", label: "Person", presentations: [], fields: [option("bio", "Biography", "text")] },
        { name: "story", label: "Story", presentations: [], fields: [AUTHOR, RATING] },
      ],
    },
  ],
  languages: [],
  properties: [
    { name: "title", operators: ["contains"] },
    { name: "published", operators: ["eq"] },
  ],
  limits: LIMITS,
};

describe("ListingGroups", () => {
  const described: NonNullable<ListingDescription["groups"]> = {
    label: "Author",
    layout: "table",
    totals: [
      { of: "count", label: null, date: false },
      { of: "average", label: "Rating", date: false },
      { of: "maximum", label: "Due", date: true },
    ],
    link: { kind: "filter", key: "by" },
    path: "/news",
  };
  const groups: Groups = {
    items: [
      { name: "Ada", value: "a1", totals: [2, 2.345, "2024-02-01T12:00:00.000000Z"] },
      { name: true, value: null, totals: [1, null, null] },
      { name: null, value: null, totals: [3, 4, null] },
    ],
    more: false,
    withheld: false,
  };

  it("shows a table with a row for each group, linked to its items with what else was chosen", () => {
    render(<ListingGroups listing={listingDescription({ groups: described })} groups={groups} base="/news" query={{ min: "4" }} />);
    const table = within(screen.getByRole("table", { name: "News" }));
    expect(table.getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["Author", "Number", "Rating, average", "Due, up to"]);
    expect(table.getByRole("link", { name: "Ada" })).toHaveAttribute("href", "/news?min=4&by=a1");
    const [, ada, yes, without] = table.getAllByRole("row");
    expect(within(ada as HTMLElement).getAllByRole("cell").map((cell) => cell.textContent)).toEqual(["2", "2.35", expect.stringContaining("2024")]);
    expect(within(yes as HTMLElement).getByRole("rowheader")).toHaveTextContent("Yes");
    expect(within(without as HTMLElement).getByRole("rowheader")).toHaveTextContent("Without");
    expect(table.getAllByRole("link")).toHaveLength(1);
  });

  it("leaves withheld figures out whole and says why", () => {
    const withheld = { items: groups.items.map((group) => ({ ...group, totals: [null, null, null] })), more: true, withheld: true };
    const { rerender } = render(<ListingGroups listing={listingDescription({ groups: described })} groups={withheld} base="/news" />);
    expect(screen.getAllByRole("columnheader")).toHaveLength(1);
    expect(screen.getByText(/No numbers are shown/)).toBeInTheDocument();
    expect(screen.getByText(/more groups than are shown/)).toBeInTheDocument();
    rerender(<ListingGroups listing={listingDescription({ groups: { ...described, layout: "list" } })} groups={groups} base="/news" />);
    expect(screen.getByRole("heading", { level: 2, name: "Ada" })).toBeInTheDocument();
    expect(screen.queryByText(/No numbers are shown/)).not.toBeInTheDocument();
    rerender(<ListingGroups listing={listingDescription({ groups: described })} groups={{ items: [], more: false, withheld: false }} base="/news" />);
    expect(screen.getByText("Nothing to show here yet.")).toBeInTheDocument();
  });

  it("leads to a group after the address or by a filter, and nowhere without either", () => {
    expect(groupUrl({ ...described, link: { kind: "address" } }, "a/1", "/", {})).toBe("/news/a%2F1");
    expect(groupUrl({ ...described, link: { kind: "address" }, path: null }, "a", "/", {})).toBeNull();
    expect(groupUrl(described, "a", null, {})).toBeNull();
    expect(groupUrl(described, null, "/news", {})).toBeNull();
    expect(groupUrl({ ...described, link: null }, "a", "/news", {})).toBeNull();
  });
});

describe("GroupsEditor", () => {
  function Editor({ fields, seen }: { fields: ListingFieldOption[]; seen: (groups: ListingGroupsDefinition | undefined) => void }) {
    const [groups, setGroups] = useState<ListingGroupsDefinition>();
    return (
      <GroupsEditor
        groups={groups}
        fields={fields}
        limits={LIMITS}
        errors={none}
        onChange={(next) => {
          setGroups(next);
          seen(next);
        }}
      />
    );
  }

  it("builds groups with figures suited to the fields there are", async () => {
    const seen = vi.fn();
    render(<Editor fields={[DUE, RATING, AUTHOR]} seen={seen} />);
    await userEvent.click(screen.getByRole("checkbox", { name: "Show groups of the items first" }));
    const start = { field: "rating", layout: "table", totals: [{ of: "count" }], order: "name", descending: false, limit: 50 };
    expect(seen).toHaveBeenLastCalledWith(start);
    const by = screen.getByRole("combobox", { name: "Group by" });
    expect(within(by).queryByRole("option", { name: "Due" })).not.toBeInTheDocument();
    await userEvent.selectOptions(by, "author");
    await userEvent.click(screen.getByRole("button", { name: "Add a figure" }));
    expect(screen.getByRole("button", { name: "Add a figure" })).toBeDisabled();
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Figure 2" }), "sum");
    expect(within(screen.getByRole("combobox", { name: "Of the field" })).getAllByRole("option").map((one) => one.textContent)).toEqual(["Rating"]);
    expect(seen).toHaveBeenLastCalledWith({ ...start, field: "author", totals: [{ of: "count" }, { of: "sum", field: "rating" }] });
    await userEvent.click(screen.getByRole("button", { name: "Remove figure 1" }));
    expect(screen.getByRole("button", { name: "Remove figure 1" })).toBeDisabled();
    await userEvent.click(screen.getByRole("checkbox", { name: "Show groups of the items first" }));
    expect(seen).toHaveBeenLastCalledWith(undefined);
  });

  it("says when there is nothing to group by", () => {
    render(<Editor fields={[DUE]} seen={vi.fn()} />);
    expect(screen.getByRole("checkbox", { name: "Show groups of the items first" })).toBeDisabled();
    expect(screen.getByText(/no field to group by/)).toBeInTheDocument();
  });
});

describe("the items references name", () => {
  const followed = followedBy(OPTIONS, [AUTHOR, RATING]);

  it("are offered where a reference leads to items a listing may look at", () => {
    expect(followed.map((one) => [one.name, one.fields.map((field) => field.name)])).toEqual([["author", ["bio"]]]);
    expect(followedBy(OPTIONS, [option("any", "Any", "reference", { target: { entity_type: "content", subtypes: [] } })])[0]?.fields).toHaveLength(3);
    expect(sameField({ through: "author", field: "bio" }, { through: "author", field: "bio" })).toBe(true);
    expect(sameField({ through: "author" }, { through: "author", field: "bio" })).toBe(false);
    expect(sameField("bio", { through: "author", field: "bio" })).toBe(false);
  });

  it("can be what a condition is about", async () => {
    const onChange = vi.fn();
    const { rerender } = render(
      <CriteriaEditor matching="all" items={[{ kind: "condition", on: "published", op: "eq", value: true }]} path={[]} depth={1} fields={[AUTHOR, RATING]} options={OPTIONS} errors={none} total={1} onChange={onChange} />,
    );
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Whose" }), "author");
    const about = { kind: "condition" as const, through: "author", on: "title" as const, op: "contains" as const, value: "" };
    expect(onChange).toHaveBeenLastCalledWith("all", [about]);
    rerender(<CriteriaEditor matching="all" items={[about]} path={[]} depth={1} fields={[AUTHOR, RATING]} options={OPTIONS} errors={none} total={1} onChange={onChange} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "About" }), "field");
    expect(onChange).toHaveBeenLastCalledWith("all", [{ kind: "condition", through: "author", on: "field", field: "bio", op: "eq", value: "" }]);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Whose" }), "");
    expect(onChange).toHaveBeenLastCalledWith("all", [{ kind: "condition", on: "title", op: "contains", value: "" }]);
  });

  it("can give a sort key", async () => {
    const onChange = vi.fn();
    const sorts: ListingSort[] = [{ through: "author", by: "title", descending: true }];
    render(<SortList id="s" sorts={sorts} fields={[RATING]} followed={followed} max={3} errors={[]} onChange={onChange} />);
    const key = screen.getByRole("combobox", { name: "Sort key 1" });
    expect(within(key).getByRole("option", { selected: true })).toHaveTextContent("Author – Title");
    await userEvent.selectOptions(key, "Author – Biography");
    expect(onChange).toHaveBeenLastCalledWith([{ through: "author", by: "field", field: "bio", descending: true }]);
    await userEvent.selectOptions(key, "Rating");
    expect(onChange).toHaveBeenLastCalledWith([{ by: "field", field: "rating", descending: true }]);
  });

  it("can be what a visitor filters by", async () => {
    const onChange = vi.fn();
    const filter: ListingVisitorFilter = { key: "q", label: "Q", through: "author", on: "title", op: "contains", choices: [] };
    render(<VisitorFiltersEditor filters={[filter]} fields={[RATING]} followed={followed} max={8} errors={none} onChange={onChange} />);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "About" }), "field");
    expect(onChange).toHaveBeenLastCalledWith([{ key: "q", label: "Q", through: "author", on: "field", field: "bio", op: "eq", choices: [] }]);
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Whose" }), "");
    expect(onChange).toHaveBeenLastCalledWith([{ key: "q", label: "Q", on: "title", op: "contains", choices: [] }]);
  });
});
