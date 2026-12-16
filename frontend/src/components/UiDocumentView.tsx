import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { useAppForm } from "../hooks/useAppForm";
import { useT } from "../hooks/useMessages";
import { isSensitiveField, visibleLabel } from "../lib/sensitive";
import { resolvePluginHref } from "../lib/url";
import type { UiDocument } from "../types/ui-document";
import { Button } from "./Button";
import { DataTable } from "./DataTable";
import { CheckboxField, Field } from "./Field";
import { Notice, type NoticeLevel } from "./display";
import { NumberInput, Select, TextArea, TextInput } from "./inputs";

/** `UI_VERSION` of the plugin SDK: the only document format this renderer knows. */
export const UI_VERSION = 1;
/**
 * `FORM_ERROR_FIELD` of the host: a plugin's rejection of submitted input (its `invalid`
 * error) arrives under this key and is shown on the form.
 */
export const FORM_ERROR_FIELD = "form";
/** `MAX_DEPTH` of the plugin SDK: sections nested deeper are not rendered. */
export const MAX_DEPTH = 8;
/** At most this many children of one node, rows, items or fields are rendered (`MAX_ELEMENTS`). */
export const MAX_CHILDREN = 5000;

// Plugin documents are untrusted JSON. The host validates them against the SDK's serde
// types, but every value is re-checked here regardless of the static type, and strings are
// only ever rendered as React text, never as HTML.
type Untrusted = Record<string, unknown>;

const isRecord = (value: unknown): value is Untrusted =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const text = (value: unknown): string => (typeof value === "string" ? value : "");

const list = (value: unknown): unknown[] => (Array.isArray(value) ? value.slice(0, MAX_CHILDREN) : []);

const LEVELS: readonly NoticeLevel[] = ["info", "success", "warning", "error"];
const noticeLevel = (value: unknown): NoticeLevel => LEVELS.find((level) => level === value) ?? "info";

/**
 * Document heading levels are 1–6; the page title is the page's only `<h1>`, so every level
 * is shifted down by one (1 → h2, …, 5 and 6 → h6).
 */
function Heading({ level, children }: { level: unknown; children: string }) {
  const n = typeof level === "number" && Number.isFinite(level) ? Math.min(6, Math.max(2, Math.trunc(level) + 1)) : 2;
  switch (n) {
    case 2:
      return <h2>{children}</h2>;
    case 3:
      return <h3>{children}</h3>;
    case 4:
      return <h4>{children}</h4>;
    case 5:
      return <h5>{children}</h5>;
    default:
      return <h6>{children}</h6>;
  }
}

interface NodesProps {
  nodes: unknown;
  pluginId: string;
  depth: number;
}

function Nodes({ nodes, pluginId, depth }: NodesProps) {
  if (depth > MAX_DEPTH) {
    return null;
  }
  return (
    <>
      {list(nodes).map((node, index) => (
        // Document nodes have no ids; their position in the (static) document is their identity.
        <UiNodeView key={index} node={node} pluginId={pluginId} depth={depth} />
      ))}
    </>
  );
}

function UiNodeView({ node, pluginId, depth }: { node: unknown; pluginId: string; depth: number }) {
  const t = useT();
  if (!isRecord(node)) {
    return null;
  }
  switch (node.type) {
    case "heading":
      return <Heading level={node.level}>{text(node.text)}</Heading>;
    case "text":
      return <p className="prewrap">{text(node.text)}</p>;
    case "key_value":
      return (
        <dl className="key-value">
          {list(node.items)
            .filter(isRecord)
            .map((item, index) => (
              <div key={index} className="key-value__item">
                <dt>{text(item.key)}</dt>
                <dd>{text(item.value)}</dd>
              </div>
            ))}
        </dl>
      );
    case "table": {
      const columns = list(node.columns).map(text);
      const rows = list(node.rows).map((row, index) => ({ index, cells: list(row).map(text) }));
      return (
        <DataTable
          caption={t("admin-plugins-ui-table")}
          columns={columns.map((header, column) => ({
            key: String(column),
            header,
            render: (row: { cells: string[] }) => row.cells[column] ?? "",
          }))}
          rows={rows}
          rowKey={(row) => String(row.index)}
          empty={t("admin-plugins-ui-no-rows")}
        />
      );
    }
    case "notice":
      return <Notice level={noticeLevel(node.level)}>{text(node.text)}</Notice>;
    case "link": {
      const href = resolvePluginHref(pluginId, node.href);
      const label = text(node.text);
      // A link leaving this plugin's mount is shown as plain text, never followed.
      return <p>{href === null ? label : <Link href={href}>{label}</Link>}</p>;
    }
    case "form": {
      const action = resolvePluginHref(pluginId, node.action);
      if (action === null) {
        return <Notice level="warning">{t("admin-plugins-ui-form-blocked-notice")}</Notice>;
      }
      return <UiFormView form={node} action={action} />;
    }
    case "section": {
      const title = text(node.title);
      return (
        <section className="ui-section">
          {title !== "" && <h2>{title}</h2>}
          <Nodes nodes={node.children} pluginId={pluginId} depth={depth + 1} />
        </section>
      );
    }
    default:
      // Unknown node types (e.g. from a newer document version) render nothing.
      return null;
  }
}

type InputValue = string | number | boolean | null;

interface FieldSpec {
  name: string;
  label: string;
  description: string | undefined;
  required: boolean;
  kind: string;
  value: InputValue;
  maxLength: number | undefined;
  min: number | undefined;
  max: number | undefined;
  options: { value: string; label: string }[];
}

