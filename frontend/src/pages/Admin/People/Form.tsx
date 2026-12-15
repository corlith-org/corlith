import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { peopleUrl } from "../../../lib/routes";
import type { PeopleFormProps, UserPayload, UserStatus } from "../../../types/contract";

const STATUS_OPTIONS: { value: UserStatus; label: string }[] = [
  { value: "active", label: "Active" },
  { value: "blocked", label: "Blocked" },
];

interface UserFormData {
  username: string;
  email: string;
  status: UserStatus;
  roles: string[];
  password: string;
}

export default function PeopleForm({ user, roles }: PeopleFormProps) {
  const form = useAppForm<UserFormData>({
    username: user?.username ?? "",
    email: user?.email ?? "",
    status: user?.status ?? "active",
    roles: user?.roles ?? [],
    password: "",
  });
  // An empty password on edit means "keep the current one": leave it out of the request.
  form.transform(({ password, ...rest }): UserPayload => (password === "" ? rest : { ...rest, password }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (user) {
      form.submit("put", peopleUrl(user.id));
    } else {
      form.submit("post", peopleUrl());
    }
  };
  const toggleRole = (name: string, checked: boolean) => {
    form.update((data) => ({
      ...data,
      roles: checked ? [...data.roles, name] : data.roles.filter((role) => role !== name),
    }));
  };
  return (
    <>
      <PageHeader title={user ? `Edit ${user.username}` : "Add user"} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="username" label="Username" errors={form.error("username")} required>
          {(control) => (
            <TextInput
              {...control}
              autoComplete="off"
              value={form.data.username}
              onValueChange={(username) => {
                form.set("username", username);
              }}
            />
          )}
        </Field>
        <Field id="email" label="Email" errors={form.error("email")} required>
          {(control) => (
            <TextInput
              {...control}
              type="email"
              autoComplete="off"
              value={form.data.email}
              onValueChange={(email) => {
                form.set("email", email);
              }}
            />
          )}
        </Field>
        <Field id="status" label="Status" errors={form.error("status")} required>
          {(control) => (
            <Select
              {...control}
              value={form.data.status}
              options={STATUS_OPTIONS}
              onValueChange={(status) => {
                form.set("status", status === "blocked" ? "blocked" : "active");
              }}
            />
          )}
        </Field>
        <Fieldset id="roles" legend="Roles" errors={form.error("roles")}>
          {roles.map((role) => (
            <CheckboxField
              key={role.name}
              id={`role-${role.name}`}
              label={role.label}
              checked={form.data.roles.includes(role.name)}
              onCheckedChange={(checked) => {
                toggleRole(role.name, checked);
              }}
            />
          ))}
        </Fieldset>
        <Field
          id="password"
          label={user ? "New password" : "Password"}
          description={user ? "Leave empty to keep the current password." : undefined}
          errors={form.error("password")}
          required={user === null}
        >
          {(control) => (
            <TextInput
              {...control}
              type="password"
              autoComplete="new-password"
              value={form.data.password}
              onValueChange={(password) => {
                form.set("password", password);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            Save
          </Button>
          <Link href={peopleUrl()}>Cancel</Link>
        </div>
      </form>
    </>
  );
}
