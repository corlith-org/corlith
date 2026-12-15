import { router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Checkbox, NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { SecondStepField } from "../../../components/SecondStepField";
import { useAppForm } from "../../../hooks/useAppForm";
import { API_TOKENS_URL, apiTokenUrl } from "../../../lib/routes";
import type { ApiTokenPayload, ApiTokenRow, ApiTokensProps } from "../../../types/contract";

const STATE_TONE = { active: "success", expired: "neutral", revoked: "danger" } as const;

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
    <form className="form" aria-label="Make a token" onSubmit={onSubmit}>
      <Field id="token-name" label="Name" description="What the token is for, such as the program that uses it." errors={form.error("name")} required>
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
        label="Expires after (days)"
        description={`Every token expires: from 1 to ${String(lifetime.max_days)} days (${String(lifetime.default_days)} when left empty).`}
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
        <legend>What the token may do</legend>
        <label className="checkbox-label">
          <Checkbox
            checked={narrowed}
            onCheckedChange={(on) => {
              form.set("scopes", on ? [] : null);
            }}
          />{" "}
          Only some of my permissions
        </label>
        <p className="field__description">
          Without this, the token may do everything your account may do. Either way it never does more than your account may at the time.
        </p>
        {narrowed && (
          <ul className="checklist" aria-label="Permissions of the token">
            {scopes.map((scope) => (
              <li key={scope.id}>
                <label className="checkbox-label">
                  <Checkbox
                    checked={chosen.includes(scope.id)}
                    onCheckedChange={(on) => {
                      toggle(scope.id, on);
                    }}
                  />{" "}
                  {scope.title} <code>{scope.id}</code>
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
      <Field id="token-password" label="Your current password" description="A token acts as you: confirm it is you." errors={form.error("password")} required>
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
          Make token
        </Button>
      </div>
    </form>
  );
}

/** The token just made: shown this once, with a way to copy it. */
function CreatedToken({ token, record }: NonNullable<ApiTokensProps["created"]>) {
  const [copied, setCopied] = useState(false);
  return (
    <Notice level="success" title={`Token “${record.name}” made`}>
      <p>Copy it now: it is shown only this once. Anyone who has it can act as you until it expires or you revoke it.</p>
      <p>
        <code aria-label="The new token">{token}</code>
      </p>
      <Button
        onClick={() => {
          void navigator.clipboard.writeText(token).then(() => {
            setCopied(true);
          });
        }}
      >
        {copied ? "Copied" : "Copy"}
      </Button>
    </Notice>
  );
}

/** The signed-in account's API tokens: make, list and revoke. */
export default function ApiTokens({ tokens, scopes, can_create, api_enabled, lifetime, created, second_step }: ApiTokensProps) {
  return (
    <>
      <PageHeader title="API tokens" description="Tokens let programs use the web API as you. Each is shown once, when it is made." />
      {!api_enabled && (
        <Notice level="warning" title="The web API is turned off">
          This site does not answer the API at the moment (<code>[api] enabled</code>); tokens made here work once it is turned on.
        </Notice>
      )}
      {created !== null && <CreatedToken token={created.token} record={created.record} />}
      {can_create ? (
        <>
          <h2>Make a token</h2>
          <CreateForm scopes={scopes} lifetime={lifetime} secondStep={second_step} />
        </>
      ) : (
        <p>Your account may not make API tokens.</p>
      )}
      <h2>Your tokens</h2>
      <DataTable<ApiTokenRow>
        caption="Your tokens"
        rows={tokens}
        rowKey={(row) => row.id}
        empty="You have no tokens."
        columns={[
          { key: "name", header: "Name", rowHeader: true, render: (row) => row.name },
          { key: "prefix", header: "Token", render: (row) => <code>{row.prefix}…</code> },
          {
            key: "scopes",
            header: "May do",
            render: (row) => (row.scopes === null ? "Everything you may do" : row.scopes.join(", ")),
          },
          { key: "state", header: "State", render: (row) => <Badge tone={STATE_TONE[row.state]}>{row.state}</Badge> },
          { key: "expires", header: "Expires", render: (row) => <Time value={row.expires_at} /> },
          {
            key: "used",
            header: "Last used",
            render: (row) => (row.last_used_at === null ? "Never" : <Time value={row.last_used_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.state === "active" ? (
                <ConfirmAction
                  label="Revoke"
                  ariaLabel={`Revoke the token ${row.name}`}
                  title={`Revoke the token “${row.name}”?`}
                  message="Programs using it stop working at once. This cannot be undone."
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