// Field names become keys of the submitted body: the SDK's rule, which also excludes
// `__proto__` and friends.
const FIELD_NAME = /^[a-z][a-z0-9_]{0,63}$/;

const optionalNumber = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined;

function initialValue(kind: string, input: Untrusted): InputValue {
  switch (kind) {
    case "checkbox":
      return input.checked === true;
    case "number":
      return optionalNumber(input.value) ?? null;
    default:
      return text(input.value);
  }
}

function fieldSpecs(fields: unknown): FieldSpec[] {
  const seen = new Set<string>();
  const specs: FieldSpec[] = [];
  for (const field of list(fields)) {
    if (!isRecord(field) || typeof field.name !== "string" || !FIELD_NAME.test(field.name) || seen.has(field.name)) {
      continue;
    }
    const input = isRecord(field.input) ? field.input : {};
    const kind = text(input.kind);
    seen.add(field.name);
    const description = text(field.description);
    specs.push({
      name: field.name,
      label: visibleLabel(text(field.label)) || field.name,
      description: description === "" ? undefined : description,
      required: field.required === true,
      kind,
      value: initialValue(kind, input),
      maxLength: optionalNumber(input.max_length),
      min: optionalNumber(input.min),
      max: optionalNumber(input.max),
      options: list(input.options)
        .filter(isRecord)
        .map((option) => ({ value: text(option.value), label: text(option.label) })),
    });
  }
  return specs;
}

function UiFormView({ form: node, action }: { form: Untrusted; action: string }) {
  const t = useT();
  const specs = fieldSpecs(node.fields);
  // Hidden fields are not typed by the visitor, so they cannot collect a secret.
  if (specs.some((spec) => spec.kind !== "hidden" && isSensitiveField(spec.name, spec.label))) {
    return (
      <Notice level="error" title={t("admin-plugins-ui-form-blocked-title")}>
        {t("admin-plugins-ui-form-blocked-body")}
      </Notice>
    );
  }
  return <UiFormFields node={node} action={action} specs={specs} />;
}

function UiFormFields({ node, action, specs }: { node: Untrusted; action: string; specs: FieldSpec[] }) {
  const t = useT();
  const form = useAppForm<Record<string, InputValue>>(Object.fromEntries(specs.map((spec) => [spec.name, spec.value])));
  const method = node.method === "GET" ? "get" : "post";
  // A field that happens to be named like the form-level key shows the message itself.
  const formErrors = specs.some((spec) => spec.name === FORM_ERROR_FIELD) ? [] : form.error(FORM_ERROR_FIELD);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit(method, action);
  };
  return (
    <form className="form ui-form" onSubmit={onSubmit}>
      {formErrors.length > 0 && (
        <Notice level="error">
          {formErrors.map((message) => (
            <p key={message}>{message}</p>
          ))}
        </Notice>
      )}
      {specs.map((spec) => {
        const id = `ui-${spec.name}`;
        const value = form.data[spec.name] ?? null;
        const errors = form.error(spec.name);
        const set = (next: InputValue) => {
          form.set(spec.name, next);
        };
        if (spec.kind === "hidden") {
          return null;
        }
        if (spec.kind === "checkbox") {
          return (
            <CheckboxField
              key={spec.name}
              id={id}
              label={spec.label}
              description={spec.description}
              errors={errors}
              checked={value === true}
              onCheckedChange={set}
            />
          );
        }
        return (
          <Field key={spec.name} id={id} label={spec.label} description={spec.description} errors={errors} required={spec.required}>
            {(control) => {
              const stringValue = typeof value === "string" ? value : "";
              switch (spec.kind) {
                case "textarea":
                  return <TextArea {...control} autoComplete="off" value={stringValue} onValueChange={set} />;
                case "number":
                  return (
                    <NumberInput
                      {...control} autoComplete="off"
                      min={spec.min}
                      max={spec.max}
                      value={typeof value === "number" ? value : null}
                      onValueChange={set}
                    />
                  );
                case "select":
                  return (
                    <Select
                      {...control} autoComplete="off"
                      value={stringValue}
                      onValueChange={set}
                      options={spec.options}
                      placeholder={spec.required ? undefined : t("admin-plugins-ui-select")}
                    />
                  );
                case "email":
                case "url":
                  return <TextInput {...control} autoComplete="off" type={spec.kind} value={stringValue} onValueChange={set} />;
                default:
                  return <TextInput {...control} autoComplete="off" maxLength={spec.maxLength} value={stringValue} onValueChange={set} />;
              }
            }}
          </Field>
        );
      })}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {text(node.submit_label) || t("admin-plugins-ui-submit")}
        </Button>
      </div>
    </form>
  );
}

export interface UiDocumentViewProps {
  pluginId: string;
  document: UiDocument;
}

/** Renders a plugin's declarative UI document (`body` only; the page shows `title`). */
export function UiDocumentView({ pluginId, document }: UiDocumentViewProps) {
  const t = useT();
  const untrusted: unknown = document;
  if (!isRecord(untrusted) || untrusted.version !== UI_VERSION) {
    return <Notice level="warning">{t("admin-plugins-ui-unsupported")}</Notice>;
  }
  return (
    <div className="ui-document">
      <Nodes nodes={untrusted.body} pluginId={pluginId} depth={1} />
    </div>
  );
}
