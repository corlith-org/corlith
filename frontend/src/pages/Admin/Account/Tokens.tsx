import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Checkbox, NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PermissionName } from "../../../components/PermissionName";
import { SecondStepField } from "../../../components/SecondStepField";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { API_TOKENS_URL, apiTokenUrl } from "../../../lib/routes";
import type { ApiTokenPayload, ApiTokenRow, ApiTokensProps } from "../../../types/contract";

/** The configuration key that turns the web API on (a name, not text). */
const API_SETTING = "[api] enabled";

const STATE_TONE = { active: "success", expired: "neutral", revoked: "danger" } as const;
const STATE_LABEL = {
  active: messageId("admin-account-state-active"),
  expired: messageId("admin-account-state-expired"),
  revoked: messageId("admin-account-state-revoked"),
} as const;

interface CreateFormProps {
  scopes: ApiTokensProps["scopes"];
  lifetime: ApiTokensProps["lifetime"];
  /** The account has an authenticator: a code of it is asked for as well. */
  secondStep: boolean;
}

/**
 * Make a token: a name, a lifetime, optionally a narrower scope, and the password again (and a
 * code of the account's authenticator, when it has one).
 */
function CreateForm({ scopes, lifetime, secondStep }: CreateFormProps) {
  const t = useT();
  const form = useAppForm<ApiTokenPayload>({ name: "", expires_in_days: lifetime.default_days, scopes: null, password: "", otp: "" });
  const narrowed = form.data.scopes !== null;
  const chosen = form.data.scopes ?? [];
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", API_TOKENS_URL, {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  const toggle = (id: string, on: boolean) => {
    form.set("scopes", on ? [...chosen, id] : chosen.filter((scope) => scope !== id));
  };
  return (
    <form className="form" aria-label={t("admin-account-make-token")} onSubmit={onSubmit}>
      <Field id="token-name" label={t("admin-account-name")} description={t("admin-account-name-description")} errors={form.error("name")} required>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.name}
            maxLength={80}
            onValueChange={(name) => {
              form.set("name", name);
            }}
          />
        )}
      </Field>
      <Field
        id="token-days"
        label={t("admin-account-days")}
        description={t("admin-account-days-description", { max: lifetime.max_days, default: lifetime.default_days })}
        errors={form.error("expires_in_days")}
        required
      >
        {(control) => (
          <NumberInput
            {...control}
            integer
            min={1}
            max={lifetime.max_days}
            value={form.data.expires_in_days}
            onValueChange={(days) => {
              form.set("expires_in_days", days);
            }}
          />
        )}
      </Field>
      <fieldset className="fieldset">
        <legend>{t("admin-account-scope-legend")}</legend>
        <label className="checkbox-label">
          <Checkbox
            checked={narrowed}
            onCheckedChange={(on) => {
              form.set("scopes", on ? [] : null);
            }}
          />{" "}
          {t("admin-account-scope-some")}
        </label>
        <p className="field__description">
          {t("admin-account-scope-description")}
        </p>
        {narrowed && (
          <ul className="checklist" aria-label={t("admin-account-scope-list")}>
            {scopes.map((scope) => (
              <li key={scope.id}>
                <label className="checkbox-label">
                  <Checkbox
                    checked={chosen.includes(scope.id)}
                    onCheckedChange={(on) => {
                      toggle(scope.id, on);
                    }}
                  />{" "}
                  <PermissionName permission={scope} />
                </label>
              </li>
            ))}
          </ul>
        )}
        {form.error("scopes").map((message) => (
          <p key={message} className="field__errors">
            {message}
          </p>
        ))}
      </fieldset>
      <Field id="token-password" label={t("admin-account-your-password")} description={t("admin-account-password-description")} errors={form.error("password")} required>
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
          id="token-otp"
          value={form.data.otp ?? ""}
          onValueChange={(otp) => {
            form.set("otp", otp);
          }}
          errors={form.error("otp")}
        />
      )}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.password === "" || (secondStep && !form.data.otp)}>
          {t("admin-account-make")}
        </Button>
      </div>
    </form>
  );
}

/** The token just made: shown this once, with a way to copy it. */
function CreatedToken({ token, record }: NonNullable<ApiTokensProps["created"]>) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <Notice level="success" title={t("admin-account-made-title", { name: record.name })}>
      <p>{t("admin-account-made-message")}</p>
      <p>
        <code aria-label={t("admin-account-new-token")}>{token}</code>
      </p>
      <Button
        onClick={() => {
          void navigator.clipboard.writeText(token).then(() => {
            setCopied(true);
          });
        }}
      >
        {copied ? t("admin-account-copied") : t("admin-account-copy")}
      </Button>
    </Notice>
  );
}

/** The signed-in account's API tokens: make, list and revoke. */
export default function ApiTokens({ tokens, scopes, can_create, api_enabled, lifetime, created, second_step }: ApiTokensProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-account-tokens-title")} description={t("admin-account-tokens-description")} />
      {!api_enabled && (
        <Notice level="warning" title={t("admin-account-api-off-title")}>
          {t("admin-account-api-off-before")}<code>{API_SETTING}</code>{t("admin-account-api-off-after")}
        </Notice>
      )}
      {created !== null && <CreatedToken token={created.token} record={created.record} />}
      {can_create ? (
        <>
          <h2>{t("admin-account-make-token")}</h2>
          <CreateForm scopes={scopes} lifetime={lifetime} secondStep={second_step} />
        </>
      ) : (
        <p>{t("admin-account-cannot-create")}</p>
      )}
      <h2>{t("admin-account-your-tokens")}</h2>
      <DataTable<ApiTokenRow>
        caption={t("admin-account-your-tokens")}
        rows={tokens}
        rowKey={(row) => row.id}
        empty={t("admin-account-no-tokens")}
        columns={[
          { key: "name", header: t("admin-account-name"), rowHeader: true, render: (row) => row.name },
          { key: "prefix", header: t("admin-account-token"), render: (row) => <code>{row.prefix}…</code> },
          {
            key: "scopes",
            header: t("admin-account-may-do"),
            render: (row) => (row.scopes === null ? t("admin-account-everything") : row.scopes.join(", ")),
          },
          { key: "state", header: t("admin-account-state"), render: (row) => <Badge tone={STATE_TONE[row.state]}>{t(STATE_LABEL[row.state])}</Badge> },
          { key: "expires", header: t("admin-account-expires"), render: (row) => <Time value={row.expires_at} /> },
          {
            key: "used",
            header: t("admin-account-last-used"),
            render: (row) => (row.last_used_at === null ? t("admin-account-never") : <Time value={row.last_used_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.state === "active" ? (
                <ConfirmAction
                  label={t("admin-account-revoke")}
                  ariaLabel={t("admin-account-revoke-label", { name: row.name })}
                  title={t("admin-account-revoke-title", { name: row.name })}
                  message={t("admin-account-revoke-message")}
                  onConfirm={() => {
                    router.delete(apiTokenUrl(row.id), { preserveScroll: true });
                  }}
                />
              ) : null,
          },
        ]}
      />
    </>
  );
}
