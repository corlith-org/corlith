import { Link, router } from "@inertiajs/react";
import { useState, type ReactNode, type SubmitEvent } from "react";
import { Button } from "./Button";
import { DataTable } from "./DataTable";
import { ConfirmAction, ConfirmDialog } from "./Dialog";
import { Badge, Notice, Time, useClock } from "./display";
import { EnrolmentPanel } from "./EnrolmentPanel";
import { Field, Fieldset } from "./Field";
import { TextInput } from "./inputs";
import { PageHeader } from "./PageHeader";
import { RecoveryCodes } from "./RecoveryCodes";
import { SecondStepField } from "./SecondStepField";
import { useAppForm, type SubmitMethod } from "../hooks/useAppForm";
import { useMessages, useT } from "../hooks/useMessages";
import { formatDateTime } from "../lib/format";
import { securityUrl, type SecurityPlace } from "../lib/routes";
import type { AccountSecurityProps, EndSessionsPayload, OwnPreviewLink, PasswordPayload } from "../types/contract";

interface StepUpFormProps {
  id: string;
  heading: string;
  description: string;
  submitLabel: string;
  method: SubmitMethod;
  url: string;
  variant?: "primary" | "secondary" | "danger";
  /** Ask before sending: the dialog's title and message. */
  confirm?: { title: string; message: string };
  /** The account has an authenticator: a code of it is asked for as well. */
  secondStep: boolean;
}

/**
 * An action that needs the password again — and, while the account has an authenticator, a
 * code of it — (optionally behind a confirmation).
 */
function StepUpForm({ id, heading, description, submitLabel, method, url, variant = "secondary", confirm, secondStep }: StepUpFormProps) {
  const t = useT();
  const form = useAppForm<Required<PasswordPayload>>({ password: "", otp: "" });
  const [asking, setAsking] = useState(false);
  const send = () => {
    form.submit(method, url, {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  const ready = form.data.password !== "" && (!secondStep || form.data.otp !== "");
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (confirm) {
      setAsking(true);
    } else {
      send();
    }
  };
  return (
    <>
      <h2>{heading}</h2>
      <form className="form" aria-label={heading} onSubmit={onSubmit}>
        <Field id={`${id}-password`} label={t("auth-security-your-password")} description={description} errors={form.error("password")} required>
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
            id={`${id}-otp`}
            value={form.data.otp}
            onValueChange={(otp) => {
              form.set("otp", otp);
            }}
            errors={form.error("otp")}
          />
        )}
        <div className="form__actions">
          <Button type="submit" variant={variant} disabled={form.processing || !ready}>
            {submitLabel}
          </Button>
        </div>
      </form>
      {confirm && (
        <ConfirmDialog
          open={asking}
          title={confirm.title}
          message={confirm.message}
          confirmLabel={submitLabel}
          tone={variant === "danger" ? "danger" : "primary"}
          onCancel={() => {
            setAsking(false);
          }}
          onConfirm={() => {
            setAsking(false);
            send();
          }}
        />
      )}
    </>
  );
}

/** What stands for every other session in {@link EndSessionsPayload}. */
const EVERYWHERE = "all";

