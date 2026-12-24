import { router } from "@inertiajs/react";
import { useState } from "react";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import type { ApiTokenRow, ApiTokensProps } from "../types/contract";
import { Button } from "./Button";
import { DataTable } from "./DataTable";
import { ConfirmAction } from "./Dialog";
import { Badge, Notice, Time } from "./display";

const STATE_TONE = { active: "success", expired: "neutral", revoked: "danger" } as const;
const STATE_LABEL = {
  active: messageId("admin-account-state-active"),
  expired: messageId("admin-account-state-expired"),
  revoked: messageId("admin-account-state-revoked"),
} as const;

/** The token just made: shown this once, with a way to copy it. */
export function CreatedToken({ token, record, message }: NonNullable<ApiTokensProps["created"]> & { message: string }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  return (
    <Notice level="success" title={t("admin-account-made-title", { name: record.name })}>
      <p>{message}</p>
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

interface TokenTableProps {
  tokens: ApiTokenRow[];
  caption: string;
  empty: string;
  /** Where a token is revoked, by its id. */
  urlOf: (id: string) => string;
}

/** Tokens by their public prefix, each active one with a way to revoke it. */
export function TokenTable({ tokens, caption, empty, urlOf }: TokenTableProps) {
  const t = useT();
  return (
    <DataTable<ApiTokenRow>
      caption={caption}
      rows={tokens}
      rowKey={(row) => row.id}
      empty={empty}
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
                  router.delete(urlOf(row.id), { preserveScroll: true });
                }}
              />
            ) : null,
        },
      ]}
    />
  );
}
