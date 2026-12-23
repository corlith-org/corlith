import { Link, router } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Notice, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { JOBS_URL, MAIL_SENDER_REMOVE_URL, MAIL_SENDERS_URL, MAIL_SUPPRESS_URL, MAIL_UNSUPPRESS_URL, MAIL_URL } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { MailAddressPayload, MailIndexProps, MailSender, MailSenderPayload, MailSuppression } from "../../../types/contract";

/** The configuration key and value that send mail (names, not text). */
const TRANSPORT_SETTING = "mail.transport";
const SMTP_VALUE = " smtp";

const TRANSPORTS: Record<MailIndexProps["transport"]["kind"], string> = {
  smtp: messageId("admin-mail-transport-smtp"),
  log: messageId("admin-mail-transport-log"),
  custom: messageId("admin-mail-transport-custom"),
};

function AddSuppression() {
  const t = useT();
  const form = useAppForm<MailAddressPayload>({ email: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", MAIL_SUPPRESS_URL, {
      onSuccess: () => {
        form.set("email", "");
      },
    });
  };
  return (
    <form className="filters" aria-label={t("admin-mail-stop")} onSubmit={onSubmit}>
      <Field id="suppress-email" label={t("admin-mail-stop-address")} errors={form.error("email")}>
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
          {t("admin-mail-suppress")}
        </Button>
      </div>
    </form>
  );
}

function AddSender() {
  const t = useT();
  const form = useAppForm<MailSenderPayload>({ sender: "" });
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", MAIL_SENDERS_URL, {
      onSuccess: () => {
        form.set("sender", "");
      },
    });
  };
  return (
    <form className="filters" aria-label={t("admin-mail-sender-add")} onSubmit={onSubmit}>
      <Field id="sender-email" label={t("admin-mail-sender-new")} errors={form.error("sender")}>
        {(control) => (
          <TextInput
            {...control}
            type="email"
            value={form.data.sender}
            onValueChange={(value) => {
              form.set("sender", value);
            }}
          />
        )}
      </Field>
      <div className="filters__actions">
        <Button type="submit" disabled={form.processing || form.data.sender.trim() === ""}>
          {t("admin-mail-sender-ask")}
        </Button>
      </div>
    </form>
  );
}

/** The addresses packages may send from beside the site's own. */
function Senders({ senders }: { senders: MailSender[] }) {
  const t = useT();
  return (
    <>
      <h2>{t("admin-mail-senders")}</h2>
      <p>{t("admin-mail-senders-description")}</p>
      <Notice level="info" title={t("admin-mail-senders-records-title")}>
        <p>{t("admin-mail-senders-records")}</p>
      </Notice>
      <AddSender />
      <DataTable<MailSender>
        caption={t("admin-mail-senders")}
        rows={senders}
        rowKey={(row) => row.address}
        empty={t("admin-mail-senders-none")}
        columns={[
          { key: "address", header: t("admin-mail-address"), rowHeader: true, render: (row) => row.address },
          {
            key: "confirmed",
            header: t("admin-mail-sender-confirmed"),
            render: (row) => (row.confirmed_at === null ? t("admin-mail-sender-waiting") : <Time value={row.confirmed_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label={t("admin-mail-sender-remove")}
                ariaLabel={t("admin-mail-sender-remove-label", { address: row.address })}
                title={t("admin-mail-sender-remove-title", { address: row.address })}
                message={t("admin-mail-sender-remove-message")}
                onConfirm={() => {
                  router.post(MAIL_SENDER_REMOVE_URL, { sender: row.address }, { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
    </>
  );
}

/** How outbound mail is set up, the mail queue, and the addresses mail is not sent to. */
export default function MailIndex({ transport, accounts, queue, senders, suppressions, paging }: MailIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader title={t("admin-mail-title")} description={t("admin-mail-description")} />
      {!transport.configured && (
        <Notice level="warning" title={t("admin-mail-off-title")}>
          <p>
            {t("admin-mail-off-before")} <code>{TRANSPORT_SETTING}</code> {t("admin-mail-off-to")}
            <code>{SMTP_VALUE}</code> {t("admin-mail-off-after")}
          </p>
        </Notice>
      )}
      <dl className="key-value">
        <dt>{t("admin-mail-transport")}</dt>
        <dd>{t(TRANSPORTS[transport.kind])}</dd>
        {transport.host !== null && (
          <>
            <dt>{t("admin-mail-server")}</dt>
            <dd>{`${transport.host}:${transport.port ?? ""} (${transport.tls ?? "start_tls"})`}</dd>
          </>
        )}
        <dt>{t("admin-mail-from")}</dt>
        <dd>{transport.from}</dd>
        <dt>{t("admin-mail-signup")}</dt>
        <dd>{accounts.registration ? t("admin-mail-open") : t("admin-mail-closed")}</dd>
        <dt>{t("admin-mail-reset")}</dt>
        <dd>{accounts.password_reset ? t("admin-account-on") : t("admin-account-off")}</dd>
        <dt>{t("admin-mail-waiting")}</dt>
        <dd>{queue.pending + queue.running}</dd>
        <dt>{t("admin-mail-failed")}</dt>
        <dd>
          {queue.dead}{" "}
          <Link href={buildUrl(JOBS_URL, { queue: queue.queue, state: "dead" })}>{t("admin-mail-jobs-link")}</Link>
        </dd>
      </dl>
      <Senders senders={senders} />
      <h2>{t("admin-mail-suppressed")}</h2>
      <p>{t("admin-mail-suppressed-description")}</p>
      <AddSuppression />
      <DataTable<MailSuppression>
        caption={t("admin-mail-suppressed")}
        rows={suppressions}
        rowKey={(row) => row.address}
        empty={t("admin-mail-none")}
        columns={[
          { key: "address", header: t("admin-mail-address"), rowHeader: true, render: (row) => row.address },
          { key: "reason", header: t("admin-mail-reason"), render: (row) => row.reason },
          { key: "created", header: t("admin-mail-since"), render: (row) => <Time value={row.created_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label={t("admin-mail-allow")}
                ariaLabel={t("admin-mail-allow-label", { address: row.address })}
                title={t("admin-mail-allow-title", { address: row.address })}
                message={t("admin-mail-allow-message")}
                onConfirm={() => {
                  router.post(MAIL_UNSUPPRESS_URL, { email: row.address }, { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
      {(paging.offset > 0 || paging.more) && (
        <nav className="pagination" aria-label={t("ui-pagination")}>
          {paging.offset > 0 && (
            <Link href={buildUrl(MAIL_URL, { offset: Math.max(0, paging.offset - paging.page_size) || undefined })}>{t("common-previous")}</Link>
          )}
          {paging.more && <Link href={buildUrl(MAIL_URL, { offset: paging.offset + paging.page_size })}>{t("common-next")}</Link>}
        </nav>
      )}
    </>
  );
}
