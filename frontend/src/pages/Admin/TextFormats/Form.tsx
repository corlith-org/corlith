import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Badge, Notice } from "../../../components/display";
import { CheckboxField, Field, FieldErrors, Fieldset } from "../../../components/Field";
import { Checkbox, NumberInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PermissionName } from "../../../components/PermissionName";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { TEXT_FORMATS_URL, textFormatUrl } from "../../../lib/routes";
import type {
  TextFilterConfig,
  TextFormatsFormProps,
  TextLimits,
  TextPolicy,
} from "../../../types/contract";

interface FormatFormData {
  label: string;
  filters: TextFilterConfig[];
  policy: TextPolicy;
  limits: TextLimits;
  trusted_only: boolean;
}

const FILTER_LABELS: Record<string, string> = {
  escape_text: messageId("admin-formats-filter-escape-text"),
  line_breaks: messageId("admin-formats-filter-line-breaks"),
  markdown: messageId("admin-formats-filter-markdown"),
  auto_link: messageId("admin-formats-filter-auto-link"),
  heading_ids: messageId("admin-formats-filter-heading-ids"),
};

const LIMIT_LABELS: Record<keyof TextLimits, string> = {
  max_input_bytes: messageId("admin-formats-limit-input"),
  max_output_bytes: messageId("admin-formats-limit-output"),
  max_depth: messageId("admin-formats-limit-depth"),
  max_elements: messageId("admin-formats-limit-elements"),
};

const toggled = (list: readonly string[], item: string, on: boolean): string[] =>
  on ? [...new Set([...list, item])] : list.filter((entry) => entry !== item);

/** The filters in the order the universe lists them, with `name` switched on or off. */
function withFilter(filters: readonly TextFilterConfig[], order: readonly string[], name: string, on: boolean): TextFilterConfig[] {
  const present = filters.some((filter) => filter.filter === name);
  if (on === present) {
    return [...filters];
  }
  if (!on) {
    return filters.filter((filter) => filter.filter !== name);
  }
  const added: TextFilterConfig =
    name === "markdown" ? { filter: name, raw_html: "escape", tables: true, strikethrough: true } : { filter: name };
  const rank = (filter: TextFilterConfig) => {
    const index = order.indexOf(filter.filter);
    return index === -1 ? order.length : index;
  };
  return [...filters, added].sort((a, b) => rank(a) - rank(b));
}

