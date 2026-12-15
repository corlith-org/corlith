import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field } from "../../../components/Field";
import { NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { MACHINE_NAME_PATTERN, toMachineName } from "../../../lib/format";
import { rolesUrl } from "../../../lib/routes";
import type { RoleFormProps, RolePayload } from "../../../types/contract";

export default function RoleForm({ role, can_set_admin }: RoleFormProps) {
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
      <PageHeader title={role ? `Edit role ${role.label}` : "Add role"} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="label" label="Label" errors={form.error("label")} required>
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
          label="Machine name"
          description={role ? "The machine name cannot be changed." : "Lowercase letters, digits and underscores."}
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
        <Field id="weight" label="Weight" description="Lower weights are listed first." errors={form.error("weight")}>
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
          label="Administrator role"
          description={
            role?.locked
              ? "Built-in roles keep their administrator setting."
              : can_set_admin
                ? "Holds every permission, including restricted ones."
                : "Only administrators can change this."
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
          label="Require two-step sign-in"
          description="Members must sign in with an authenticator app as well as their password; members without one set it up at their next sign-in."
          errors={form.error("two_step_required")}
          checked={form.data.two_step_required}
          disabled={anonymous}
          onCheckedChange={(checked) => {
            form.set("two_step_required", checked);
          }}
        />
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save role
          </Button>
          <Link href={rolesUrl()}>Cancel</Link>
        </div>
      </form>
    </>
  );
}
