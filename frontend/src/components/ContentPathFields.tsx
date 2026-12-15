import type { ContentExtras } from "../lib/content-extras";
import type { ContentFormProps } from "../types/contract";
import { CheckboxField, Field, Fieldset } from "./Field";
import { Select, TextArea, TextInput } from "./inputs";

export interface ContentPathFieldsProps {
  extras: ContentExtras;
  onChange: (extras: ContentExtras) => void;
  /** The pattern the alias is generated from (empty: none). */
  pattern: string;
  menus: NonNullable<ContentFormProps["menus"]> | null;
  /** The link this item already has, so that it is not offered as its own parent. */
  menuLink: ContentFormProps["menu_link"];
  errors: (key: string) => string[];
}

const INDENT = "  ";

/** The "URL alias", "Page metadata" and "Add to menu" parts of the content form. */
export function ContentPathFields({ extras, onChange, pattern, menus, menuLink, errors }: ContentPathFieldsProps) {
  const { path, meta, menu } = extras;
  const chosen = menus?.find((candidate) => candidate.name === menu?.menu);
  const parents = (() => {
    const links = chosen?.links ?? [];
    const own = menuLink != null && menuLink.menu === chosen?.name ? links.findIndex((link) => link.id === menuLink.id) : -1;
    const ownDepth = own === -1 ? 0 : (links[own]?.depth ?? 0);
    // Not the link itself, nor anything below it (those follow it with a greater depth).
    return links.filter((_, index) => {
      if (own === -1 || index < own) {
        return true;
      }
      return index > own && (links[index]?.depth ?? 0) <= ownDepth;
    });
  })();
  return (
    <>
      {path !== null && (
        <Fieldset id="path-fields" legend="URL alias" description="The address the page is reached at, besides /content/…. Old addresses keep working.">
          <CheckboxField
            id="path-manual"
            label="Set the alias by hand"
            checked={path.manual}
            onCheckedChange={(manual) => {
              onChange({ ...extras, path: { ...path, manual } });
            }}
          />
          <Field
            id="path-alias"
            label="Alias"
            description={
              path.manual
                ? "Starts with /. Leave empty to remove the alias."
                : pattern === ""
                  ? "This content type has no alias pattern, so the item gets no generated alias."
                  : `Generated from the pattern ${pattern}`
            }
            errors={errors("path.alias")}
          >
            {(control) => (
              <TextInput
                {...control}
                value={path.alias}
                disabled={!path.manual}
                onValueChange={(alias) => {
                  onChange({ ...extras, path: { ...path, alias } });
                }}
              />
            )}
          </Field>
        </Fieldset>
      )}
      {meta !== null && (
        <Fieldset id="meta-fields" legend="Page metadata" description="What search engines and link previews show. Leave empty to use the item's own title.">
          <Field id="meta-title" label="Page title" errors={errors("meta.title")}>
            {(control) => (
              <TextInput
                {...control}
                value={meta.title}
                onValueChange={(title) => {
                  onChange({ ...extras, meta: { ...meta, title } });
                }}
              />
            )}
          </Field>
          <Field id="meta-description" label="Description" errors={errors("meta.description")}>
            {(control) => (
              <TextArea
                {...control}
                rows={3}
                value={meta.description}
                onValueChange={(description) => {
                  onChange({ ...extras, meta: { ...meta, description } });
                }}
              />
            )}
          </Field>
          <CheckboxField
            id="meta-noindex"
            label="Hide from search engines"
            checked={meta.noindex}
            onCheckedChange={(noindex) => {
              onChange({ ...extras, meta: { ...meta, noindex } });
            }}
          />
        </Fieldset>
      )}
      {menus !== null && menu !== null && menus.length > 0 && (
        <Fieldset id="menu-fields" legend="Add to menu" errors={errors("menu")}>
          <CheckboxField
            id="menu-enabled"
            label="Show in a menu"
            checked={menu.enabled}
            onCheckedChange={(enabled) => {
              onChange({ ...extras, menu: { ...menu, enabled } });
            }}
          />
          {menu.enabled && (
            <>
              <Field id="menu-choice" label="Menu">
                {(control) => (
                  <Select
                    {...control}
                    value={menu.menu}
                    options={menus.map((candidate) => ({ value: candidate.name, label: candidate.label }))}
                    onValueChange={(name) => {
                      onChange({ ...extras, menu: { ...menu, menu: name, parent: "" } });
                    }}
                  />
                )}
              </Field>
              <Field id="menu-parent" label="Parent link">
                {(control) => (
                  <Select
                    {...control}
                    value={menu.parent}
                    placeholder="Top level"
                    options={parents.map((link) => ({ value: link.id, label: `${INDENT.repeat(link.depth)}${link.title}` }))}
                    onValueChange={(parent) => {
                      onChange({ ...extras, menu: { ...menu, parent } });
                    }}
                  />
                )}
              </Field>
              <Field id="menu-title" label="Link text" description="Leave empty to use the item's title.">
                {(control) => (
                  <TextInput
                    {...control}
                    value={menu.title}
                    onValueChange={(title) => {
                      onChange({ ...extras, menu: { ...menu, title } });
                    }}
                  />
                )}
              </Field>
            </>
          )}
        </Fieldset>
      )}
    </>
  );
}
