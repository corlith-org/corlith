import { router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { Checkbox, NumberInput, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { PermissionName } from "../../../components/PermissionName";
import { SecondStepField } from "../../../components/SecondStepField";
import { CreatedToken, TokenTable } from "../../../components/TokenParts";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { agentTokenUrl, agentUrl } from "../../../lib/routes";
import type { AgentBudgetsPayload, AgentShowProps, AgentTokenPayload } from "../../../types/contract";
import { BudgetFields } from "./BudgetFields";
import { STATE_LABEL, STATE_TONE } from "./states";

function BudgetsForm({ agent, max }: Pick<AgentShowProps, "agent" | "max">) {
  const t = useT();
  const form = useAppForm<AgentBudgetsPayload>({ ...agent.budgets });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", agentUrl(agent.id), { preserveState: "errors", preserveScroll: true });
  };
  return (
    <form className="form" aria-label={t("admin-agents-budgets")} onSubmit={onSubmit}>
      <BudgetFields
        value={form.data}
        max={max}
        errors={(field) => form.error(field)}
        onChange={(field, value) => {
          form.set(field, value);
        }}
      />
      <div className="form__actions">
        <Button type="submit" disabled={form.processing}>
          {t("admin-agents-budgets-save")}
        </Button>
      </div>
    </form>
  );
}

/** Make a token for the agent: always with a scope, and with the password again. */
function TokenForm({ agent, scopes, lifetime, second_step }: Pick<AgentShowProps, "agent" | "scopes" | "lifetime" | "second_step">) {
  const t = useT();
  const form = useAppForm<AgentTokenPayload>({ name: "", expires_in_days: lifetime.default_days, scopes: [], password: "", otp: "" });
  const chosen = form.data.scopes;
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", agentUrl(agent.id, "tokens"), {
      preserveState: "errors",
      onFinish: () => {
        form.set("password", "");
        form.set("otp", "");
      },
    });
  };
  return (
    <form className="form" aria-label={t("admin-agents-make-token")} onSubmit={onSubmit}>
      <Field id="token-name" label={t("admin-account-name")} description={t("admin-agents-token-description")} errors={form.error("name")} required>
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
        <p className="field__description">{t("admin-agents-scope-description")}</p>
        <ul className="checklist" aria-label={t("admin-account-scope-list")}>
          {scopes.map((scope) => (
            <li key={scope.id}>
              <label className="checkbox-label">
                <Checkbox
                  checked={chosen.includes(scope.id)}
                  onCheckedChange={(on) => {
                    form.set("scopes", on ? [...chosen, scope.id] : chosen.filter((id) => id !== scope.id));
                  }}
                />{" "}
                <PermissionName permission={scope} />
              </label>
            </li>
          ))}
        </ul>
        {form.error("scopes").map((message) => (
          <p key={message} className="field__errors">
            {message}
          </p>
        ))}
      </fieldset>
      <Field
        id="token-password"
        label={t("admin-account-your-password")}
        description={t("admin-agents-password-description")}
        errors={form.error("password")}
        required
      >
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
      {second_step && (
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
        <Button
          type="submit"
          variant="primary"
          disabled={form.processing || chosen.length === 0 || form.data.password === "" || (second_step && !form.data.otp)}
        >
          {t("admin-account-make")}
        </Button>
      </div>
    </form>
  );
}

/** One agent: its state, what it used, its budgets and its tokens. */
export default function AgentShow(props: AgentShowProps) {
  const { agent, all_paused, api_enabled, used, max, tokens, created } = props;
  const t = useT();
  const { name } = agent;
  const { calls_per_minute, changes_per_day, tokens_per_day } = agent.budgets;
  const act = (action: "pause" | "resume") => () => {
    router.post(agentUrl(agent.id, action), {}, { preserveScroll: true });
  };
  return (
    <>
      <PageHeader
        title={name}
        description={t("admin-agents-of", { owner: agent.owner ?? "" })}
        actions={
          <>
            {agent.state === "paused" ? (
              <ConfirmAction
                label={t("admin-agents-resume")}
                title={t("admin-agents-resume-title", { name })}
                message={t("admin-agents-resume-message")}
                onConfirm={act("resume")}
              />
            ) : (
              <ConfirmAction
                label={t("admin-agents-pause")}
                title={t("admin-agents-pause-title", { name })}
                message={t("admin-agents-pause-message")}
                onConfirm={act("pause")}
              />
            )}
            <ConfirmAction
              label={t("admin-agents-delete")}
              title={t("admin-agents-delete-title", { name })}
              message={t("admin-agents-delete-message")}
              onConfirm={() => {
                router.delete(agentUrl(agent.id));
              }}
            />
          </>
        }
      />
      {all_paused && (
        <Notice level="warning" title={t("admin-agents-all-paused-title")}>
          {t("admin-agents-all-paused-message")}
        </Notice>
      )}
      {!api_enabled && (
        <Notice level="warning" title={t("admin-account-api-off-title")}>
          {t("admin-agents-api-off")}
        </Notice>
      )}
      {created !== null && <CreatedToken token={created.token} record={created.record} message={t("admin-agents-made-message")} />}
      <p>
        {t("admin-agents-state")}: <Badge tone={STATE_TONE[agent.state]}>{t(STATE_LABEL[agent.state])}</Badge>
      </p>
      <h2>{t("admin-agents-used")}</h2>
      <dl className="key-value">
        <dt>{t("admin-agents-calls")}</dt>
        <dd>{t("admin-agents-used-of", { used: used.calls, limit: calls_per_minute })}</dd>
        <dt>{t("admin-agents-changes")}</dt>
        <dd>{t("admin-agents-used-of", { used: used.changes, limit: changes_per_day })}</dd>
        <dt>{t("admin-agents-tokens")}</dt>
        <dd>{t("admin-agents-used-of", { used: used.tokens, limit: tokens_per_day })}</dd>
      </dl>
      <h2>{t("admin-agents-budgets")}</h2>
      <BudgetsForm agent={agent} max={max} />
      <h2>{t("admin-agents-its-tokens")}</h2>
      <TokenTable
        tokens={tokens}
        caption={t("admin-agents-its-tokens")}
        empty={t("admin-agents-no-tokens")}
        urlOf={(token) => agentTokenUrl(agent.id, token)}
      />
      <h2>{t("admin-agents-make-token")}</h2>
      <TokenForm agent={agent} scopes={props.scopes} lifetime={props.lifetime} second_step={props.second_step} />
    </>
  );
}
