import { useState } from "react";
import {
  choicesFromText,
  choicesToText,
  criterionKey,
  defaultValue,
  listFromText,
  listToText,
  newCondition,
  operatorsFor,
  removeAt,
  uniqueKey,
  updateAt,
  valueInput,
  visitorOperators,
  without,
  type CriterionPath,
} from "../lib/listing";
import type {
  ListingCondition,
  ListingCriterion,
  ListingFieldOption,
  ListingMatch,
  ListingOn,
  ListingOp,
  ListingOptions,
  ListingSort,
  ListingVisitorFilter,
} from "../types/contract";
import { Button } from "./Button";
import { CheckboxField, Field, Fieldset } from "./Field";
import { DateTimeInput, NumberInput, Select, TextArea, TextInput } from "./inputs";

/** User-visible text of the listing editor, in one place. */
export const EDITOR_TEXT = {
  match: "Which must hold",
  all: "All of them",
  any: "Any of them",
  addCondition: "Add a condition",
  addGroup: "Add a group",
  remove: "Remove",
  removeCondition: (number: string) => `Remove condition ${number}`,
  removeGroup: (number: string) => `Remove group ${number}`,
  on: "About",
  field: "Field",
  op: "Comparison",
  value: "Value",
  valueList: "Values (comma-separated)",
  days: "Days",
  choose: "Choose…",
  pageLanguage: "The page's language",
  yes: "Yes",
  no: "No",
  condition: (number: string) => `Condition ${number}`,
  group: (number: string) => `Group ${number}`,
  full: (max: number) => `At most ${String(max)} criteria.`,
  sortBy: "Order by",
  descending: "Descending",
  addSort: "Add a sort key",
  removeSort: (number: number) => `Remove sort key ${String(number)}`,
  sortKey: (number: number) => `Sort key ${String(number)}`,
  filterKey: "Address key",
  filterLabel: "Label",
  choices: "Choices (one a line: value, or value: label)",
  addFilter: "Add a visitor filter",
  removeFilter: (key: string) => `Remove the filter ${key}`,
  addVisitorSort: "Add a visitor sort",
  removeVisitorSort: (key: string) => `Remove the sort ${key}`,
};

export const ON_LABELS: Record<ListingOn, string> = {
  title: "Title",
  published: "Published",
  author: "Author",
  created: "Created",
  updated: "Changed",
  language: "Language",
  field: "A field",
};

export const OP_LABELS: Record<ListingOp, string> = {
  eq: "is",
  ne: "is not",
  in: "is one of",
  contains: "contains",
  gt: "after / more than",
  gte: "from / at least",
  lt: "before / less than",
  lte: "until / at most",
  is_null: "is empty",
  is_not_null: "is not empty",
  within_days: "within the last days",
};

/** Problems the server reported for one key, as `Field` takes them. */
export type ErrorsOf = (key: string) => string[];

function ValueControl({
  id,
  condition,
  kind,
  options,
  errors,
  onChange,
}: {
  id: string;
  condition: ListingCondition;
  kind: ListingFieldOption["kind"] | undefined;
  options: ListingOptions;
  errors: string[];
  onChange: (value: ListingCondition["value"]) => void;
}) {
  const input = valueInput(condition.on, kind, condition.op);
  if (input === "none") {
    return null;
  }
  const value = condition.value;
  const label = input === "list" ? EDITOR_TEXT.valueList : input === "days" ? EDITOR_TEXT.days : EDITOR_TEXT.value;
  return (
    <Field id={id} label={label} errors={errors}>
      {(control) => {
        switch (input) {
          case "days":
          case "number":
          case "integer":
            return <NumberInput {...control} integer={input !== "number"} value={typeof value === "number" ? value : null} onValueChange={(next) => { onChange(next ?? undefined); }} />;
          case "boolean":
            return (
              <Select
                {...control}
                value={value === false ? "false" : "true"}
                options={[
                  { value: "true", label: EDITOR_TEXT.yes },
                  { value: "false", label: EDITOR_TEXT.no },
                ]}
                onValueChange={(next) => {
                  onChange(next === "true");
                }}
              />
            );
          case "datetime":
            return <DateTimeInput {...control} value={typeof value === "string" ? value : ""} onValueChange={onChange} />;
          case "language":
            return (
              <Select
                {...control}
                value={typeof value === "string" ? value : "page"}
                options={[{ value: "page", label: EDITOR_TEXT.pageLanguage }, ...options.languages.map((language) => ({ value: language.code, label: language.name }))]}
                onValueChange={onChange}
              />
            );
          case "list":
            return <ListText control={control} value={value} kind={kind} onChange={onChange} />;
          default:
            return <TextInput {...control} value={typeof value === "string" ? value : ""} onValueChange={onChange} />;
        }
      }}
    </Field>
  );
}

