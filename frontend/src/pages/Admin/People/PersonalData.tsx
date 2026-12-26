import { router } from "@inertiajs/react";
import type { ReactNode, SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { Notice, Time } from "../../../components/display";
import { ConfirmAction } from "../../../components/Dialog";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { PERSONAL_ERASE_URL, PERSONAL_EXPORT_URL } from "../../../lib/routes";
import type { MailAddressPayload, PersonalData, PersonalDataProps, PersonalErased, PersonalUnreached } from "../../../types/contract";

const FILE_NAME = "personal-data.json";

const UNREACHED = {
  cannot_say: "admin-personal-why-cannot-say",
  not_running: "admin-personal-why-not-running",
  failed: "admin-personal-why-failed",
  unfinished: "admin-personal-why-unfinished",
  more_left: "admin-personal-why-more-left",
  values_name_them: "admin-personal-why-values",
  mail_names_them: "admin-personal-why-mail",
  records_name_them: "admin-personal-why-records",
} as const;

/** Keeps what is shown as a file: made in the browser, so the address is in no URL. */
function save(found: PersonalData) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(found, null, 2)], { type: "application/json" }));
  const link = document.createElement("a");
  link.href = url;
  link.download = FILE_NAME;
  link.click();
  URL.revokeObjectURL(url);
}

/** Why each plugin may keep more, never folded away: nothing here is done. */
function Unreached({ title, unreached }: { title: string; unreached: PersonalUnreached[] }) {
  const t = useT();
  if (unreached.length === 0) {
    return null;
  }
  return (
    <Notice level="warning" title={title}>
      <ul>
        {unreached.map(({ plugin, why, collection }) => (
          <li key={`${plugin}/${why}/${collection ?? ""}`}>{t(UNREACHED[why], { plugin, collection: collection ?? "" })}</li>
        ))}
      </ul>
    </Notice>
  );
}

interface Other {
  id: string;
  plugin: string;
  kind: string;
  content: ReactNode;
}

function Found({ email, found }: { email: string; found: PersonalData }) {
  const t = useT();
  const others: Other[] = [
    ...found.jobs.map((job) => ({ ...job, kind: t("admin-personal-job"), content: <code>{JSON.stringify(job.payload)}</code> })),
    ...found.files.map((file) => ({ ...file, kind: t("admin-personal-file"), content: file.name })),
    ...found.grants.map((grant) => ({ ...grant, kind: t("admin-personal-grant"), content: <Time value={grant.until} /> })),
    ...found.submissions.map((sent) => ({ ...sent, kind: t("admin-personal-submission"), content: <Time value={sent.sent_at} /> })),
    ...found.values.map((entry, at) => ({
      id: String(at),
      plugin: entry.plugin,
      kind: t("admin-personal-value"),
      content: <code>{JSON.stringify(entry.key === null ? entry.value : { [entry.key]: entry.value })}</code>,
    })),
    // The site's own, not a plugin's.
    ...found.addresses.map((waiting, at) => ({
      id: String(at),
      plugin: t("admin-personal-site-itself"),
      kind: t("admin-personal-waiting-address"),
      content: (
        <>
          <bdi>{waiting.address}</bdi> <Time value={waiting.expires_at} />
        </>
      ),
    })),
  ];
  const nothing = found.records.length === 0 && found.messages.length === 0 && others.length === 0 && found.sender === null && found.site_assistant === undefined;
  return (
    <>
      <Unreached title={t("admin-personal-maybe-more")} unreached={found.unreached} />
      {found.no_mail !== null && <p>{t("admin-personal-no-mail")}</p>}
      {found.sender !== null && <p>{t("admin-personal-sender")}</p>}
      {found.site_assistant !== undefined && <p>{t("admin-personal-site-assistant")}</p>}
      {nothing ? <p role="status">{t("admin-personal-none")}</p> : <Tables email={email} found={found} others={others} />}
    </>
  );
}

