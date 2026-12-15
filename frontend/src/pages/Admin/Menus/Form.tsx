import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { FieldErrors, Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { MenuTreeEditor } from "../../../components/MenuTreeEditor";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { withWeights } from "../../../lib/menu-tree";
import { MENUS_URL, menuUrl } from "../../../lib/routes";
import type { MenuLinkInput, MenusFormProps } from "../../../types/contract";

interface MenuFormData {
  label: string;
  links: MenuLinkInput[];
}

/** Edit one menu: its name and the whole link tree, saved together. */
export default function MenusForm({ menu_definition: menu, limits, items }: MenusFormProps) {
  const form = useAppForm<MenuFormData>({ label: menu.label, links: menu.links });
  form.transform((data): MenuFormData => ({ label: data.label, links: withWeights(data.links) }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", menuUrl(menu.name));
  };
  const treeError = form.error("links");
  return (
    <>
      <PageHeader title={`Menu: ${menu.label}`} description={`Machine name ${menu.name}. Links are shown in this order, nested links below their parent.`} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="menu-label" label="Name shown" errors={form.error("label")} required>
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
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
          <Link href={MENUS_URL}>Back to the menus</Link>
        </div>
      </form>
    </>
  );
}