/** A list typed as comma-separated text, kept as typed while the value follows it. */
function ListText({
  control,
  value,
  kind,
  onChange,
}: {
  control: { id: string };
  value: ListingCondition["value"];
  kind: ListingFieldOption["kind"] | undefined;
  onChange: (value: ListingCondition["value"]) => void;
}) {
  const [text, setText] = useState(listToText(value));
  return (
    <TextInput
      {...control}
      value={text}
      onValueChange={(next) => {
        setText(next);
        onChange(listFromText(next, kind));
      }}
    />
  );
}

function ConditionEditor({
  condition,
  path,
  fields,
  options,
  errors,
  onChange,
  onRemove,
}: {
  condition: ListingCondition;
  path: CriterionPath;
  fields: ListingFieldOption[];
  options: ListingOptions;
  errors: ErrorsOf;
  onChange: (condition: ListingCondition) => void;
  onRemove: () => void;
}) {
  const number = path.map((index) => String(index + 1)).join(".");
  const id = `criterion-${path.join("-")}`;
  const key = criterionKey(path);
  const selectable = fields.filter((field) => field.kind !== "opaque");
  const field = condition.on === "field" ? fields.find((candidate) => candidate.name === condition.field) : undefined;
  const ons: ListingOn[] = [...options.properties.map((property) => property.name), ...(selectable.length > 0 ? (["field"] as const) : [])];
  const reset = (on: ListingOn, chosen: ListingFieldOption | undefined) => {
    onChange(newCondition(options, on, chosen));
  };
  return (
    <Fieldset id={id} legend={EDITOR_TEXT.condition(number)} errors={errors(key)} className="listing-condition">
      <Field id={`${id}-on`} label={EDITOR_TEXT.on}>
        {(control) => (
          <Select
            {...control}
            value={condition.on}
            options={ons.map((on) => ({ value: on, label: ON_LABELS[on] }))}
            onValueChange={(on) => {
              reset(on as ListingOn, on === "field" ? selectable[0] : undefined);
            }}
          />
        )}
      </Field>
      {condition.on === "field" && (
        <Field id={`${id}-field`} label={EDITOR_TEXT.field} errors={errors(`${key}.field`)}>
          {(control) => (
            <Select
              {...control}
              value={condition.field ?? ""}
              placeholder={EDITOR_TEXT.choose}
              options={selectable.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
              onValueChange={(name) => {
                reset("field", selectable.find((candidate) => candidate.name === name));
              }}
            />
          )}
        </Field>
      )}
      <Field id={`${id}-op`} label={EDITOR_TEXT.op}>
        {(control) => (
          <Select
            {...control}
            value={condition.op}
            options={operatorsFor(options, condition.on, field).map((op) => ({ value: op, label: OP_LABELS[op] }))}
            onValueChange={(next) => {
              const op = next as ListingOp;
              const input = valueInput(condition.on, field?.kind, op);
              const value = input === valueInput(condition.on, field?.kind, condition.op) ? condition.value : defaultValue(input);
              const rest = without(condition, "value");
              onChange(value === undefined ? { ...rest, op } : { ...rest, op, value });
            }}
          />
        )}
      </Field>
      <ValueControl
        id={`${id}-value`}
        condition={condition}
        kind={field?.kind}
        options={options}
        errors={errors(`${key}.value`)}
        onChange={(value) => {
          onChange({ ...condition, value });
        }}
      />
      <Button variant="ghost" aria-label={EDITOR_TEXT.removeCondition(number)} onClick={onRemove}>
        {EDITOR_TEXT.remove}
      </Button>
    </Fieldset>
  );
}

/**
 * A group of criteria (the top level is one): which must hold, its conditions and groups,
 * each editable and removable, up to the bounds the server enforces.
 */
export function CriteriaEditor({
  matching,
  items,
  path,
  depth,
  fields,
  options,
  errors,
  total,
  onChange,
}: {
  matching: ListingMatch;
  items: ListingCriterion[];
  /** Where this group is (`[]` for the top level). */
  path: CriterionPath;
  /** How deep this group is (the top level is 1). */
  depth: number;
  fields: ListingFieldOption[];
  options: ListingOptions;
  errors: ErrorsOf;
  /** How many criteria the whole listing has. */
  total: number;
  onChange: (matching: ListingMatch, items: ListingCriterion[]) => void;
}) {
  const id = path.length === 0 ? "criteria" : `criterion-${path.join("-")}`;
  const full = total >= options.limits.max_criteria;
  const update = (index: number, criterion: ListingCriterion) => {
    onChange(matching, updateAt(items, [index], () => criterion));
  };
  return (
    <div className="listing-criteria">
      <Field id={`${id}-match`} label={EDITOR_TEXT.match}>
        {(control) => (
          <Select
            {...control}
            value={matching}
            options={[
              { value: "all", label: EDITOR_TEXT.all },
              { value: "any", label: EDITOR_TEXT.any },
            ]}
            onValueChange={(next) => {
              onChange(next as ListingMatch, items);
            }}
          />
        )}
      </Field>
      <ol className="listing-criteria__items">
        {items.map((item, index) => {
          const here = [...path, index];
          return (
            <li key={criterionKey(here)}>
              {item.kind === "condition" ? (
                <ConditionEditor
                  condition={item}
                  path={here}
                  fields={fields}
                  options={options}
                  errors={errors}
                  onChange={(condition) => {
                    update(index, condition);
                  }}
                  onRemove={() => {
                    onChange(matching, removeAt(items, [index]));
                  }}
                />
              ) : (
                <Fieldset id={`criterion-${here.join("-")}`} legend={EDITOR_TEXT.group(here.map((at) => String(at + 1)).join("."))} errors={errors(criterionKey(here))}>
                  <CriteriaEditor
                    matching={item.match}
                    items={item.items}
                    path={here}
                    depth={depth + 1}
                    fields={fields}
                    options={options}
                    errors={errors}
                    total={total}
                    onChange={(match, inner) => {
                      update(index, { kind: "group", match, items: inner });
                    }}
                  />
                  <Button variant="ghost" aria-label={EDITOR_TEXT.removeGroup(here.map((at) => String(at + 1)).join("."))} onClick={() => { onChange(matching, removeAt(items, [index])); }}>
                    {EDITOR_TEXT.remove}
                  </Button>
                </Fieldset>
              )}
            </li>
          );
        })}
      </ol>
      {full && <p>{EDITOR_TEXT.full(options.limits.max_criteria)}</p>}
      <div className="form__actions">
        <Button
          disabled={full}
          aria-label={path.length === 0 ? EDITOR_TEXT.addCondition : `${EDITOR_TEXT.addCondition} to group ${path.map((at) => String(at + 1)).join(".")}`}
          onClick={() => {
            onChange(matching, [...items, newCondition(options, "published", undefined)]);
          }}
        >
          {EDITOR_TEXT.addCondition}
        </Button>
        {depth < options.limits.max_depth && (
          <Button
            disabled={full}
            aria-label={path.length === 0 ? EDITOR_TEXT.addGroup : `${EDITOR_TEXT.addGroup} to group ${path.map((at) => String(at + 1)).join(".")}`}
            onClick={() => {
              onChange(matching, [...items, { kind: "group", match: "any", items: [] }]);
            }}
          >
            {EDITOR_TEXT.addGroup}
          </Button>
        )}
      </div>
    </div>
  );
}

/** A list of sort keys (the listing's, or a visitor sort's). */
export function SortList({
  id,
  sorts,
  fields,
  max,
  errors,
  onChange,
}: {
  id: string;
  sorts: ListingSort[];
  fields: ListingFieldOption[];
  max: number;
  errors: string[];
  onChange: (sorts: ListingSort[]) => void;
}) {
  const sortable = fields.filter((field) => field.sortable);
  const set = (index: number, sort: ListingSort) => {
    onChange(sorts.map((current, at) => (at === index ? sort : current)));
  };
  return (
    <Fieldset id={id} legend={EDITOR_TEXT.sortBy} errors={errors}>
      {sorts.map((sort, index) => (
        <div key={`${id}-${String(index)}`} className="listing-sort" role="group" aria-label={EDITOR_TEXT.sortKey(index + 1)}>
          <Field id={`${id}-${String(index)}-by`} label={EDITOR_TEXT.sortKey(index + 1)}>
            {(control) => (
              <Select
                {...control}
                value={sort.by === "field" ? `field:${sort.field ?? ""}` : sort.by}
                options={[
                  { value: "created", label: "Created" },
                  { value: "updated", label: "Changed" },
                  { value: "title", label: "Title" },
                  ...sortable.map((field) => ({ value: `field:${field.name}`, label: field.label })),
                ]}
                onValueChange={(value) => {
                  const descending = sort.descending;
                  set(index, value.startsWith("field:") ? { by: "field", field: value.slice("field:".length), descending } : { by: value as ListingSort["by"], descending });
                }}
              />
            )}
          </Field>
          <CheckboxField
            id={`${id}-${String(index)}-descending`}
            label={EDITOR_TEXT.descending}
            checked={sort.descending}
            onCheckedChange={(descending) => {
              set(index, { ...sort, descending });
            }}
          />
          <Button
            variant="ghost"
            aria-label={EDITOR_TEXT.removeSort(index + 1)}
            onClick={() => {
              onChange(sorts.filter((_, at) => at !== index));
            }}
          >
            {EDITOR_TEXT.remove}
          </Button>
        </div>
      ))}
      <Button
        disabled={sorts.length >= max}
        onClick={() => {
          onChange([...sorts, { by: "created", descending: true }]);
        }}
      >
        {EDITOR_TEXT.addSort}
      </Button>
    </Fieldset>
  );
}

const VISITOR_ONS: ListingOn[] = ["title", "author", "created", "updated", "language", "field"];

/** The filters visitors may set: each a key of the page address, on a property or a field. */
export function VisitorFiltersEditor({
  filters,
  fields,
  max,
  errors,
  onChange,
}: {
  filters: ListingVisitorFilter[];
  fields: ListingFieldOption[];
  max: number;
  errors: ErrorsOf;
  onChange: (filters: ListingVisitorFilter[]) => void;
}) {
  const filterable = fields.filter((field) => visitorOperators("field", field).length > 0);
  const set = (index: number, filter: ListingVisitorFilter) => {
    onChange(filters.map((current, at) => (at === index ? filter : current)));
  };
  return (
    <>
      {filters.map((filter, index) => {
        const id = `visitor-filter-${String(index)}`;
        const at = `visitor_filters.${filter.key}`;
        const field = filter.on === "field" ? fields.find((candidate) => candidate.name === filter.field) : undefined;
        const ops = visitorOperators(filter.on, field);
        return (
          <Fieldset key={id} id={id} legend={filter.label === "" ? filter.key : filter.label} errors={errors(at)}>
            <Field id={`${id}-key`} label={EDITOR_TEXT.filterKey}>
              {(control) => (
                <TextInput
                  {...control}
                  value={filter.key}
                  onValueChange={(key) => {
                    set(index, { ...filter, key });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-label`} label={EDITOR_TEXT.filterLabel} errors={errors(`${at}.label`)}>
              {(control) => (
                <TextInput
                  {...control}
                  value={filter.label}
                  onValueChange={(label) => {
                    set(index, { ...filter, label });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-on`} label={EDITOR_TEXT.on}>
              {(control) => (
                <Select
                  {...control}
                  value={filter.on}
                  options={VISITOR_ONS.filter((on) => on !== "field" || filterable.length > 0).map((on) => ({ value: on, label: ON_LABELS[on] }))}
                  onValueChange={(value) => {
                    const on = value as ListingOn;
                    const chosen = on === "field" ? filterable[0] : undefined;
                    const next: ListingVisitorFilter = { key: filter.key, label: filter.label, on, op: visitorOperators(on, chosen)[0] ?? "eq", choices: filter.choices };
                    if (chosen !== undefined) {
                      next.field = chosen.name;
                    }
                    set(index, next);
                  }}
                />
              )}
            </Field>
            {filter.on === "field" && (
              <Field id={`${id}-field`} label={EDITOR_TEXT.field} errors={errors(`${at}.field`)}>
                {(control) => (
                  <Select
                    {...control}
                    value={filter.field ?? ""}
                    placeholder={EDITOR_TEXT.choose}
                    options={filterable.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
                    onValueChange={(name) => {
                      const chosen = filterable.find((candidate) => candidate.name === name);
                      set(index, { ...filter, field: name, op: visitorOperators("field", chosen)[0] ?? "eq" });
                    }}
                  />
                )}
              </Field>
            )}
            <Field id={`${id}-op`} label={EDITOR_TEXT.op} errors={errors(`${at}.op`)}>
              {(control) => (
                <Select
                  {...control}
                  value={filter.op}
                  options={ops.map((op) => ({ value: op, label: OP_LABELS[op] }))}
                  onValueChange={(op) => {
                    set(index, { ...filter, op: op as ListingOp });
                  }}
                />
              )}
            </Field>
            <ChoicesText
              id={`${id}-choices`}
              choices={filter.choices}
              errors={errors(`${at}.choices`)}
              onChange={(choices) => {
                set(index, { ...filter, choices });
              }}
            />
            <Button
              variant="ghost"
              aria-label={EDITOR_TEXT.removeFilter(filter.key)}
              onClick={() => {
                onChange(filters.filter((_, position) => position !== index));
              }}
            >
              {EDITOR_TEXT.remove}
            </Button>
          </Fieldset>
        );
      })}
      <Button
        disabled={filters.length >= max}
        onClick={() => {
          const key = uniqueKey("q", filters.map((filter) => filter.key));
          onChange([...filters, { key, label: "Search", on: "title", op: "contains", choices: [] }]);
        }}
      >
        {EDITOR_TEXT.addFilter}
      </Button>
    </>
  );
}

function ChoicesText({
  id,
  choices,
  errors,
  onChange,
}: {
  id: string;
  choices: { value: string; label: string }[];
  errors: string[];
  onChange: (choices: { value: string; label: string }[]) => void;
}) {
  const [text, setText] = useState(choicesToText(choices));
  return (
    <Field id={id} label={EDITOR_TEXT.choices} errors={errors}>
      {(control) => (
        <TextArea
          {...control}
          rows={3}
          value={text}
          onValueChange={(next) => {
            setText(next);
            onChange(choicesFromText(next));
          }}
        />
      )}
    </Field>
  );
}

/** The sort orders visitors may choose (`sort=<key>`). */
export function VisitorSortsEditor({
  sorts,
  fields,
  options,
  errors,
  onChange,
}: {
  sorts: { key: string; label: string; sort: ListingSort[] }[];
  fields: ListingFieldOption[];
  options: ListingOptions;
  errors: ErrorsOf;
  onChange: (sorts: { key: string; label: string; sort: ListingSort[] }[]) => void;
}) {
  const set = (index: number, choice: { key: string; label: string; sort: ListingSort[] }) => {
    onChange(sorts.map((current, at) => (at === index ? choice : current)));
  };
  return (
    <>
      {sorts.map((choice, index) => {
        const id = `visitor-sort-${String(index)}`;
        const at = `visitor_sorts.${choice.key}`;
        return (
          <Fieldset key={id} id={id} legend={choice.label === "" ? choice.key : choice.label} errors={errors(at)}>
            <Field id={`${id}-key`} label={EDITOR_TEXT.filterKey}>
              {(control) => (
                <TextInput
                  {...control}
                  value={choice.key}
                  onValueChange={(key) => {
                    set(index, { ...choice, key });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-label`} label={EDITOR_TEXT.filterLabel} errors={errors(`${at}.label`)}>
              {(control) => (
                <TextInput
                  {...control}
                  value={choice.label}
                  onValueChange={(label) => {
                    set(index, { ...choice, label });
                  }}
                />
              )}
            </Field>
            <SortList
              id={`${id}-sort`}
              sorts={choice.sort}
              fields={fields}
              max={options.limits.max_sorts}
              errors={errors(`${at}.sort`)}
              onChange={(sort) => {
                set(index, { ...choice, sort });
              }}
            />
            <Button
              variant="ghost"
              aria-label={EDITOR_TEXT.removeVisitorSort(choice.key)}
              onClick={() => {
                onChange(sorts.filter((_, position) => position !== index));
              }}
            >
              {EDITOR_TEXT.remove}
            </Button>
          </Fieldset>
        );
      })}
      <Button
        disabled={sorts.length >= options.limits.max_visitor_sorts}
        onClick={() => {
          const key = uniqueKey("newest", sorts.map((choice) => choice.key));
          onChange([...sorts, { key, label: "Newest", sort: [{ by: "created", descending: true }] }]);
        }}
      >
        {EDITOR_TEXT.addVisitorSort}
      </Button>
    </>
  );
}