function Tables({ email, found, others }: { email: string; found: PersonalData; others: Other[] }) {
  const t = useT();
  return (
    <>
      <DataTable
        caption={t("admin-personal-records")}
        rows={found.records}
        rowKey={(row) => `${row.plugin}/${row.collection}/${row.id}`}
        empty={t("admin-personal-none")}
        columns={[
          { key: "plugin", header: t("admin-personal-plugin"), rowHeader: true, render: (row) => row.plugin },
          { key: "collection", header: t("admin-personal-collection"), render: (row) => row.collection },
          { key: "content", header: t("admin-personal-content"), render: (row) => <code>{JSON.stringify(row.value)}</code> },
        ]}
      />
      <DataTable
        caption={t("admin-personal-messages")}
        rows={found.messages}
        rowKey={(row) => row.id}
        empty={t("admin-personal-none")}
        columns={[
          { key: "plugin", header: t("admin-personal-plugin"), rowHeader: true, render: (row) => row.plugin },
          { key: "subject", header: t("admin-personal-subject"), render: (row) => row.subject },
          { key: "content", header: t("admin-personal-content"), render: (row) => row.text ?? "" },
        ]}
      />
      <DataTable
        caption={t("admin-personal-others")}
        rows={others}
        rowKey={(row) => `${row.kind}/${row.plugin}/${row.id}`}
        empty={t("admin-personal-none")}
        columns={[
          { key: "plugin", header: t("admin-personal-plugin"), rowHeader: true, render: (row) => row.plugin },
          { key: "kind", header: t("admin-personal-kind"), render: (row) => row.kind },
          { key: "content", header: t("admin-personal-content"), render: (row) => row.content },
        ]}
      />
      <div className="filters__actions">
        <Button
          onClick={() => {
            save(found);
          }}
        >
          {t("admin-personal-save")}
        </Button>
        <ConfirmAction
          label={t("admin-personal-erase")}
          title={t("admin-personal-erase-title", { address: email })}
          message={t("admin-personal-erase-message")}
          onConfirm={() => {
            router.post(PERSONAL_ERASE_URL, { email });
          }}
        />
      </div>
    </>
  );
}

/** What an erasure that is not complete did, and what it left. */
function Erased({ erased }: { erased: PersonalErased }) {
  const t = useT();
  return (
    <>
      <Notice level="warning" title={t("admin-personal-incomplete")}>
        <p>
          {t("admin-personal-erased-so-far", {
            records: erased.records,
            messages: erased.messages,
            jobs: erased.jobs,
            files: erased.files,
            values: erased.values,
          })}
        </p>
        {erased.running > 0 && <p>{t("admin-personal-running", { count: erased.running })}</p>}
      </Notice>
      {erased.left.length > 0 && (
        <Notice level="warning" title={t("admin-personal-left")}>
          <ul>
            {erased.left.map(({ plugin, text }) => (
              <li key={`${plugin}/${text}`}>{t("admin-personal-left-says", { plugin, text })}</li>
            ))}
          </ul>
        </Notice>
      )}
      <Unreached title={t(erased.left.length > 0 ? "admin-personal-maybe-more" : "admin-personal-left")} unreached={erased.unreached} />
    </>
  );
}

/** What plugins keep about the person with one e-mail address: shown, saved, erased. */
export default function PersonalDataPage({ email, found, erased }: PersonalDataProps) {
  const t = useT();
  const form = useAppForm<MailAddressPayload>({ email });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", PERSONAL_EXPORT_URL);
  };
  return (
    <>
      <PageHeader title={t("admin-personal-title")} description={t("admin-personal-description")} />
      <form className="filters" aria-label={t("admin-personal-title")} onSubmit={onSubmit}>
        <Field id="personal-email" label={t("admin-personal-address")} errors={form.error("email")}>
          {(control) => (
            <TextInput
              {...control}
              type="email"
              value={form.data.email}
              onValueChange={(value) => {
                form.set("email", value);
              }}
            />
          )}
        </Field>
        <div className="filters__actions">
          <Button type="submit" disabled={form.processing || form.data.email.trim() === ""}>
            {t("admin-personal-find")}
          </Button>
        </div>
      </form>
      {erased !== null && <Erased erased={erased} />}
      {found !== null && <Found email={email} found={found} />}
    </>
  );
}
