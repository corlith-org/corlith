import { Link } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Dialog } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { CheckboxField, Field, Fieldset } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { SecondStepField } from "../../../components/SecondStepField";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { peopleUrl } from "../../../lib/routes";
import type { PasswordPayload, PeopleFormProps, UserPayload, UserStatus } from "../../../types/contract";

interface UserFormData {
  username: string;
  email: string;
  status: UserStatus;
  roles: string[];
  password: string;
}

interface OfTwoStepProps {
  id: string;
  /** Where it is posted, and the ids of its parts. */
  action: "reset" | "enrolment-code";
  label: string;
  title: string;
  message: string;
  submitLabel: string;
  variant: "danger" | "secondary";
  /** The visitor has an authenticator: a code of it is asked for as well. */
  secondStep: boolean;
}

/** A change of another account's two-step sign-in, after the acting user's own password and code. */
function ChangeTwoStep({ id, action, label, title, message, submitLabel, variant, secondStep }: OfTwoStepProps) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const form = useAppForm<Required<PasswordPayload>>({ password: "", otp: "" });
  const formId = `two-step-${action}`;
  const clear = () => {
    form.set("password", "");
    form.set("otp", "");
  };
  const close = () => {
    setOpen(false);
    clear();
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", peopleUrl(id, "two-step", action), {
      preserveState: "errors",
      onSuccess: () => {
        setOpen(false);
      },
      onFinish: clear,
    });
  };
  const ready = form.data.password !== "" && (!secondStep || form.data.otp !== "");
  return (
    <>
      <Button
        variant={variant}
        aria-haspopup="dialog"
        onClick={() => {
          setOpen(true);
        }}
      >
        {label}
      </Button>
      <Dialog
        open={open}
        title={title}
        onClose={close}
        footer={
          <>
            <Button onClick={close}>{t("common-cancel")}</Button>
            <Button type="submit" form={formId} variant={variant === "danger" ? "danger" : "primary"} disabled={form.processing || !ready}>
              {submitLabel}
            </Button>
          </>
        }
      >
        <form id={formId} className="form" onSubmit={onSubmit}>
          <p>{message}</p>
          <Field id={`${formId}-password`} label={t("admin-account-your-password")} errors={form.error("password")} required>
            {(control) => (
              <TextInput
                {...control}
                type="password"
                autoComplete="current-password"
                value={form.data.password}
                onValueChange={(password) => {
                  form.set("password", password);
                }}
              />
            )}
          </Field>
          {secondStep && (
            <SecondStepField
              id={`${formId}-otp`}
              value={form.data.otp}
              onValueChange={(otp) => {
                form.set("otp", otp);
              }}
              errors={form.error("otp")}
            />
          )}
        </form>
      </Dialog>
    </>
  );
}

export default function PeopleForm({ user, roles, can_reset_two_step, second_step, enrolment_code }: PeopleFormProps) {
  const t = useT();
  const statusOptions: { value: UserStatus; label: string }[] = [
    { value: "active", label: t("admin-people-status-active") },
    { value: "blocked", label: t("admin-people-status-blocked") },
  ];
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
      <PageHeader title={user ? t("admin-people-edit-title", { username: user.username }) : t("admin-people-add")} actions={user ? <Link href={peopleUrl(user.id, "card")}>{t("admin-people-card-link")}</Link> : undefined} />
      <form className="form" onSubmit={onSubmit}>
        <Field id="username" label={t("admin-people-username")} errors={form.error("username")} required>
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
        <Field id="email" label={t("admin-people-email")} errors={form.error("email")} required>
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
        <Field id="status" label={t("common-status")} errors={form.error("status")} required>
          {(control) => (
            <Select
              {...control}
              value={form.data.status}
              options={statusOptions}
              onValueChange={(status) => {
                form.set("status", status === "blocked" ? "blocked" : "active");
              }}
            />
          )}
        </Field>
        <Fieldset id="roles" legend={t("admin-people-roles")} errors={form.error("roles")}>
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
        {user !== null && user.lent_roles.length > 0 && (
          <>
            <h2>{t("admin-people-lent-roles")}</h2>
            <ul>
              {user.lent_roles.map((loan) => (
                <li key={`${loan.given_by}/${loan.role}`}>
                  {t("admin-people-lent-role", { role: loan.role, giver: loan.given_by.replace(/^plugin:/, "") })} <Time value={loan.ends_at} />
                </li>
              ))}
            </ul>
          </>
        )}
        <Field
          id="password"
          label={user ? t("admin-people-new-password") : t("admin-people-password")}
          description={user ? t("admin-people-keep-password") : undefined}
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
            {t("common-save")}
          </Button>
          <Link href={peopleUrl()}>{t("common-cancel")}</Link>
        </div>
      </form>
      {user && (
        <section aria-labelledby="two-step-heading">
          <h2 id="two-step-heading">{t("admin-people-two-step-heading")}</h2>
          <p>
            {t("admin-people-two-step-label")} <Badge tone={user.two_step_enrolled ? "success" : "neutral"}>{user.two_step_enrolled ? t("admin-people-on") : t("admin-people-off")}</Badge>
          </p>
          {enrolment_code !== null && (
            <Notice level="success" title={t("admin-people-enrolment-code-made", { username: user.username })}>
              <p>{t("admin-people-enrolment-code-once")}</p>
              <p>
                <code className="enrolment__secret">{enrolment_code}</code>
              </p>
            </Notice>
          )}
          {user.two_step_enrolled && can_reset_two_step && (
            <ChangeTwoStep
              id={user.id}
              action="reset"
              label={t("admin-people-reset-two-step")}
              title={t("admin-people-reset-two-step-title", { username: user.username })}
              message={t("admin-people-reset-two-step-message", { username: user.username })}
              submitLabel={t("admin-people-reset")}
              variant="danger"
              secondStep={second_step}
            />
          )}
          {!user.two_step_enrolled && user.two_step_required && user.status === "active" && can_reset_two_step && (
            <ChangeTwoStep
              id={user.id}
              action="enrolment-code"
              label={t("admin-people-enrolment-code")}
              title={t("admin-people-enrolment-code-title", { username: user.username })}
              message={t("admin-people-enrolment-code-message", { username: user.username })}
              submitLabel={t("admin-people-enrolment-code-make")}
              variant="secondary"
              secondStep={second_step}
            />
          )}
        </section>
      )}
    </>
  );
}
