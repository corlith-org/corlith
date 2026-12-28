import type { SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { NumberInput, Select, TextArea, TextInput } from "../../../components/inputs";
import { CriteriaEditor, SortList, VisitorFiltersEditor, VisitorSortsEditor } from "../../../components/ListingEditor";
import { GroupsEditor } from "../../../components/ListingGroupsEditor";
import { ListingPreview } from "../../../components/ListingPreview";
import { PageHeader } from "../../../components/PageHeader";
import { TranslateLink } from "../../../components/TranslateLink";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { countCriteria, emptyListing, fieldsOf, followedBy, presentationsOf, sameField, without } from "../../../lib/listing";
import { messageId } from "../../../lib/messages";
import { LISTINGS_URL, listingUrl } from "../../../lib/routes";
import type { ListingDefinition, ListingFormProps, ListingShownField } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const LISTING_FORM_TEXT = {
  newTitle: messageId("admin-listings-form-new-title"),
  editTitle: messageId("admin-listings-form-edit-title"),
  description: messageId("admin-listings-form-description"),
  back: messageId("admin-listings-form-back"),
  basics: messageId("admin-listings-form-basics"),
  name: messageId("admin-listings-form-name"),
  nameHelp: messageId("admin-listings-form-name-help"),
  label: messageId("admin-listings-form-label"),
  about: messageId("admin-listings-form-about"),
  entityType: messageId("admin-listings-form-entity-type"),
  subtypes: messageId("admin-listings-form-subtypes"),
  criteria: messageId("admin-listings-form-criteria"),
  order: messageId("admin-listings-form-order"),
  pageSize: messageId("admin-listings-form-page-size"),
  paging: messageId("admin-listings-form-paging"),
  pagingPages: messageId("admin-listings-form-paging-pages"),
  pagingNone: messageId("admin-listings-form-paging-none"),
  visitors: messageId("admin-listings-form-visitors"),
  visitorFilters: messageId("admin-listings-form-visitor-filters"),
  visitorSorts: messageId("admin-listings-form-visitor-sorts"),
  parameter: messageId("admin-listings-form-parameter"),
  parameterNone: messageId("admin-listings-form-parameter-none"),
  parameterTerm: messageId("admin-listings-form-parameter-term"),
  parameterAuthor: messageId("admin-listings-form-parameter-author"),
  parameterField: messageId("admin-listings-form-parameter-field"),
  required: messageId("admin-listings-form-required"),
  show: messageId("admin-listings-form-show"),
  style: messageId("admin-listings-form-style"),
  stylePresentation: messageId("admin-listings-form-style-presentation"),
  styleFields: messageId("admin-listings-form-style-fields"),
  presentation: messageId("admin-listings-form-presentation"),
  fields: messageId("admin-listings-form-fields"),
  fieldsOf: messageId("admin-listings-form-fields-of"),
  groups: messageId("admin-listings-form-groups"),
  layout: messageId("admin-listings-form-layout"),
  table: messageId("admin-listings-form-table"),
  list: messageId("admin-listings-form-list"),
  emptyText: messageId("admin-listings-form-empty-text"),
  page: messageId("admin-listings-form-page"),
  hasPage: messageId("admin-listings-form-has-page"),
  path: messageId("admin-listings-form-path"),
  pageTitle: messageId("admin-listings-form-page-title"),
  pageDescription: messageId("admin-listings-form-page-description"),
  noindex: messageId("admin-listings-form-noindex"),
  breadcrumbs: messageId("admin-listings-form-breadcrumbs"),
  feed: messageId("admin-listings-form-feed"),
  feedNone: messageId("admin-listings-form-feed-none"),
  api: messageId("admin-listings-form-api"),
  save: messageId("admin-listings-form-save"),
  problems: messageId("admin-listings-form-problems"),
  choose: messageId("admin-listings-form-choose"),
};

/** Every problem the server reported, by key (the controls show theirs too). */
function Problems({ errors }: { errors: Record<string, string> }) {
  const t = useT();
  const entries = Object.entries(errors);
  if (entries.length === 0) {
    return null;
  }
  return (
    <section className="notice notice--error" aria-labelledby="listing-problems">
      <h2 id="listing-problems">{t(LISTING_FORM_TEXT.problems)}</h2>
      <ul>
        {entries.map(([key, message]) => (
          <li key={key}>
            <code>{key}</code> {message}
          </li>
        ))}
      </ul>
    </section>
  );
}

type ShownFields = Extract<ListingDefinition["show"], { style: "fields" }>;

/** Whether one column is shown. */
function ShownField({ id, label, field, show, max, onChange }: { id: string; label: string; field: ListingShownField; show: ShownFields; max: number; onChange: (show: ShownFields) => void }) {
  const checked = show.fields.some((shown) => sameField(shown, field));
  return (
    <CheckboxField
      id={id}
      label={label}
      checked={checked}
      disabled={!checked && show.fields.length >= max}
      onCheckedChange={(on) => {
        onChange({ ...show, fields: on ? [...show.fields, field] : show.fields.filter((shown) => !sameField(shown, field)) });
      }}
    />
  );
}

/** Create or change a listing, with a live preview of its first page. */
export default function ListingForm({ listing, options }: ListingFormProps) {
  const t = useT();
  const existing = listing !== null;
  const form = useAppForm<ListingDefinition>(listing ?? emptyListing(options));
  const data = form.data;
  const set = <K extends keyof ListingDefinition>(key: K, value: ListingDefinition[K]) => {
    form.set(key, value);
  };
  const type = options.entity_types.find((candidate) => candidate.name === data.entity_type);
  const fields = fieldsOf(options, data.entity_type, data.subtypes);
  const followed = followedBy(options, fields);
  const termFields = fields.filter((field) => field.terms);
  const presentations = presentationsOf(options, data.entity_type, data.subtypes);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (existing) {
      form.submit("put", listingUrl(data.name));
    } else {
      form.submit("post", LISTINGS_URL);
    }
  };
  const page = data.page;
  const show = data.show;
  const parameter = data.parameter;
  return (
    <>
      <PageHeader
        title={existing ? t(LISTING_FORM_TEXT.editTitle, { label: listing.label }) : t(LISTING_FORM_TEXT.newTitle)}
        description={t(LISTING_FORM_TEXT.description)}
        actions={
          <>
            {existing && <TranslateLink document={`listing.${listing.name}`} />}
            <ButtonLink href={LISTINGS_URL}>{t(LISTING_FORM_TEXT.back)}</ButtonLink>
          </>
        }
      />
      <Problems errors={form.errors} />
      <form className="form" onSubmit={onSubmit}>
        <section className="card" aria-labelledby="listing-basics">
          <h2 id="listing-basics">{t(LISTING_FORM_TEXT.basics)}</h2>
          <Field id="listing-label" label={t(LISTING_FORM_TEXT.label)} errors={form.error("label")} required>
            {(control) => (
              <TextInput
                {...control}
                value={data.label}
                onValueChange={(label) => {
                  set("label", label);
                }}
              />
            )}
          </Field>
          <Field id="listing-name" label={t(LISTING_FORM_TEXT.name)} description={t(LISTING_FORM_TEXT.nameHelp)} errors={form.error("name")} required>
            {(control) => (
              <TextInput
                {...control}
                value={data.name}
                readOnly={existing}
                onValueChange={(name) => {
                  set("name", name);
                }}
              />
            )}
          </Field>
          <Field id="listing-description" label={t(LISTING_FORM_TEXT.about)} errors={form.error("description")}>
            {(control) => (
              <TextArea
                {...control}
                rows={2}
                value={data.description}
                onValueChange={(description) => {
                  set("description", description);
                }}
              />
            )}
          </Field>
          <Field id="listing-entity-type" label={t(LISTING_FORM_TEXT.entityType)} errors={form.error("entity_type")}>
            {(control) => (
              <Select
                {...control}
                value={data.entity_type}
                options={options.entity_types.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
                onValueChange={(entityType) => {
                  form.update((previous) => ({ ...previous, entity_type: entityType, subtypes: [] }));
                }}
              />
            )}
          </Field>
          <Fieldset id="listing-subtypes" legend={t(LISTING_FORM_TEXT.subtypes)} errors={form.error("subtypes")}>
            {(type?.subtypes ?? []).map((subtype) => (
              <CheckboxField
                key={subtype.name}
                id={`listing-subtype-${subtype.name}`}
                label={subtype.label}
                checked={data.subtypes.includes(subtype.name)}
                onCheckedChange={(on) => {
                  form.update((previous) => ({
                    ...previous,
                    subtypes: on ? [...previous.subtypes, subtype.name] : previous.subtypes.filter((name) => name !== subtype.name),
                  }));
                }}
              />
            ))}
          </Fieldset>
        </section>
        <section className="card" aria-labelledby="listing-criteria">
          <h2 id="listing-criteria">{t(LISTING_FORM_TEXT.criteria)}</h2>
          <CriteriaEditor
            matching={data.criteria.match}
            items={data.criteria.items}
            path={[]}
            depth={1}
            fields={fields}
            options={options}
            errors={form.error}
            total={countCriteria(data.criteria.items)}
            onChange={(match, items) => {
              set("criteria", { match, items });
            }}
          />
        </section>
        <section className="card" aria-labelledby="listing-order">
          <h2 id="listing-order">{t(LISTING_FORM_TEXT.order)}</h2>
          <SortList
            id="listing-sort"
            sorts={data.sort}
            fields={fields}
            followed={followed}
            max={options.limits.max_sorts}
            errors={form.error("sort")}
            onChange={(sort) => {
              set("sort", sort);
            }}
          />
          <Field id="listing-page-size" label={t(LISTING_FORM_TEXT.pageSize)} errors={form.error("page_size")}>
            {(control) => (
              <NumberInput
                {...control}
                integer
                min={1}
                max={options.limits.max_page_size}
                value={data.page_size}
                onValueChange={(size) => {
                  set("page_size", size ?? 1);
                }}
              />
            )}
          </Field>
          <Field id="listing-paging" label={t(LISTING_FORM_TEXT.paging)}>
            {(control) => (
              <Select
                {...control}
                value={data.paging}
                options={[
                  { value: "pages", label: t(LISTING_FORM_TEXT.pagingPages) },
                  { value: "none", label: t(LISTING_FORM_TEXT.pagingNone) },
                ]}
                onValueChange={(paging) => {
                  set("paging", paging as ListingDefinition["paging"]);
                }}
              />
            )}
          </Field>
        </section>
        <section className="card" aria-labelledby="listing-visitors">
          <h2 id="listing-visitors">{t(LISTING_FORM_TEXT.visitors)}</h2>
          <Fieldset id="listing-visitor-filters" legend={t(LISTING_FORM_TEXT.visitorFilters)} errors={form.error("visitor_filters")}>
            <VisitorFiltersEditor
              filters={data.visitor_filters}
              fields={fields}
              followed={followed}
              max={options.limits.max_visitor_filters}
              errors={form.error}
              onChange={(filters) => {
                set("visitor_filters", filters);
              }}
            />
          </Fieldset>
          <Fieldset id="listing-visitor-sorts" legend={t(LISTING_FORM_TEXT.visitorSorts)} errors={form.error("visitor_sorts")}>
            <VisitorSortsEditor
              sorts={data.visitor_sorts}
              fields={fields}
              options={options}
              errors={form.error}
              onChange={(sorts) => {
                set("visitor_sorts", sorts);
              }}
            />
          </Fieldset>
          <Field id="listing-parameter" label={t(LISTING_FORM_TEXT.parameter)} errors={form.error("parameter")}>
            {(control) => (
              <Select
                {...control}
                value={parameter?.kind ?? ""}
                options={[
                  { value: "", label: t(LISTING_FORM_TEXT.parameterNone) },
                  ...(termFields.length > 0 ? [{ value: "term", label: t(LISTING_FORM_TEXT.parameterTerm) }] : []),
                  { value: "author", label: t(LISTING_FORM_TEXT.parameterAuthor) },
                ]}
                onValueChange={(kind) => {
                  form.update((previous) => {
                    const rest = without(previous, "parameter");
                    if (kind === "term") {
                      return { ...rest, parameter: { kind: "term", field: termFields[0]?.name ?? "", required: false } };
                    }
                    return kind === "author" ? { ...rest, parameter: { kind: "author", required: false } } : rest;
                  });
                }}
              />
            )}
          </Field>
          {parameter?.kind === "term" && (
            <Field id="listing-parameter-field" label={t(LISTING_FORM_TEXT.parameterField)} errors={form.error("parameter.field")}>
              {(control) => (
                <Select
                  {...control}
                  value={parameter.field}
                  options={termFields.map((field) => ({ value: field.name, label: field.label }))}
                  onValueChange={(field) => {
                    set("parameter", { ...parameter, field });
                  }}
                />
              )}
            </Field>
          )}
          {parameter !== undefined && (
            <CheckboxField
              id="listing-parameter-required"
              label={t(LISTING_FORM_TEXT.required)}
              checked={parameter.required}
              onCheckedChange={(required) => {
                set("parameter", { ...parameter, required });
              }}
            />
          )}
        </section>
        <section className="card" aria-labelledby="listing-show">
          <h2 id="listing-show">{t(LISTING_FORM_TEXT.show)}</h2>
          <Field id="listing-style" label={t(LISTING_FORM_TEXT.style)}>
            {(control) => (
              <Select
                {...control}
                value={show.style}
                options={[
                  { value: "presentation", label: t(LISTING_FORM_TEXT.stylePresentation) },
                  { value: "fields", label: t(LISTING_FORM_TEXT.styleFields) },
                ]}
                onValueChange={(style) => {
                  set("show", style === "fields" ? { style: "fields", fields: [], layout: "table" } : { style: "presentation" });
                }}
              />
            )}
          </Field>
          {show.style === "presentation" ? (
            <Field id="listing-presentation" label={t(LISTING_FORM_TEXT.presentation)} errors={form.error("show.presentation")}>
              {(control) => (
                <Select
                  {...control}
                  value={show.presentation ?? "summary"}
                  options={presentations.map((name) => ({ value: name, label: name }))}
                  onValueChange={(presentation) => {
                    set("show", { style: "presentation", presentation });
                  }}
                />
              )}
            </Field>
          ) : (
            <>
              <Fieldset id="listing-shown-fields" legend={t(LISTING_FORM_TEXT.fields)} errors={form.error("show.fields")}>
                {fields.map((field) => (
                  <ShownField key={field.name} id={`listing-shown-${field.name}`} label={field.label} field={field.name} show={show} max={options.limits.max_shown_fields} onChange={(next) => { set("show", next); }} />
                ))}
              </Fieldset>
              {followed.map((through) => {
                // The reference's own column shows the titles; a composition is for its own page.
                const offered = through.fields.filter((field) => field.field_type !== "composition");
                return (
                  offered.length > 0 && (
                    <Fieldset key={through.name} id={`listing-shown-of-${through.name}`} legend={t(LISTING_FORM_TEXT.fieldsOf, { reference: through.label })}>
                      {offered.map((field) => (
                        <ShownField
                          key={field.name}
                          id={`listing-shown-of-${through.name}-${field.name}`}
                          label={field.label}
                          field={{ through: through.name, field: field.name }}
                          show={show}
                          max={options.limits.max_shown_fields}
                          onChange={(next) => {
                            set("show", next);
                          }}
                        />
                      ))}
                    </Fieldset>
                  )
                );
              })}
              <Field id="listing-layout" label={t(LISTING_FORM_TEXT.layout)}>
                {(control) => (
                  <Select
                    {...control}
                    value={show.layout}
                    options={[
                      { value: "table", label: t(LISTING_FORM_TEXT.table) },
                      { value: "list", label: t(LISTING_FORM_TEXT.list) },
                    ]}
                    onValueChange={(layout) => {
                      set("show", { ...show, layout: layout as "table" | "list" });
                    }}
                  />
                )}
              </Field>
            </>
          )}
          <Field id="listing-empty-text" label={t(LISTING_FORM_TEXT.emptyText)} errors={form.error("empty_text")}>
            {(control) => (
              <TextInput
                {...control}
                value={data.empty_text}
                onValueChange={(text) => {
                  set("empty_text", text);
                }}
              />
            )}
          </Field>
        </section>
        <section className="card" aria-labelledby="listing-groups">
          <h2 id="listing-groups">{t(LISTING_FORM_TEXT.groups)}</h2>
          <GroupsEditor
            groups={data.groups}
            fields={fields}
            limits={options.limits}
            errors={form.error}
            onChange={(groups) => {
              form.update((previous) => {
                const rest = without(previous, "groups");
                return groups === undefined ? rest : { ...rest, groups };
              });
            }}
          />
        </section>
        <section className="card" aria-labelledby="listing-page">
          <h2 id="listing-page">{t(LISTING_FORM_TEXT.page)}</h2>
          <CheckboxField
            id="listing-has-page"
            label={t(LISTING_FORM_TEXT.hasPage)}
            checked={page !== undefined}
            onCheckedChange={(on) => {
              form.update((previous) => {
                const rest = without(previous, "page");
                return on ? { ...rest, page: { path: "", title: previous.label, description: "", noindex: false, feed: "none" } } : rest;
              });
            }}
          />
          {page !== undefined && (
            <>
              <Field id="listing-path" label={t(LISTING_FORM_TEXT.path)} errors={form.error("page.path")} required>
                {(control) => (
                  <TextInput
                    {...control}
                    value={page.path}
                    onValueChange={(path) => {
                      set("page", { ...page, path });
                    }}
                  />
                )}
              </Field>
              <Field id="listing-page-title" label={t(LISTING_FORM_TEXT.pageTitle)} errors={form.error("page.title")} required>
                {(control) => (
                  <TextInput
                    {...control}
                    value={page.title}
                    onValueChange={(title) => {
                      set("page", { ...page, title });
                    }}
                  />
                )}
              </Field>
              <Field id="listing-page-description" label={t(LISTING_FORM_TEXT.pageDescription)} errors={form.error("page.description")}>
                {(control) => (
                  <TextArea
                    {...control}
                    rows={2}
                    value={page.description}
                    onValueChange={(description) => {
                      set("page", { ...page, description });
                    }}
                  />
                )}
              </Field>
              <CheckboxField
                id="listing-noindex"
                label={t(LISTING_FORM_TEXT.noindex)}
                checked={page.noindex}
                onCheckedChange={(noindex) => {
                  set("page", { ...page, noindex });
                }}
              />
              <CheckboxField
                id="listing-breadcrumbs"
                label={t(LISTING_FORM_TEXT.breadcrumbs)}
                checked={page.breadcrumbs ?? false}
                onCheckedChange={(breadcrumbs) => {
                  set("page", { ...page, breadcrumbs });
                }}
              />
              <Field id="listing-feed" label={t(LISTING_FORM_TEXT.feed)} errors={form.error("page.feed")}>
                {(control) => (
                  <Select
                    {...control}
                    value={page.feed}
                    options={[
                      { value: "none", label: t(LISTING_FORM_TEXT.feedNone) },
                      { value: "atom", label: t("admin-listings-feed-atom") },
                      { value: "rss", label: t("admin-listings-feed-rss") },
                    ]}
                    onValueChange={(feed) => {
                      set("page", { ...page, feed: feed as "none" | "atom" | "rss" });
                    }}
                  />
                )}
              </Field>
            </>
          )}
          <CheckboxField
            id="listing-api"
            label={t(LISTING_FORM_TEXT.api)}
            checked={data.api}
            onCheckedChange={(api) => {
              set("api", api);
            }}
          />
        </section>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t(LISTING_FORM_TEXT.save)}
          </Button>
        </div>
      </form>
      <ListingPreview listing={data} />
    </>
  );
}
