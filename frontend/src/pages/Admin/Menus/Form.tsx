import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ConfirmDialog } from "../../../components/Dialog";
import { FieldErrors, Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { MenuTreeEditor } from "../../../components/MenuTreeEditor";
import { PageHeader } from "../../../components/PageHeader";
import { TranslateLink } from "../../../components/TranslateLink";
import { useAppForm } from "../../../hooks/useAppForm";
import { useLeaveGuard } from "../../../hooks/useLeaveGuard";
import { useT } from "../../../hooks/useMessages";
import { withPositions } from "../../../lib/menu-tree";
import { MENUS_URL, menuUrl } from "../../../lib/routes";
import type { MenuLinkInput, MenusFormProps } from "../../../types/contract";

interface MenuFormData {
  label: string;
  links: MenuLinkInput[];
}

/** Edit one menu: its name and the whole link tree, saved together. */
export default function MenusForm({ menu_definition: menu, limits, items }: MenusFormProps) {
  const t = useT();
  const form = useAppForm<MenuFormData>({ label: menu.label, links: menu.links });
  form.transform((data): MenuFormData => ({ label: data.label, links: withPositions(data.links) }));
  const guard = useLeaveGuard(form.isDirty);
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", menuUrl(menu.name));
  };
  const treeError = form.error("links");
  return (
    <>
      <PageHeader
        title={t("admin-menus-form-title", { label: menu.label })}
        description={t("admin-menus-form-description", { name: menu.name })}
        actions={<TranslateLink document={`menu.${menu.name}`} />}
      />
      <form className="form" onSubmit={onSubmit}>
        <Field id="menu-label" label={t("admin-menus-name-shown")} errors={form.error("label")} required>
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
        <FieldErrors id="menu-links-error" errors={treeError} />
        <MenuTreeEditor
          links={form.data.links}
          maxDepth={limits.max_depth}
          maxLinks={limits.max_links}
          items={items}
          errors={form.errors}
          onChange={(links) => {
            form.set("links", links);
          }}
        />
        <p role="status" className="menu-editor__unsaved">
          {form.isDirty ? t("admin-menus-unsaved") : ""}
        </p>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("common-save")}
          </Button>
          <Link href={MENUS_URL}>{t("admin-menus-back")}</Link>
        </div>
      </form>
      <ConfirmDialog
        open={guard.asking}
        title={t("admin-menus-leave-title")}
        message={t("admin-menus-leave")}
        confirmLabel={t("admin-menus-leave-confirm")}
        onConfirm={guard.leave}
        onCancel={guard.stay}
      />
    </>
  );
}
