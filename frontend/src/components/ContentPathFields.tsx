import type { ContentExtras } from "../lib/content-extras";
import { useT } from "../hooks/useMessages";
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
  const t = useT();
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
        <Fieldset id="path-fields" legend={t("admin-content-alias-legend")} description={t("admin-content-alias-description")}>
          <CheckboxField
            id="path-manual"
            label={t("admin-content-alias-manual")}
            checked={path.manual}
            onCheckedChange={(manual) => {
              onChange({ ...extras, path: { ...path, manual } });
            }}
          />
          <Field
            id="path-alias"
            label={t("admin-content-alias")}
            description={
              path.manual
                ? t("admin-content-alias-manual-help")
                : pattern === ""
                  ? t("admin-content-alias-no-pattern")
                  : t("admin-content-alias-generated", { pattern })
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
        <Fieldset id="meta-fields" legend={t("admin-content-meta-legend")} description={t("admin-content-meta-description")}>
          <Field id="meta-title" label={t("admin-content-meta-title")} errors={errors("meta.title")}>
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
          <Field id="meta-description" label={t("admin-content-meta-description-label")} errors={errors("meta.description")}>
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
            label={t("admin-content-meta-noindex")}
            checked={meta.noindex}
            onCheckedChange={(noindex) => {
              onChange({ ...extras, meta: { ...meta, noindex } });
            }}
          />
        </Fieldset>
      )}
      {menus !== null && menu !== null && menus.length > 0 && (
        <Fieldset id="menu-fields" legend={t("admin-content-menu-legend")} errors={errors("menu")}>
          <CheckboxField
            id="menu-enabled"
            label={t("admin-content-menu-enabled")}
            checked={menu.enabled}
            onCheckedChange={(enabled) => {
              onChange({ ...extras, menu: { ...menu, enabled } });
            }}
          />
          {menu.enabled && (
            <>
              <Field id="menu-choice" label={t("admin-content-menu")}>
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
              <Field id="menu-parent" label={t("admin-content-menu-parent")}>
                {(control) => (
                  <Select
                    {...control}
                    value={menu.parent}
                    placeholder={t("admin-content-menu-top")}
                    options={parents.map((link) => ({ value: link.id, label: `${INDENT.repeat(link.depth)}${link.title}` }))}
                    onValueChange={(parent) => {
                      onChange({ ...extras, menu: { ...menu, parent } });
                    }}
                  />
                )}
              </Field>
              <Field id="menu-title" label={t("admin-content-menu-text")} description={t("admin-content-menu-text-description")}>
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
