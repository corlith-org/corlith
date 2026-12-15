import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Badge, Notice } from "../../../components/display";
import { CheckboxField, Field, FieldErrors, Fieldset } from "../../../components/Field";
import { Checkbox, NumberInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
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
  escape_text: "Escape all markup (plain text)",
  line_breaks: "Paragraphs and line breaks from blank lines and new lines",
  markdown: "Markdown",
  auto_link: "Links for bare web and email addresses",
  heading_ids: "Anchors on headings",
};

const LIMIT_LABELS: Record<keyof TextLimits, string> = {
  max_input_bytes: "Largest text (bytes)",
  max_output_bytes: "Largest rendered output (bytes)",
  max_depth: "Deepest nesting of elements",
  max_elements: "Most elements",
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
  roles,
  universe,
  can_loosen,
  confirm_restricted_roles,
}: TextFormatsFormProps) {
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
        description={`Text format ${format.name}, version ${String(format.version)}. Changes are recorded in the audit log.`}
        actions={<Link href={TEXT_FORMATS_URL}>All text formats</Link>}
      />
      {restricted && (
        <Notice level="info" title="This format keeps more than basic HTML">
          <p>Only administrators can let people use it, and never visitors who are not signed in.</p>
        </Notice>
      )}
      {!can_loosen && (
        <Notice level="info" title="You can make this format stricter">
          <p>Letting it keep more (elements, attributes, link kinds, image hosts, larger limits) needs an administrator.</p>
        </Notice>
      )}
      <FieldErrors id="format-errors" errors={form.error("format")} />
      <form className="form" onSubmit={onSubmit} aria-label="Text format">
        <Field id="label" label="Name shown to authors" errors={form.error("label")} required>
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
          label="Meant for trusted roles only"
          description="A marker for administrators; who may use the format is decided below."
          checked={form.data.trusted_only}
          onCheckedChange={(trusted) => {
            form.set("trusted_only", trusted);
          }}
        />
        <Fieldset id="filters" legend="Filters" description="Applied in this order, before the sanitiser (which always runs last).">
          {universe.filters.map((name) => (
            <CheckboxField
              key={name}
              id={`filter-${name}`}
              label={FILTER_LABELS[name] ?? name}
              checked={form.data.filters.some((filter) => filter.filter === name)}
              onCheckedChange={(on) => {
                form.update((data) => ({ ...data, filters: withFilter(data.filters, universe.filters, name, on) }));
              }}
            />
          ))}
          {markdown !== undefined && (
            <Field id="markdown-raw-html" label="HTML written inside Markdown">
              {(control) => (
                <Select
                  {...control}
                  value={markdown.raw_html === "sanitise" ? "sanitise" : "escape"}
                  options={[
                    { value: "escape", label: "Shown as text" },
                    { value: "sanitise", label: "Kept where this format allows it" },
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
        <Fieldset id="elements" legend="Elements kept" description="Anything else is removed; its text is kept.">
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
                            <label htmlFor={id}>{`${attribute} on <${element.name}>`}</label>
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
        <Fieldset id="global" legend="Attributes kept on every element">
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
        <Fieldset id="links" legend="Links and images">
          {universe.url_schemes.map((scheme) => (
            <CheckboxField
              key={scheme}
              id={`scheme-${scheme}`}
              label={`${scheme}: addresses`}
              checked={policy.url_schemes.includes(scheme)}
              onCheckedChange={(on) => {
                setPolicy((current) => ({ ...current, url_schemes: toggled(current.url_schemes, scheme, on) }));
              }}
            />
          ))}
          <CheckboxField
            id="links-relative"
            label="Addresses on this site (relative addresses)"
            checked={policy.links.allow_relative}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, allow_relative: on } }));
            }}
          />
          <CheckboxField
            id="links-nofollow"
            label="Tell search engines not to follow links"
            checked={policy.links.nofollow}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, nofollow: on } }));
            }}
          />
          <CheckboxField
            id="links-blank"
            label="Links may open a new window"
            checked={policy.links.allow_target_blank}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, links: { ...current.links, allow_target_blank: on } }));
            }}
          />
          <CheckboxField
            id="heading-ids"
            label="Keep anchors on headings"
            checked={policy.heading_ids}
            onCheckedChange={(on) => {
              setPolicy((current) => ({ ...current, heading_ids: on }));
            }}
          />
          {universe.image_hosts.length === 0 ? (
            <p className="field__description">Images come only from this site (no other image hosts are allowed by the site&apos;s settings).</p>
          ) : (
            universe.image_hosts.map((host) => (
              <CheckboxField
                key={host}
                id={`image-host-${host}`}
                label={`Images from https://${host}`}
                checked={policy.images.hosts.includes(host)}
                onCheckedChange={(on) => {
                  setPolicy((current) => ({ ...current, images: { ...current.images, hosts: toggled(current.images.hosts, host, on) } }));
                }}
              />
            ))
          )}
          <Field
            id="max-dimension"
            label="Largest image width or height (pixels)"
            description="Larger sizes are removed. Images are always loaded lazily and without a referrer."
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
        <Fieldset id="limits" legend="Limits">
          {(Object.keys(LIMIT_LABELS) as (keyof TextLimits)[]).map((key) => (
            <Field key={key} id={`limit-${key}`} label={LIMIT_LABELS[key]}>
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
            Save format
          </Button>
        </div>
      </form>

      <form className="form" onSubmit={onGrants} aria-label="Who may use this format">
        <Fieldset
          id="roles"
          legend="Who may use this format"
          description="Administrator roles may always use it."
          errors={grants.error("roles")}
        >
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
          {roles.some((role) => role.is_admin) && <Badge>Administrator roles hold every permission</Badge>}
        </Fieldset>
        {(showConfirm || grants.error("confirm_restricted").length > 0) && (
          <CheckboxField
            id="confirm_restricted"
            label="I understand that every signed-in user will be able to use this format"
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
            Save who may use it
          </Button>
        </div>
      </form>
    </>
  );
}
