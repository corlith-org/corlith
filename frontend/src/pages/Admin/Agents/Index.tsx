import { Link, router } from "@inertiajs/react";
import { Fragment, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { AGENTS_PAUSE_ALL_URL, AGENTS_RESUME_ALL_URL, AGENTS_URL, agentUrl } from "../../../lib/routes";
import type { AgentPayload, AgentRow, AgentsIndexProps, DataClass, DataClassRow, ModelUser } from "../../../types/contract";
import { BudgetFields } from "./BudgetFields";
import { STATE_LABEL, STATE_TONE } from "./states";

const CLASS_LABEL: Record<DataClass, string> = {
  published_content: messageId("admin-agents-class-published-content"),
  unpublished_content: messageId("admin-agents-class-unpublished-content"),
  personal_data: messageId("admin-agents-class-personal-data"),
  configuration: messageId("admin-agents-class-configuration"),
  package_source: messageId("admin-agents-class-package-source"),
};

const ASKED_LABEL: Record<ModelUser, string> = {
  site_assistant: messageId("admin-agents-policy-asked-site"),
  plugin_assistant: messageId("admin-agents-policy-asked-plugin"),
};

function CreateForm({ budgets }: Pick<AgentsIndexProps, "budgets">) {
  const t = useT();
  const form = useAppForm<AgentPayload>({ name: "", owner: "", ...budgets.default });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", AGENTS_URL, { preserveState: "errors" });
  };
  return (
    <form className="form" aria-label={t("admin-agents-make")} onSubmit={onSubmit}>
      <Field id="agent-name" label={t("admin-agents-name")} description={t("admin-agents-name-description")} errors={form.error("name")} required>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.name}
            maxLength={48}
            autoCapitalize="none"
            spellCheck={false}
            onValueChange={(name) => {
              form.set("name", name);
            }}
          />
        )}
      </Field>
      <Field id="agent-owner" label={t("admin-agents-owner")} description={t("admin-agents-owner-description")} errors={form.error("owner")}>
        {(control) => (
          <TextInput
            {...control}
            value={form.data.owner}
            autoCapitalize="none"
            autoComplete="off"
            spellCheck={false}
            onValueChange={(owner) => {
              form.set("owner", owner);
            }}
          />
        )}
      </Field>
      <BudgetFields
        value={form.data}
        max={budgets.max}
        errors={(field) => form.error(field)}
        onChange={(field, value) => {
          form.set(field, value);
        }}
      />
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing || form.data.name === ""}>
          {t("admin-agents-make-submit")}
        </Button>
      </div>
    </form>
  );
}

/** Which classes of data one provider may be sent. */
function ClassTable({ caption, classes }: { caption: string; classes: DataClassRow[] }) {
  const t = useT();
  return (
    <DataTable
      caption={caption}
      rows={classes}
      rowKey={(row) => row.class}
      empty=""
      columns={[
        { key: "class", header: t("admin-agents-policy-class"), rowHeader: true, render: (row) => t(CLASS_LABEL[row.class]) },
        {
          key: "allowed",
          header: t("admin-agents-policy-allowed"),
          render: (row) => (
            <Badge tone={row.allowed ? "success" : "neutral"}>{t(row.allowed ? "admin-agents-policy-yes" : "admin-agents-policy-no")}</Badge>
          ),
        },
      ]}
    />
  );
}

/** Which assistants ask a provider. */
function AskedBy({ users }: { users: ModelUser[] }) {
  const t = useT();
  if (users.length === 0) return <p>{t("admin-agents-policy-asked-nobody")}</p>;
  return users.map((user) => <p key={user}>{t(ASKED_LABEL[user])}</p>);
}

/** What the settings let each model provider receive: to read, never to change here. */
function Policies({ policy, named_policies }: Pick<AgentsIndexProps, "policy" | "named_policies">) {
  const t = useT();
  const { provider, setting } = policy;
  return (
    <>
      <h2>{t("admin-agents-policy")}</h2>
      {(provider !== null || named_policies.length === 0) && (
        <>
          <p>
            {provider === null
              ? t("admin-agents-policy-none", { setting })
              : t(policy.self_hosted ? "admin-agents-policy-self-hosted" : "admin-agents-policy-outside", { provider, setting })}
          </p>
          {named_policies.length > 0 && <AskedBy users={policy.used_by} />}
          <ClassTable caption={t("admin-agents-policy")} classes={policy.classes} />
        </>
      )}
      {named_policies.map((named) => (
        <Fragment key={named.setting}>
          <p>{t("admin-agents-policy-named", { provider: named.provider, setting: named.setting })}</p>
          {!named.configured && <p>{t("admin-agents-policy-no-key")}</p>}
          <AskedBy users={named.used_by} />
          <ClassTable caption={t("admin-agents-policy-named-caption", { provider: named.provider })} classes={named.classes} />
        </Fragment>
      ))}
    </>
  );
}

/** The site's agents: list them, make one, pause or resume all, and read the data policy. */
export default function AgentsIndex({ agents, all_paused, api_enabled, budgets, policy, named_policies }: AgentsIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-agents-title")}
        description={t("admin-agents-description")}
        actions={
          all_paused ? (
            <ConfirmAction
              label={t("admin-agents-resume-all")}
              title={t("admin-agents-resume-all-title")}
              message={t("admin-agents-resume-all-message")}
              onConfirm={() => {
                router.post(AGENTS_RESUME_ALL_URL, {}, { preserveScroll: true });
              }}
            />
          ) : (
            <ConfirmAction
              label={t("admin-agents-pause-all")}
              title={t("admin-agents-pause-all-title")}
              message={t("admin-agents-pause-all-message")}
              onConfirm={() => {
                router.post(AGENTS_PAUSE_ALL_URL, {}, { preserveScroll: true });
              }}
            />
          )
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
      <DataTable<AgentRow>
        caption={t("admin-agents-list")}
        rows={agents}
        rowKey={(row) => row.id}
        empty={t("admin-agents-none")}
        columns={[
          { key: "name", header: t("admin-agents-name"), rowHeader: true, render: (row) => <Link href={agentUrl(row.id)}>{row.name}</Link> },
          { key: "owner", header: t("admin-agents-owner"), render: (row) => row.owner },
          { key: "state", header: t("admin-agents-state"), render: (row) => <Badge tone={STATE_TONE[row.state]}>{t(STATE_LABEL[row.state])}</Badge> },
          {
            key: "budgets",
            header: t("admin-agents-budgets"),
            render: ({ budgets: own }) =>
              t("admin-agents-summary", { calls: own.calls_per_minute, changes: own.changes_per_day, tokens: own.tokens_per_day }),
          },
        ]}
      />
      <h2>{t("admin-agents-make")}</h2>
      <CreateForm budgets={budgets} />
      <Policies policy={policy} named_policies={named_policies} />
    </>
  );
}
