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
import { JOBS_URL, MAIL_SUPPRESS_URL, MAIL_UNSUPPRESS_URL, MAIL_URL } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { MailAddressPayload, MailIndexProps, MailSuppression } from "../../../types/contract";

const TRANSPORTS: Record<MailIndexProps["transport"]["kind"], string> = {
  smtp: "SMTP",
  log: "Log only (nothing is sent)",
  custom: "Supplied by the application",
};

function AddSuppression() {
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
    <form className="filters" aria-label="Stop mail to an address" onSubmit={onSubmit}>
      <Field id="suppress-email" label="Address to stop mail to" errors={form.error("email")}>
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
          Suppress
        </Button>
      </div>
    </form>
  );
}

/** How outbound mail is set up, the mail queue, and the addresses mail is not sent to. */
export default function MailIndex({ transport, accounts, queue, suppressions, paging }: MailIndexProps) {
  return (
    <>
      <PageHeader title="Mail" description="Account mail (sign-up links, password resets and notices) leaves the site through this transport." />
      {!transport.configured && (
        <Notice level="warning" title="Mail is not being sent">
          <p>
            The log transport only writes messages to the log, so sign-up and password reset are off. Set <code>mail.transport</code> to
            <code> smtp</code> to send mail.
          </p>
        </Notice>
      )}
      <dl className="key-value">
        <dt>Transport</dt>
        <dd>{TRANSPORTS[transport.kind]}</dd>
        {transport.host !== null && (
          <>
            <dt>Server</dt>
            <dd>{`${transport.host}:${transport.port ?? ""} (${transport.tls ?? "start_tls"})`}</dd>
          </>
        )}
        <dt>Sent from</dt>
        <dd>{transport.from}</dd>
        <dt>Public sign-up</dt>
        <dd>{accounts.registration ? "Open" : "Closed"}</dd>
        <dt>Password reset</dt>
        <dd>{accounts.password_reset ? "On" : "Off"}</dd>
        <dt>Waiting to be sent</dt>
        <dd>{queue.pending + queue.running}</dd>
        <dt>Failed for good</dt>
        <dd>
          {queue.dead}{" "}
          <Link href={buildUrl(JOBS_URL, { queue: queue.queue, state: "dead" })}>Show on the jobs page</Link>
        </dd>
      </dl>
      <h2>Suppressed addresses</h2>
      <p>No mail is sent to these addresses: delivery to them is skipped.</p>
      <AddSuppression />
      <DataTable<MailSuppression>
        caption="Suppressed addresses"
        rows={suppressions}
        rowKey={(row) => row.address}
        empty="No address is suppressed."
        columns={[
          { key: "address", header: "Address", rowHeader: true, render: (row) => row.address },
          { key: "reason", header: "Reason", render: (row) => row.reason },
          { key: "created", header: "Since", render: (row) => <Time value={row.created_at} /> },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) => (
              <ConfirmAction
                label="Allow again"
                ariaLabel={`Allow mail to ${row.address} again`}
                title={`Send mail to ${row.address} again?`}
                message="Mail to this address is no longer skipped."
                onConfirm={() => {
                  router.post(MAIL_UNSUPPRESS_URL, { email: row.address }, { preserveScroll: true });
                }}
              />
            ),
          },
        ]}
      />
      {(paging.offset > 0 || paging.more) && (
        <nav className="pagination" aria-label="Pagination">
          {paging.offset > 0 && (
            <Link href={buildUrl(MAIL_URL, { offset: Math.max(0, paging.offset - paging.page_size) || undefined })}>Previous</Link>
          )}
          {paging.more && <Link href={buildUrl(MAIL_URL, { offset: paging.offset + paging.page_size })}>Next</Link>}
        </nav>
      )}
    </>
  );
}
