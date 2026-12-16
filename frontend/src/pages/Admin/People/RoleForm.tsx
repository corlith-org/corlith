import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { MACHINE_NAME_PATTERN, toMachineName } from "../../../lib/format";
import { rolesUrl } from "../../../lib/routes";
import type { RoleFormProps, RolePayload } from "../../../types/contract";

export default function RoleForm({ role, can_set_admin }: RoleFormProps) {
  const t = useT();
  const form = useAppForm<Required<RolePayload>>({
    name: role?.name ?? "",
    label: role?.label ?? "",
    weight: role?.weight ?? 0,
    is_admin: role?.is_admin ?? false,
    two_step_required: role?.two_step_required ?? false,
  });
  // The machine name follows the label until edited by hand (new roles only).
  const [nameTouched, setNameTouched] = useState(false);
  const anonymous = role?.name === "anonymous";
  // The visitor role cannot sign in, so it takes no requirement: leave it out of the request.
  form.transform(({ name, two_step_required, ...rest }): RolePayload => {
    const body: RolePayload = anonymous ? rest : { ...rest, two_step_required };
    return role ? body : { name, ...body };
  });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (role) {
      form.submit("put", rolesUrl(role.name));
    } else {
      form.submit("post", rolesUrl());
    }
  };
  const adminLocked = !can_set_admin || role?.locked === true;
  return (
    <>
      <PageHeader title={role ? t("admin-people-role-edit", { label: role.label }) : t("admin-people-role-add")} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="label" label={t("admin-people-role-label")} errors={form.error("label")} required>
          {(control) => (
            <TextInput
              {...control}
              value={form.data.label}
              onValueChange={(label) => {
                form.update((data) => ({
                  ...data,
                  label,
                  name: role || nameTouched ? data.name : toMachineName(label),
                }));
              }}
            />
          )}
        </Field>
        <Field
          id="name"
          label={t("admin-people-machine-name")}
          description={role ? t("admin-people-machine-name-fixed") : t("admin-people-machine-name-hint")}
          errors={form.error("name")}
          required
        >
          {(control) => (
            <TextInput
              {...control}
              className="input--code"
              pattern={MACHINE_NAME_PATTERN}
              readOnly={role !== null}
              value={form.data.name}
              onValueChange={(name) => {
                setNameTouched(true);
                form.set("name", name);
              }}
            />
          )}
        </Field>
        <Field id="weight" label={t("admin-people-weight")} description={t("admin-people-weight-hint")} errors={form.error("weight")}>
          {(control) => (
            <NumberInput
              {...control}
              integer
              value={form.data.weight}
              onValueChange={(weight) => {
                form.set("weight", weight ?? 0);
              }}
            />
          )}
        </Field>
        <CheckboxField
          id="is_admin"
          label={t("admin-people-admin-role")}
          description={
            role?.locked
              ? t("admin-people-admin-locked")
              : can_set_admin
                ? t("admin-people-admin-hint")
                : t("admin-people-admin-only")
          }
          errors={form.error("is_admin")}
          checked={form.data.is_admin}
          disabled={adminLocked}
          onCheckedChange={(checked) => {
            form.set("is_admin", checked);
          }}
        />
        <CheckboxField
          id="two_step_required"
          label={t("admin-people-require-two-step")}
          description={t("admin-people-require-two-step-hint")}
          errors={form.error("two_step_required")}
          checked={form.data.two_step_required}
          disabled={anonymous}
          onCheckedChange={(checked) => {
            form.set("two_step_required", checked);
          }}
        />
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-people-role-save")}
          </Button>
          <Link href={rolesUrl()}>{t("common-cancel")}</Link>
        </div>
      </form>
    </>
  );
}
