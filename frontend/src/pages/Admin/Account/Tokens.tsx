import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CreatedToken, TokenTable } from "../../../components/TokenParts";
import { Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Checkbox, NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PermissionName } from "../../../components/PermissionName";
import { SecondStepField } from "../../../components/SecondStepField";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { API_TOKENS_URL, apiTokenUrl } from "../../../lib/routes";
import type { ApiTokenPayload, ApiTokensProps } from "../../../types/contract";

/** The configuration key that turns the web API on (a name, not text). */
const API_SETTING = "[api] enabled";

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
      {created !== null && <CreatedToken token={created.token} record={created.record} message={t("admin-account-made-message")} />}
      {can_create ? (
        <>
          <h2>{t("admin-account-make-token")}</h2>
          <CreateForm scopes={scopes} lifetime={lifetime} secondStep={second_step} />
        </>
      ) : (
        <p>{t("admin-account-cannot-create")}</p>
      )}
      <h2>{t("admin-account-your-tokens")}</h2>
      <TokenTable tokens={tokens} caption={t("admin-account-your-tokens")} empty={t("admin-account-no-tokens")} urlOf={apiTokenUrl} />
    </>
  );
}
