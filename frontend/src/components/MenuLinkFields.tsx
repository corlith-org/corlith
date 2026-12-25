import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import type { MenuLinkInput, MenuLinkTarget } from "../types/contract";
import { CheckboxField, Field } from "./Field";
import { Select, TextInput } from "./inputs";
import { ReferencePicker } from "./ReferencePicker";

/** What the user chooses for one link: the rest (id, position, children) belongs to the tree. */
export type LinkDraft = Pick<MenuLinkInput, "title" | "target" | "enabled">;

const KINDS = [
  { value: "item", label: messageId("admin-menus-kind-item") },
  { value: "term", label: messageId("admin-menus-kind-term") },
  { value: "path", label: messageId("admin-menus-kind-path") },
  { value: "url", label: messageId("admin-menus-kind-url") },
];

const EMPTY_TARGETS: Record<MenuLinkTarget["kind"], MenuLinkTarget> = {
  item: { kind: "item", id: "" },
  term: { kind: "term", id: "" },
  path: { kind: "path", path: "" },
  url: { kind: "url", url: "" },
};

/** Whether the target names something (an empty one cannot be saved). */
export function hasTarget(target: MenuLinkTarget): boolean {
  switch (target.kind) {
    case "item":
    case "term":
      return target.id !== "";
    case "path":
      return target.path.trim() !== "";
    case "url":
      return target.url.trim() !== "";
  }
}

export interface MenuLinkFieldsProps {
  /** Prefix of the control ids (unique on the page). */
  idPrefix: string;
  value: LinkDraft;
  onChange: (value: LinkDraft) => void;
  errors?: readonly string[];
  /** What to show of an item or a term the link names by its key. */
  keyTitle?: string;
}

/** The inputs of one menu link: title, what it points at, and whether it is shown. */
export function MenuLinkFields({ idPrefix, value, onChange, errors = [], keyTitle }: MenuLinkFieldsProps) {
  const t = useT();
  const { target } = value;
  return (
    <div className="menu-link-fields">
      <Field
        id={`${idPrefix}-title`}
        label={t("admin-menus-link-text")}
        description={target.kind === "item" || target.kind === "term" ? t("admin-menus-link-text-help") : undefined}
        errors={errors}
      >
        {(control) => (
          <TextInput
            {...control}
            value={value.title}
            onValueChange={(title) => {
              onChange({ ...value, title });
            }}
          />
        )}
      </Field>
      <Field id={`${idPrefix}-kind`} label={t("admin-menus-links-to")}>
        {(control) => (
          <Select
            {...control}
            value={target.kind}
            options={KINDS.map((kind) => ({ value: kind.value, label: t(kind.label) }))}
            onValueChange={(kind) => {
              if (kind === "item" || kind === "term" || kind === "path" || kind === "url") {
                onChange({ ...value, target: EMPTY_TARGETS[kind] });
              }
            }}
          />
        )}
      </Field>
      {(target.kind === "item" || target.kind === "term") && (
        <Field id={`${idPrefix}-${target.kind}`} label={t(target.kind === "item" ? "admin-menus-content-item" : "admin-menus-term")}>
          {(control) => (
            <ReferencePicker
              targetType={target.kind === "item" ? "content" : "term"}
              targetSubtypes={[]}
              value={target.id}
              keyTitle={target.id.startsWith("key:") ? keyTitle : undefined}
              control={control}
              onChange={(id) => {
                onChange({ ...value, target: { kind: target.kind, id } });
              }}
            />
          )}
        </Field>
      )}
      {target.kind === "path" && (
        <Field id={`${idPrefix}-path`} label={t("admin-menus-path")} description={t("admin-menus-path-help")}>
          {(control) => (
            <TextInput
              {...control}
              value={target.path}
              onValueChange={(path) => {
                onChange({ ...value, target: { kind: "path", path } });
              }}
            />
          )}
        </Field>
      )}
      {target.kind === "url" && (
        <Field id={`${idPrefix}-url`} label={t("admin-menus-web-address")} description={t("admin-menus-web-address-help")}>
          {(control) => (
            <TextInput
              {...control}
              value={target.url}
              onValueChange={(url) => {
                onChange({ ...value, target: { kind: "url", url } });
              }}
            />
          )}
        </Field>
      )}
      <CheckboxField
        id={`${idPrefix}-enabled`}
        label={t("admin-menus-show-link")}
        checked={value.enabled}
        onCheckedChange={(enabled) => {
          onChange({ ...value, enabled });
        }}
      />
    </div>
  );
}
