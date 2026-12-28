import { useState } from "react";
import { useT } from "../hooks/useMessages";
import {
  choicesFromText,
  choicesToText,
  criterionKey,
  defaultValue,
  followedBy,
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
  type Followed,
} from "../lib/listing";
import { messageId } from "../lib/messages";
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
  match: messageId("admin-listings-editor-match"),
  all: messageId("admin-listings-editor-all"),
  any: messageId("admin-listings-editor-any"),
  addCondition: messageId("admin-listings-editor-add-condition"),
  addConditionTo: messageId("admin-listings-editor-add-condition-to"),
  addGroup: messageId("admin-listings-editor-add-group"),
  addGroupTo: messageId("admin-listings-editor-add-group-to"),
  remove: messageId("admin-listings-editor-remove"),
  removeCondition: messageId("admin-listings-editor-remove-condition"),
  removeGroup: messageId("admin-listings-editor-remove-group"),
  whose: messageId("admin-listings-editor-whose"),
  itself: messageId("admin-listings-editor-itself"),
  sortThrough: messageId("admin-listings-editor-sort-through"),
  on: messageId("admin-listings-editor-on"),
  field: messageId("admin-listings-editor-field"),
  op: messageId("admin-listings-editor-op"),
  value: messageId("admin-listings-editor-value"),
  valueList: messageId("admin-listings-editor-value-list"),
  days: messageId("admin-listings-editor-days"),
  choose: messageId("admin-listings-editor-choose"),
  pageLanguage: messageId("admin-listings-editor-page-language"),
  condition: messageId("admin-listings-editor-condition"),
  group: messageId("admin-listings-editor-group"),
  full: messageId("admin-listings-editor-full"),
  sortBy: messageId("admin-listings-editor-sort-by"),
  descending: messageId("admin-listings-editor-descending"),
  addSort: messageId("admin-listings-editor-add-sort"),
  removeSort: messageId("admin-listings-editor-remove-sort"),
  sortKey: messageId("admin-listings-editor-sort-key"),
  filterKey: messageId("admin-listings-editor-filter-key"),
  filterLabel: messageId("admin-listings-editor-filter-label"),
  defaultFilterLabel: messageId("admin-listings-editor-default-filter-label"),
  defaultSortLabel: messageId("admin-listings-editor-default-sort-label"),
  choices: messageId("admin-listings-editor-choices"),
  addFilter: messageId("admin-listings-editor-add-filter"),
  removeFilter: messageId("admin-listings-editor-remove-filter"),
  addVisitorSort: messageId("admin-listings-editor-add-visitor-sort"),
  removeVisitorSort: messageId("admin-listings-editor-remove-visitor-sort"),
};

export const ON_LABELS: Record<ListingOn, string> = {
  title: messageId("admin-listings-on-title"),
  published: messageId("admin-listings-on-published"),
  author: messageId("admin-listings-on-author"),
  created: messageId("admin-listings-on-created"),
  updated: messageId("admin-listings-on-updated"),
  language: messageId("admin-listings-on-language"),
  field: messageId("admin-listings-on-field"),
};

