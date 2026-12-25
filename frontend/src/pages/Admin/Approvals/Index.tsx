import { Link, router } from "@inertiajs/react";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Notice, Time } from "../../../components/display";
import { CheckboxField } from "../../../components/Field";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { APPROVALS_DISABLE_URL, APPROVALS_ENABLE_URL, APPROVALS_NOTICES_URL, APPROVALS_URL, approvalUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { ApprovalRow, ApprovalsIndexProps } from "../../../types/contract";
import { Asker } from "./Asker";
import { STATE_LABEL, STATE_TONE } from "./states";

/** What API tokens ask a person for, and whether they may ask. */
export default function ApprovalsIndex({ requests, all, enabled, can_enable, tools, mail_me }: ApprovalsIndexProps) {
  const t = useT();
  const post = (url: string) => () => {
    router.post(url, {}, { preserveScroll: true });
  };
  let action;
  if (enabled) {
    action = (
      <ConfirmAction
        label={t("admin-approvals-disable")}
        title={t("admin-approvals-disable-title")}
        message={t("admin-approvals-disable-message")}
        onConfirm={post(APPROVALS_DISABLE_URL)}
      />
    );
  } else if (can_enable) {
    action = (
      <ConfirmAction
        label={t("admin-approvals-enable")}
        title={t("admin-approvals-enable-title")}
        message={t("admin-approvals-enable-message")}
        variant="primary"
        onConfirm={post(APPROVALS_ENABLE_URL)}
      />
    );
  }
  return (
    <>
      <PageHeader title={t("admin-approvals-title")} description={t("admin-approvals-description")} actions={action} />
      {!enabled && (
        <Notice level="info" title={t("admin-approvals-off-title")}>
          <p>{t("admin-approvals-off-message")}</p>
        </Notice>
      )}
      <DataTable<ApprovalRow>
        caption={t("admin-approvals-list")}
        rows={requests}
        rowKey={(row) => row.id}
        empty={t(all ? "admin-approvals-none-kept" : "admin-approvals-none")}
        columns={[
          {
            key: "tool",
            header: t("admin-approvals-tool"),
            rowHeader: true,
            render: (row) => (
              <Link href={approvalUrl(row.id)}>
                <code>{row.tool}</code>
              </Link>
            ),
          },
          { key: "asker", header: t("admin-approvals-asker"), render: (row) => <Asker request={row} /> },
          {
            key: "state",
            header: t("admin-approvals-state"),
            render: (row) => <Badge tone={STATE_TONE[row.state]}>{t(STATE_LABEL[row.state])}</Badge>,
          },
          { key: "asked", header: t("admin-approvals-asked"), render: (row) => <Time value={row.created_at} /> },
          { key: "ends", header: t("admin-approvals-ends"), render: (row) => <Time value={row.ended_at ?? row.expires_at} /> },
        ]}
      />
      <p>
        <Link href={all ? APPROVALS_URL : buildUrl(APPROVALS_URL, { all: "1" })}>
          {t(all ? "admin-approvals-show-waiting" : "admin-approvals-show-all")}
        </Link>
      </p>
      <CheckboxField
        id="approval-mail"
        label={t("admin-approvals-mail")}
        description={t("admin-approvals-mail-description")}
        checked={mail_me}
        onCheckedChange={(wanted) => {
          router.put(APPROVALS_NOTICES_URL, { wanted }, { preserveScroll: true });
        }}
      />
      <h2>{t("admin-approvals-tools")}</h2>
      <ul>
        {tools.map((tool) => (
          <li key={tool}>
            <code>{tool}</code>
          </li>
        ))}
      </ul>
    </>
  );
}