/** Where the account is signed in, and signing it out of one of the other places or of all of them. */
function Sessions({ sessions, url, secondStep }: { sessions: AccountSecurityProps["sessions"]; url: string; secondStep: boolean }) {
  const t = useT();
  const form = useAppForm<Required<EndSessionsPayload>>({ session: EVERYWHERE, password: "", otp: "" });
  const { here, others, complete } = sessions;
  // One that ended meanwhile is no longer there to choose.
  const chosen = others.some((other) => other.key === form.data.session) ? form.data.session : EVERYWHERE;
  form.transform((data) => ({ ...data, session: chosen }));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", url, {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  const choice = (value: string, label: ReactNode) => (
    <li key={value}>
      <label className="checkbox-label">
        <input
          type="radio"
          name="session"
          value={value}
          checked={chosen === value}
          onChange={() => {
            form.set("session", value);
          }}
        />{" "}
        {label}
      </label>
    </li>
  );
  const since = (at: string | null) =>
    at !== null && (
      <>
        {t("auth-sessions-since")} <Time value={at} />.{" "}
      </>
    );
  const until = (at: string) => (
    <>
      {t("auth-sessions-until")} <Time value={at} />.
    </>
  );
  return (
    <>
      <h2>{t("auth-sessions-title")}</h2>
      <p>
        {t("auth-sessions-here")} {since(here.signed_in_at)}
      </p>
      {!complete && <Notice level="info">{t("auth-sessions-more")}</Notice>}
      {others.length === 0 && complete ? (
        <p>{t("auth-sessions-none")}</p>
      ) : (
        <form className="form" aria-label={t("auth-sessions-end-heading")} onSubmit={onSubmit}>
          <Fieldset id="sessions" legend={t("auth-sessions-end-heading")} errors={form.error("session")}>
            <ul className="checklist">
              {choice(EVERYWHERE, t("auth-sessions-everywhere"))}
              {others.map((other) =>
                choice(
                  other.key,
                  <>
                    {since(other.signed_in_at)}
                    {until(other.expires_at)}
                  </>,
                ),
              )}
            </ul>
          </Fieldset>
          <Field id="sessions-password" label={t("auth-security-your-password")} errors={form.error("password")} required>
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
              id="sessions-otp"
              value={form.data.otp}
              onValueChange={(otp) => {
                form.set("otp", otp);
              }}
              errors={form.error("otp")}
            />
          )}
          <div className="form__actions">
            <Button type="submit" variant="danger" disabled={form.processing || form.data.password === "" || (secondStep && form.data.otp === "")}>
              {t("auth-sessions-end")}
            </Button>
          </div>
        </form>
      )}
    </>
  );
}