export const OP_LABELS: Record<ListingOp, string> = {
  eq: messageId("admin-listings-op-eq"),
  ne: messageId("admin-listings-op-ne"),
  in: messageId("admin-listings-op-in"),
  contains: messageId("admin-listings-op-contains"),
  gt: messageId("admin-listings-op-gt"),
  gte: messageId("admin-listings-op-gte"),
  lt: messageId("admin-listings-op-lt"),
  lte: messageId("admin-listings-op-lte"),
  is_null: messageId("admin-listings-op-is-null"),
  is_not_null: messageId("admin-listings-op-is-not-null"),
  within_days: messageId("admin-listings-op-within-days"),
  upcoming: messageId("admin-listings-op-upcoming"),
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
  const t = useT();
  const input = valueInput(condition.on, kind, condition.op);
  if (input === "none") {
    return null;
  }
  const value = condition.value;
  const label = input === "list" ? t(EDITOR_TEXT.valueList) : input === "days" ? t(EDITOR_TEXT.days) : t(EDITOR_TEXT.value);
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
                  { value: "true", label: t("common-yes") },
                  { value: "false", label: t("common-no") },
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
                options={[{ value: "page", label: t(EDITOR_TEXT.pageLanguage) }, ...options.languages.map((language) => ({ value: language.code, label: language.name }))]}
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

/** Whose property or field is meant: the listed item's, or that of an item a reference names. */
function Whose({ id, value, followed, errors, onChange }: { id: string; value: string | undefined; followed: Followed[]; errors: string[]; onChange: (through: Followed | undefined) => void }) {
  const t = useT();
  if (followed.length === 0 && value === undefined) {
    return null;
  }
  return (
    <Field id={id} label={t(EDITOR_TEXT.whose)} errors={errors}>
      {(control) => (
        <Select
          {...control}
          value={value ?? ""}
          options={[{ value: "", label: t(EDITOR_TEXT.itself) }, ...followed.map((field) => ({ value: field.name, label: field.label }))]}
          onValueChange={(name) => {
            onChange(followed.find((field) => field.name === name));
          }}
        />
      )}
    </Field>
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
  const t = useT();
  const number = path.map((index) => String(index + 1)).join(".");
  const id = `criterion-${path.join("-")}`;
  const key = criterionKey(path);
  const followed = followedBy(options, fields);
  const through = followed.find((candidate) => candidate.name === condition.through);
  const own = condition.through === undefined ? fields : (through?.fields ?? []);
  const selectable = own.filter((field) => field.kind !== "opaque");
  const field = condition.on === "field" ? own.find((candidate) => candidate.name === condition.field) : undefined;
  const ons: ListingOn[] = [...options.properties.map((property) => property.name), ...(selectable.length > 0 ? (["field"] as const) : [])];
  const reset = (on: ListingOn, chosen: ListingFieldOption | undefined) => {
    const next = newCondition(options, on, chosen);
    onChange(condition.through === undefined ? next : { ...next, through: condition.through });
  };
  return (
    <Fieldset id={id} legend={t(EDITOR_TEXT.condition, { number })} errors={errors(key)} className="listing-condition">
      <Whose
        id={`${id}-through`}
        value={condition.through}
        followed={followed}
        errors={errors(`${key}.through`)}
        onChange={(chosen) => {
          const next = newCondition(options, "title", undefined);
          onChange(chosen === undefined ? next : { ...next, through: chosen.name });
        }}
      />
      <Field id={`${id}-on`} label={t(EDITOR_TEXT.on)}>
        {(control) => (
          <Select
            {...control}
            value={condition.on}
            options={ons.map((on) => ({ value: on, label: t(ON_LABELS[on]) }))}
            onValueChange={(on) => {
              reset(on as ListingOn, on === "field" ? selectable[0] : undefined);
            }}
          />
        )}
      </Field>
      {condition.on === "field" && (
        <Field id={`${id}-field`} label={t(EDITOR_TEXT.field)} errors={errors(`${key}.field`)}>
          {(control) => (
            <Select
              {...control}
              value={condition.field ?? ""}
              placeholder={t(EDITOR_TEXT.choose)}
              options={selectable.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
              onValueChange={(name) => {
                reset("field", selectable.find((candidate) => candidate.name === name));
              }}
            />
          )}
        </Field>
      )}
      <Field id={`${id}-op`} label={t(EDITOR_TEXT.op)}>
        {(control) => (
          <Select
            {...control}
            value={condition.op}
            options={operatorsFor(options, condition.on, field).map((op) => ({ value: op, label: t(OP_LABELS[op]) }))}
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
      <Button variant="ghost" aria-label={t(EDITOR_TEXT.removeCondition, { number })} onClick={onRemove}>
        {t(EDITOR_TEXT.remove)}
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
  const t = useT();
  const id = path.length === 0 ? "criteria" : `criterion-${path.join("-")}`;
  const full = total >= options.limits.max_criteria;
  const update = (index: number, criterion: ListingCriterion) => {
    onChange(matching, updateAt(items, [index], () => criterion));
  };
  return (
    <div className="listing-criteria">
      <Field id={`${id}-match`} label={t(EDITOR_TEXT.match)}>
        {(control) => (
          <Select
            {...control}
            value={matching}
            options={[
              { value: "all", label: t(EDITOR_TEXT.all) },
              { value: "any", label: t(EDITOR_TEXT.any) },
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
                <Fieldset id={`criterion-${here.join("-")}`} legend={t(EDITOR_TEXT.group, { number: here.map((at) => String(at + 1)).join(".") })} errors={errors(criterionKey(here))}>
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
                  <Button variant="ghost" aria-label={t(EDITOR_TEXT.removeGroup, { number: here.map((at) => String(at + 1)).join(".") })} onClick={() => { onChange(matching, removeAt(items, [index])); }}>
                    {t(EDITOR_TEXT.remove)}
                  </Button>
                </Fieldset>
              )}
            </li>
          );
        })}
      </ol>
      {full && <p>{t(EDITOR_TEXT.full, { max: options.limits.max_criteria })}</p>}
      <div className="form__actions">
        <Button
          disabled={full}
          aria-label={path.length === 0 ? t(EDITOR_TEXT.addCondition) : t(EDITOR_TEXT.addConditionTo, { group: path.map((at) => String(at + 1)).join(".") })}
          onClick={() => {
            onChange(matching, [...items, newCondition(options, "published", undefined)]);
          }}
        >
          {t(EDITOR_TEXT.addCondition)}
        </Button>
        {depth < options.limits.max_depth && (
          <Button
            disabled={full}
            aria-label={path.length === 0 ? t(EDITOR_TEXT.addGroup) : t(EDITOR_TEXT.addGroupTo, { group: path.map((at) => String(at + 1)).join(".") })}
            onClick={() => {
              onChange(matching, [...items, { kind: "group", match: "any", items: [] }]);
            }}
          >
            {t(EDITOR_TEXT.addGroup)}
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
  followed = [],
  max,
  errors,
  onChange,
}: {
  id: string;
  sorts: ListingSort[];
  fields: ListingFieldOption[];
  /** The reference fields whose items may give a key. */
  followed?: Followed[];
  max: number;
  errors: string[];
  onChange: (sorts: ListingSort[]) => void;
}) {
  const t = useT();
  // Every key there may be, each named by its position.
  const properties = ["created", "updated", "title"] as const;
  const keysOf = (from: ListingFieldOption[], name: (label: string) => string, through: Pick<ListingSort, "through">) => [
    ...properties.map((by) => ({ label: name(t(ON_LABELS[by])), key: { ...through, by } })),
    ...from.filter((field) => field.sortable).map((field) => ({ label: name(field.label), key: { ...through, by: "field" as const, field: field.name } })),
  ];
  const keys: { label: string; key: Omit<ListingSort, "descending"> }[] = [
    ...keysOf(fields, (label) => label, {}),
    ...followed.flatMap((through) => keysOf(through.fields, (label) => t(EDITOR_TEXT.sortThrough, { reference: through.label, field: label }), { through: through.name })),
  ];
  const valueOf = (key: Omit<ListingSort, "descending">) => [...(key.through === undefined ? [] : ["through", key.through]), key.by, ...(key.field === undefined ? [] : [key.field])].join(":");
  const set = (index: number, sort: ListingSort) => {
    onChange(sorts.map((current, at) => (at === index ? sort : current)));
  };
  return (
    <Fieldset id={id} legend={t(EDITOR_TEXT.sortBy)} errors={errors}>
      {sorts.map((sort, index) => (
        <div key={`${id}-${String(index)}`} className="listing-sort" role="group" aria-label={t(EDITOR_TEXT.sortKey, { number: String(index + 1) })}>
          <Field id={`${id}-${String(index)}-by`} label={t(EDITOR_TEXT.sortKey, { number: String(index + 1) })}>
            {(control) => (
              <Select
                {...control}
                value={valueOf(sort)}
                options={keys.map(({ label, key }) => ({ value: valueOf(key), label }))}
                onValueChange={(value) => {
                  const chosen = keys.find(({ key }) => valueOf(key) === value);
                  if (chosen !== undefined) {
                    set(index, { ...chosen.key, descending: sort.descending });
                  }
                }}
              />
            )}
          </Field>
          <CheckboxField
            id={`${id}-${String(index)}-descending`}
            label={t(EDITOR_TEXT.descending)}
            checked={sort.descending}
            onCheckedChange={(descending) => {
              set(index, { ...sort, descending });
            }}
          />
          <Button
            variant="ghost"
            aria-label={t(EDITOR_TEXT.removeSort, { number: String(index + 1) })}
            onClick={() => {
              onChange(sorts.filter((_, at) => at !== index));
            }}
          >
            {t(EDITOR_TEXT.remove)}
          </Button>
        </div>
      ))}
      <Button
        disabled={sorts.length >= max}
        onClick={() => {
          onChange([...sorts, { by: "created", descending: true }]);
        }}
      >
        {t(EDITOR_TEXT.addSort)}
      </Button>
    </Fieldset>
  );
}

const VISITOR_ONS: ListingOn[] = ["title", "author", "created", "updated", "language", "field"];

/** The filters visitors may set: each a key of the page address, on a property or a field. */
export function VisitorFiltersEditor({
  filters,
  fields,
  followed = [],
  max,
  errors,
  onChange,
}: {
  filters: ListingVisitorFilter[];
  fields: ListingFieldOption[];
  followed?: Followed[];
  max: number;
  errors: ErrorsOf;
  onChange: (filters: ListingVisitorFilter[]) => void;
}) {
  const t = useT();
  const set = (index: number, filter: ListingVisitorFilter) => {
    onChange(filters.map((current, at) => (at === index ? filter : current)));
  };
  return (
    <>
      {filters.map((filter, index) => {
        const id = `visitor-filter-${String(index)}`;
        const at = `visitor_filters.${filter.key}`;
        const own = filter.through === undefined ? fields : (followed.find((candidate) => candidate.name === filter.through)?.fields ?? []);
        const filterable = own.filter((field) => visitorOperators("field", field).length > 0);
        const field = filter.on === "field" ? own.find((candidate) => candidate.name === filter.field) : undefined;
        const ops = visitorOperators(filter.on, field);
        return (
          <Fieldset key={id} id={id} legend={filter.label === "" ? filter.key : filter.label} errors={errors(at)}>
            <Field id={`${id}-key`} label={t(EDITOR_TEXT.filterKey)}>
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
            <Field id={`${id}-label`} label={t(EDITOR_TEXT.filterLabel)} errors={errors(`${at}.label`)}>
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
            <Whose
              id={`${id}-through`}
              value={filter.through}
              followed={followed}
              errors={[]}
              onChange={(chosen) => {
                const next: ListingVisitorFilter = { key: filter.key, label: filter.label, on: "title", op: "contains", choices: filter.choices };
                set(index, chosen === undefined ? next : { ...next, through: chosen.name });
              }}
            />
            <Field id={`${id}-on`} label={t(EDITOR_TEXT.on)}>
              {(control) => (
                <Select
                  {...control}
                  value={filter.on}
                  options={VISITOR_ONS.filter((on) => on !== "field" || filterable.length > 0).map((on) => ({ value: on, label: t(ON_LABELS[on]) }))}
                  onValueChange={(value) => {
                    const on = value as ListingOn;
                    const chosen = on === "field" ? filterable[0] : undefined;
                    const next: ListingVisitorFilter = { key: filter.key, label: filter.label, on, op: visitorOperators(on, chosen)[0] ?? "eq", choices: filter.choices };
                    if (chosen !== undefined) {
                      next.field = chosen.name;
                    }
                    if (filter.through !== undefined) {
                      next.through = filter.through;
                    }
                    set(index, next);
                  }}
                />
              )}
            </Field>
            {filter.on === "field" && (
              <Field id={`${id}-field`} label={t(EDITOR_TEXT.field)} errors={errors(`${at}.field`)}>
                {(control) => (
                  <Select
                    {...control}
                    value={filter.field ?? ""}
                    placeholder={t(EDITOR_TEXT.choose)}
                    options={filterable.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
                    onValueChange={(name) => {
                      const chosen = filterable.find((candidate) => candidate.name === name);
                      set(index, { ...filter, field: name, op: visitorOperators("field", chosen)[0] ?? "eq" });
                    }}
                  />
                )}
              </Field>
            )}
            <Field id={`${id}-op`} label={t(EDITOR_TEXT.op)} errors={errors(`${at}.op`)}>
              {(control) => (
                <Select
                  {...control}
                  value={filter.op}
                  options={ops.map((op) => ({ value: op, label: t(OP_LABELS[op]) }))}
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
              aria-label={t(EDITOR_TEXT.removeFilter, { key: filter.key })}
              onClick={() => {
                onChange(filters.filter((_, position) => position !== index));
              }}
            >
              {t(EDITOR_TEXT.remove)}
            </Button>
          </Fieldset>
        );
      })}
      <Button
        disabled={filters.length >= max}
        onClick={() => {
          const key = uniqueKey("q", filters.map((filter) => filter.key));
          onChange([...filters, { key, label: t(EDITOR_TEXT.defaultFilterLabel), on: "title", op: "contains", choices: [] }]);
        }}
      >
        {t(EDITOR_TEXT.addFilter)}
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
  const t = useT();
  const [text, setText] = useState(choicesToText(choices));
  return (
    <Field id={id} label={t(EDITOR_TEXT.choices)} errors={errors}>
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
  const t = useT();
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
            <Field id={`${id}-key`} label={t(EDITOR_TEXT.filterKey)}>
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
            <Field id={`${id}-label`} label={t(EDITOR_TEXT.filterLabel)} errors={errors(`${at}.label`)}>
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
              followed={followedBy(options, fields)}
              max={options.limits.max_sorts}
              errors={errors(`${at}.sort`)}
              onChange={(sort) => {
                set(index, { ...choice, sort });
              }}
            />
            <Button
              variant="ghost"
              aria-label={t(EDITOR_TEXT.removeVisitorSort, { key: choice.key })}
              onClick={() => {
                onChange(sorts.filter((_, position) => position !== index));
              }}
            >
              {t(EDITOR_TEXT.remove)}
            </Button>
          </Fieldset>
        );
      })}
      <Button
        disabled={sorts.length >= options.limits.max_visitor_sorts}
        onClick={() => {
          const key = uniqueKey("newest", sorts.map((choice) => choice.key));
          onChange([...sorts, { key, label: t(EDITOR_TEXT.defaultSortLabel), sort: [{ by: "created", descending: true }] }]);
        }}
      >
        {t(EDITOR_TEXT.addVisitorSort)}
      </Button>
    </>
  );
}