/** One format: what it keeps (within what the sanitiser can ever keep), and who may use it. */
export default function TextFormatsForm({
  format,
  restricted,
  permission,
  roles,
  universe,
  can_loosen,
  confirm_restricted_roles,
}: TextFormatsFormProps) {
  const t = useT();
  const form = useAppForm<FormatFormData>({
    label: format.label,
    filters: format.filters,
    policy: format.policy,
    limits: format.limits,
    trusted_only: format.trusted_only,
  });
  const policy = form.data.policy;
  const setPolicy = (change: (policy: TextPolicy) => TextPolicy) => {
    form.update((data) => ({ ...data, policy: change(data.policy) }));
  };
  const filterLabel = (name: string) => {
    const id = FILTER_LABELS[name];
    return id === undefined ? name : t(id);
  };
  const markdown = form.data.filters.find((filter) => filter.filter === "markdown");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", textFormatUrl(format.name));
  };

  const initiallyGranted = roles.filter((role) => role.granted && !role.is_admin).map((role) => role.name);
  const grants = useAppForm<{ roles: string[]; confirm_restricted: boolean }>({
    roles: initiallyGranted,
    confirm_restricted: false,
  });
  const [showConfirm, setShowConfirm] = useState(false);
  const needsConfirmation =
    restricted &&
    grants.data.roles.some((role) => confirm_restricted_roles.includes(role) && !initiallyGranted.includes(role));
  const onGrants = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (needsConfirmation && !grants.data.confirm_restricted) {
      setShowConfirm(true);
      return;
    }
    grants.submit("put", textFormatUrl(format.name, "roles"));
  };

  return (
    <>
      <PageHeader
        title={format.label}
        description={t("admin-formats-form-description", { name: format.name, version: format.version })}
        actions={<Link href={TEXT_FORMATS_URL}>{t("admin-formats-all")}</Link>}
      />
      {restricted && (
        <Notice level="info" title={t("admin-formats-restricted-title")}>
          <p>{t("admin-formats-restricted-text")}</p>
        </Notice>
      )}
      {!can_loosen && (
        <Notice level="info" title={t("admin-formats-stricter-title")}>
          <p>{t("admin-formats-stricter-text")}</p>
        </Notice>
      )}
      <FieldErrors id="format-errors" errors={form.error("format")} />
      <form className="form" onSubmit={onSubmit} aria-label={t("admin-formats-form-label")}>
        <Field id="label" label={t("admin-formats-name-shown")} errors={form.error("label")} required>
          {(control) => (
            <TextInput
              {...control}
              value={form.data.label}
              onValueChange={(label) => {
                form.set("label", label);
              }}
            />
          )}
        </Field>
        <CheckboxField
          id="trusted_only"
          label={t("admin-formats-trusted-only")}
          description={t("admin-formats-trusted-only-help")}
          checked={form.data.trusted_only}
          onCheckedChange={(trusted) => {
            form.set("trusted_only", trusted);
          }}
        />
        <Fieldset id="filters" legend={t("admin-formats-filters")} description={t("admin-formats-filters-help")}>
          {universe.filters.map((name) => (
            <CheckboxField
              key={name}
              id={`filter-${name}`}
              label={filterLabel(name)}
              checked={form.data.filters.some((filter) => filter.filter === name)}
              onCheckedChange={(on) => {
                form.update((data) => ({ ...data, filters: withFilter(data.filters, universe.filters, name, on) }));
              }}
            />
          ))}
          {markdown !== undefined && (
            <Field id="markdown-raw-html" label={t("admin-formats-raw-html")}>
              {(control) => (
                <Select
                  {...control}
                  value={markdown.raw_html === "sanitise" ? "sanitise" : "escape"}
                  options={[
                    { value: "escape", label: t("admin-formats-raw-html-escape") },
                    { value: "sanitise", label: t("admin-formats-raw-html-sanitise") },
                  ]}
                  onValueChange={(raw) => {
                    form.update((data) => ({
                      ...data,
                      filters: data.filters.map((filter) => (filter.filter === "markdown" ? { ...filter, raw_html: raw } : filter)),
                    }));
                  }}
                />
              )}
            </Field>
          )}
        </Fieldset>
        <Fieldset id="elements" legend={t("admin-formats-elements-kept")} description={t("admin-formats-elements-kept-help")}>
          <ul className="checklist">
            {universe.elements.map((element) => {
              const kept = policy.elements[element.name];
              return (
                <li key={element.name}>
                  <CheckboxField
                    id={`element-${element.name}`}
                    label={`<${element.name}>`}
                    checked={kept !== undefined}
                    onCheckedChange={(on) => {
                      setPolicy((current) => {
                        const elements = { ...current.elements };
                        if (on) {
                          elements[element.name] = elements[element.name] ?? [];
                        } else {
                          // eslint-disable-next-line @typescript-eslint/no-dynamic-delete -- keyed by element name
                          delete elements[element.name];
                        }
                        return { ...current, elements };
                      });
                    }}
                  />
                  {kept !== undefined && element.attributes.length > 0 && (
                    <span className="checklist__options">
                      {element.attributes.map((attribute) => {
                        const id = `attribute-${element.name}-${attribute}`;
                        return (
                          <span key={attribute} className="checklist__option">
                            <Checkbox
                              id={id}
                              checked={kept.includes(attribute)}
                              onCheckedChange={(on) => {
                                setPolicy((current) => ({
                                  ...current,
                                  elements: {
                                    ...current.elements,
                                    [element.name]: toggled(current.elements[element.name] ?? [], attribute, on),
                                  },
                                }));
                              }}
                            />{" "}
                            <label htmlFor={id}>{t("admin-formats-attribute-on", { attribute, element: `<${element.name}>` })}</label>
                          </span>
                        );
                      })}
                    </span>
                  )}
                </li>
              );
            })}
          </ul>
        </Fieldset>
        <Fieldset id="global" legend={t("admin-formats-global-attributes")}>
          {universe.global_attributes.map((attribute) => (
            <CheckboxField
              key={attribute}
              id={`global-${attribute}`}
              label={attribute}
              checked={policy.global_attributes.includes(attribute)}
              onCheckedChange={(on) => {
                setPolicy((current) => ({ ...current, global_attributes: toggled(current.global_attributes, attribute, on) }));
              }}
            />
          ))}
        </Fieldset>
        <Fieldset id="links" legend={t("admin-formats-links")}>
          {universe.url_schemes.map((scheme) => (
            <CheckboxField
              key={scheme}
              id={`scheme-${scheme}`}
              label={t("admin-formats-scheme", { scheme })}
              checked={policy.url_schemes.includes(scheme)}
              onCheckedChange={(on) => {
                setPolicy((current) => ({ ...current, url_schemes: toggled(current.url_schemes, scheme, on) }));
              }}
            />
          ))}
          <CheckboxField
            id="links-relative"
            label={t("admin-formats-relative")}
            checked={policy.links.allow_relative}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, allow_relative: on } }));
            }}
          />
          <CheckboxField
            id="links-nofollow"
            label={t("admin-formats-nofollow")}
            checked={policy.links.nofollow}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, nofollow: on } }));
            }}
          />
          <CheckboxField
            id="links-blank"
            label={t("admin-formats-blank")}
            checked={policy.links.allow_target_blank}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, allow_target_blank: on } }));
            }}
          />
          <CheckboxField
            id="heading-ids"
            label={t("admin-formats-keep-heading-ids")}
            checked={policy.heading_ids}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, heading_ids: on }));
            }}
          />
          {universe.image_hosts.length === 0 ? (
            <p className="field__description">{t("admin-formats-no-image-hosts")}</p>
          ) : (
            universe.image_hosts.map((host) => (
              <CheckboxField
                key={host}
                id={`image-host-${host}`}
                label={t("admin-formats-image-host", { host })}
                checked={policy.images.hosts.includes(host)}
                onCheckedChange={(on) => {
                  setPolicy((current) => ({ ...current, images: { ...current.images, hosts: toggled(current.images.hosts, host, on) } }));
                }}
              />
            ))
          )}
          <Field
            id="max-dimension"
            label={t("admin-formats-max-dimension")}
            description={t("admin-formats-max-dimension-help")}
          >
            {(control) => (
              <NumberInput
                {...control}
                integer
                min={1}
                max={universe.max_image_dimension}
                value={policy.images.max_dimension}
                onValueChange={(size) => {
                  setPolicy((current) => ({ ...current, images: { ...current.images, max_dimension: size ?? 1 } }));
                }}
              />
            )}
          </Field>
        </Fieldset>
        <Fieldset id="limits" legend={t("admin-formats-limits")}>
          {(Object.keys(LIMIT_LABELS) as (keyof TextLimits)[]).map((key) => (
            <Field key={key} id={`limit-${key}`} label={t(LIMIT_LABELS[key])}>
              {(control) => (
                <NumberInput
                  {...control}
                  integer
                  min={1}
                  max={universe.limits_ceiling[key]}
                  value={form.data.limits[key]}
                  onValueChange={(size) => {
                    form.update((data) => ({ ...data, limits: { ...data.limits, [key]: size ?? 1 } }));
                  }}
                />
              )}
            </Field>
          ))}
        </Fieldset>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-formats-save")}
          </Button>
        </div>
      </form>

      <form className="form" onSubmit={onGrants} aria-label={t("admin-formats-who-form")}>
        <Fieldset
          id="roles"
          legend={t("admin-formats-who-form")}
          description={t("admin-formats-who-help")}
          errors={grants.error("roles")}
        >
          <p className="field__description">
            <PermissionName permission={permission} />
          </p>
          {roles.map((role) => (
            <CheckboxField
              key={role.name}
              id={`role-${role.name}`}
              label={role.label}
              description={role.unavailable ?? undefined}
              checked={role.is_admin || grants.data.roles.includes(role.name)}
              disabled={role.is_admin || role.unavailable !== null}
              onCheckedChange={(on) => {
                grants.set("roles", toggled(grants.data.roles, role.name, on));
              }}
            />
          ))}
          {roles.some((role) => role.is_admin) && <Badge>{t("admin-formats-admin-badge")}</Badge>}
        </Fieldset>
        {(showConfirm || grants.error("confirm_restricted").length > 0) && (
          <CheckboxField
            id="confirm_restricted"
            label={t("admin-formats-confirm")}
            errors={grants.error("confirm_restricted")}
            checked={grants.data.confirm_restricted}
            onCheckedChange={(confirmed) => {
              grants.set("confirm_restricted", confirmed);
            }}
          />
        )}
        <FieldErrors id="grants-errors" errors={Object.entries(grants.errors).filter(([key]) => key.startsWith("grants")).map(([, message]) => message)} />
        <div className="form__actions">
          <Button type="submit" disabled={grants.processing}>
            {t("admin-formats-save-who")}
          </Button>
        </div>
      </form>
    </>
  );
}
