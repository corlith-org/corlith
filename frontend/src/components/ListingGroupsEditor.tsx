import { useT } from "../hooks/useMessages";
import { FIGURES, figuresOf, groupable, measurable, newGroups } from "../lib/listing";
import { messageId } from "../lib/messages";
import type { ListingFieldOption, ListingFigure, ListingGroupsDefinition, ListingOptions, ListingTotal } from "../types/contract";
import { Button } from "./Button";
import { CheckboxField, Field, Fieldset } from "./Field";
import { NumberInput, Select } from "./inputs";
import type { ErrorsOf } from "./ListingEditor";

const TEXT = {
  has: messageId("admin-listings-groups-has"),
  help: messageId("admin-listings-groups-help"),
  field: messageId("admin-listings-groups-field"),
  none: messageId("admin-listings-groups-no-field"),
  totals: messageId("admin-listings-groups-totals"),
  total: messageId("admin-listings-groups-total"),
  of: messageId("admin-listings-groups-of"),
  addTotal: messageId("admin-listings-groups-add-total"),
  removeTotal: messageId("admin-listings-groups-remove-total"),
  order: messageId("admin-listings-groups-order"),
  byName: messageId("admin-listings-groups-by-name"),
  byCount: messageId("admin-listings-groups-by-count"),
  descending: messageId("admin-listings-editor-descending"),
  limit: messageId("admin-listings-groups-limit"),
  layout: messageId("admin-listings-form-layout"),
  table: messageId("admin-listings-form-table"),
  list: messageId("admin-listings-form-list"),
  remove: messageId("admin-listings-editor-remove"),
};

const FIGURE_LABELS: Record<ListingFigure, string> = {
  count: messageId("admin-listings-groups-figure-count"),
  sum: messageId("admin-listings-groups-figure-sum"),
  average: messageId("admin-listings-groups-figure-average"),
  minimum: messageId("admin-listings-groups-figure-minimum"),
  maximum: messageId("admin-listings-groups-figure-maximum"),
};

/** Whether a listing shows groups of its items, by which field, and what is said of each. */
export function GroupsEditor({
  groups,
  fields,
  limits,
  errors,
  onChange,
}: {
  groups: ListingGroupsDefinition | undefined;
  fields: ListingFieldOption[];
  limits: ListingOptions["limits"];
  errors: ErrorsOf;
  onChange: (groups: ListingGroupsDefinition | undefined) => void;
}) {
  const t = useT();
  const by = fields.filter(groupable);
  const measured = fields.filter(measurable);
  const first = by[0];
  const setTotal = (index: number, total: ListingTotal) => {
    if (groups !== undefined) {
      onChange({ ...groups, totals: groups.totals.map((current, at) => (at === index ? total : current)) });
    }
  };
  return (
    <>
      <CheckboxField
        id="listing-has-groups"
        label={t(TEXT.has)}
        description={first === undefined ? t(TEXT.none) : t(TEXT.help)}
        checked={groups !== undefined}
        disabled={groups === undefined && first === undefined}
        onCheckedChange={(on) => {
          onChange(on && first !== undefined ? newGroups(first) : undefined);
        }}
      />
      {groups !== undefined && (
        <>
          <Field id="listing-groups-field" label={t(TEXT.field)} errors={errors("groups.field")}>
            {(control) => (
              <Select
                {...control}
                value={groups.field}
                options={by.map((field) => ({ value: field.name, label: field.label }))}
                onValueChange={(field) => {
                  onChange({ ...groups, field });
                }}
              />
            )}
          </Field>
          <Fieldset id="listing-groups-totals" legend={t(TEXT.totals)} errors={errors("groups.totals")}>
            {groups.totals.map((total, index) => {
              const id = `listing-groups-total-${String(index)}`;
              const number = String(index + 1);
              const offered = measured.filter((field) => figuresOf(field).includes(total.of));
              return (
                <div key={id} className="listing-sort" role="group" aria-label={t(TEXT.total, { number })}>
                  <Field id={id} label={t(TEXT.total, { number })} errors={errors(`groups.totals.${String(index)}`)}>
                    {(control) => (
                      <Select
                        {...control}
                        value={total.of}
                        options={FIGURES.filter((of) => of === "count" || measured.some((field) => figuresOf(field).includes(of))).map((of) => ({ value: of, label: t(FIGURE_LABELS[of]) }))}
                        onValueChange={(value) => {
                          const of = value as ListingFigure;
                          const suits = measured.filter((field) => figuresOf(field).includes(of));
                          const field = suits.find((candidate) => candidate.name === total.field) ?? suits[0];
                          setTotal(index, of === "count" || field === undefined ? { of } : { of, field: field.name });
                        }}
                      />
                    )}
                  </Field>
                  {total.of !== "count" && (
                    <Field id={`${id}-field`} label={t(TEXT.of)}>
                      {(control) => (
                        <Select
                          {...control}
                          value={total.field ?? ""}
                          options={offered.map((field) => ({ value: field.name, label: field.label }))}
                          onValueChange={(field) => {
                            setTotal(index, { of: total.of, field });
                          }}
                        />
                      )}
                    </Field>
                  )}
                  <Button
                    variant="ghost"
                    aria-label={t(TEXT.removeTotal, { number })}
                    disabled={groups.totals.length === 1}
                    onClick={() => {
                      onChange({ ...groups, totals: groups.totals.filter((_, at) => at !== index) });
                    }}
                  >
                    {t(TEXT.remove)}
                  </Button>
                </div>
              );
            })}
            <Button
              disabled={groups.totals.length >= limits.max_totals}
              onClick={() => {
                const field = measured[0];
                const of = field === undefined ? undefined : figuresOf(field)[0];
                onChange({ ...groups, totals: [...groups.totals, field === undefined || of === undefined ? { of: "count" } : { of, field: field.name }] });
              }}
            >
              {t(TEXT.addTotal)}
            </Button>
          </Fieldset>
          <Field id="listing-groups-order" label={t(TEXT.order)}>
            {(control) => (
              <Select
                {...control}
                value={groups.order}
                options={[
                  { value: "name", label: t(TEXT.byName) },
                  { value: "count", label: t(TEXT.byCount) },
                ]}
                onValueChange={(order) => {
                  onChange({ ...groups, order: order as ListingGroupsDefinition["order"] });
                }}
              />
            )}
          </Field>
          <CheckboxField
            id="listing-groups-descending"
            label={t(TEXT.descending)}
            checked={groups.descending}
            onCheckedChange={(descending) => {
              onChange({ ...groups, descending });
            }}
          />
          <Field id="listing-groups-limit" label={t(TEXT.limit)} errors={errors("groups.limit")}>
            {(control) => (
              <NumberInput
                {...control}
                integer
                min={1}
                max={limits.max_groups}
                value={groups.limit}
                onValueChange={(limit) => {
                  onChange({ ...groups, limit: limit ?? 1 });
                }}
              />
            )}
          </Field>
          <Field id="listing-groups-layout" label={t(TEXT.layout)}>
            {(control) => (
              <Select
                {...control}
                value={groups.layout}
                options={[
                  { value: "table", label: t(TEXT.table) },
                  { value: "list", label: t(TEXT.list) },
                ]}
                onValueChange={(layout) => {
                  onChange({ ...groups, layout: layout as ListingGroupsDefinition["layout"] });
                }}
              />
            )}
          </Field>
        </>
      )}
    </>
  );
}