/** The links to previews the account made, and withdrawing them: that takes access away, so it asks for no password. */
function PreviewLinks({ links, complete, url }: AccountSecurityProps["preview_links"] & { url: string }) {
  const t = useT();
  const clock = useClock();
  const { lang } = useMessages();
  if (links.length === 0) {
    return null;
  }
  const titleOf = (link: OwnPreviewLink) => link.title ?? t("auth-previews-unseen");
  return (
    <>
      <h2>{t("auth-previews-title")}</h2>
      <p>{t("auth-previews-description")}</p>
      {!complete && <Notice level="info">{t("auth-previews-more")}</Notice>}
      <DataTable
        caption={t("auth-previews-title")}
        rows={links}
        rowKey={(link) => link.id}
        empty={null}
        columns={[
          {
            key: "item",
            header: t("auth-previews-item"),
            rowHeader: true,
            render: (link) => <bdi>{link.by_token ? t("auth-previews-by-token", { title: titleOf(link) }) : titleOf(link)}</bdi>,
          },
          { key: "made", header: t("auth-previews-made"), render: (link) => <Time value={link.made_at} /> },
          { key: "until", header: t("auth-previews-until"), render: (link) => <Time value={link.until} /> },
          {
            key: "opened",
            header: t("auth-previews-opened"),
            render: (link) => (link.first_opened_at === null ? t("auth-previews-not-opened") : <Time value={link.first_opened_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (link) => (
              <ConfirmAction
                label={t("auth-previews-withdraw")}
                ariaLabel={t("auth-previews-withdraw-label", { title: titleOf(link), made: formatDateTime(link.made_at, lang, clock) })}
                title={t("auth-previews-withdraw-title")}
                message={t("auth-previews-withdraw-message")}
                onConfirm={() => {
                  router.delete(`${url}/${encodeURIComponent(link.id)}`, { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
      {links.length > 1 && (
        <ConfirmAction
          label={t("auth-previews-withdraw-all")}
          title={t("auth-previews-withdraw-all-title")}
          message={t("auth-previews-withdraw-all-message")}
          onConfirm={() => {
            router.delete(url, { preserveScroll: true });
          }}
        />
      )}
    </>
  );
}

export interface SignInSecurityProps extends AccountSecurityProps {
  place: SecurityPlace;
}

/**
 * The signed-in account's sign-in security: its authenticator app and recovery codes, where it is
 * signed in, and the links to previews it made. The one page of it, shown in the administration and on the site (`place`).
 */
export function SignInSecurity({ two_step, enrolment, recovery_codes, address, sessions, preview_links, place }: SignInSecurityProps) {
  const t = useT();
  const { enrolled, enrolled_at, recovery_codes_left, required, setup_in_progress } = two_step;
  return (
    <>
      <PageHeader title={t("auth-security-title")} description={t("auth-security-description")} />
      {recovery_codes !== null && <RecoveryCodes codes={recovery_codes} />}
      {address !== null && (
        <>
          <h2>{t("auth-address-title")}</h2>
          <p className="account-address">
            <bdi>{address.email}</bdi>{" "}
            <Badge tone={address.confirmed ? "success" : "warning"}>{address.confirmed ? t("auth-address-confirmed") : t("auth-address-unconfirmed")}</Badge>{" "}
            <Link href={address.href}>{t("site-account-address-manage")}</Link>
          </p>
        </>
      )}
      <h2>{t("auth-security-two-step")}</h2>
      <p>
        {t("auth-security-status")} <Badge tone={enrolled ? "success" : "neutral"}>{enrolled ? t("auth-security-on") : t("auth-security-off")}</Badge>
      </p>
      {enrolled && enrolled_at !== null && (
        <p>
          {t("auth-security-set-up")} <Time value={enrolled_at} />{t("auth-security-codes-left", { count: recovery_codes_left })}
        </p>
      )}
      {required && (
        <Notice level="info" title={t("auth-security-required-title")}>
          {t("auth-security-required-message")}
        </Notice>
      )}
      {enrolment === null && !setup_in_progress ? (
        <StepUpForm
          id="begin"
          heading={enrolled ? t("auth-security-replace-heading") : t("auth-security-setup-heading")}
          description={t("auth-security-begin-description")}
          submitLabel={enrolled ? t("auth-security-replace") : t("auth-security-setup")}
          method="post"
          url={securityUrl(place, "two-step")}
          variant="primary"
          secondStep={enrolled}
        />
      ) : (
        <EnrolmentPanel
          enrolment={enrolment}
          action={securityUrl(place, "two-step/confirm")}
          submitLabel={t("auth-security-turn-on")}
          askPassword
          actions={
            <Button
              onClick={() => {
                router.post(securityUrl(place, "two-step/cancel"));
              }}
            >
              {t("auth-security-cancel-setup")}
            </Button>
          }
        />
      )}
      {enrolled && (
        <>
          <StepUpForm
            id="codes"
            heading={t("auth-security-codes-heading")}
            description={t("auth-security-codes-description")}
            submitLabel={t("auth-security-codes-submit")}
            method="post"
            url={securityUrl(place, "recovery-codes")}
            confirm={{ title: t("auth-security-codes-confirm-title"), message: t("auth-security-codes-confirm-message") }}
            secondStep
          />
          {!required && (
            <StepUpForm
              id="remove"
              heading={t("auth-security-remove-heading")}
              description={t("auth-security-remove-description")}
              submitLabel={t("auth-security-remove")}
              method="delete"
              url={securityUrl(place, "two-step")}
              variant="danger"
              confirm={{
                title: t("auth-security-remove-confirm-title"),
                message: t("auth-security-remove-confirm-message"),
              }}
              secondStep
            />
          )}
        </>
      )}
      <Sessions sessions={sessions} url={securityUrl(place, "sessions")} secondStep={enrolled} />
      <PreviewLinks {...preview_links} url={securityUrl(place, "preview-links")} />
    </>
  );
}
