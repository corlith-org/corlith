import { Link, router } from "@inertiajs/react";
import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge, Time } from "../../../components/display";
import { Field } from "../../../components/Field";
import { TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { Pagination } from "../../../components/Pagination";
import { useT } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { peopleUrl, resendVerificationUrl, rolesUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { PeopleIndexProps, UserSummary } from "../../../types/contract";

export default function PeopleIndex({ users, filters, registration_open }: PeopleIndexProps) {
  const t = useT();
  const { auth } = useShared();
  const [q, setQ] = useState(filters.q);
  const path = peopleUrl();
  const onSearch = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    router.get(buildUrl(path, { q }), {}, { preserveState: true });
  };
  return (
    <>
      <PageHeader
        title={t("admin-people-title")}
        actions={
          <>
            <ButtonLink href={rolesUrl()}>{t("admin-people-roles")}</ButtonLink>
            <ButtonLink href={peopleUrl("permissions")}>{t("admin-people-permissions")}</ButtonLink>
            <ButtonLink variant="primary" href={peopleUrl("new")}>
              {t("admin-people-add")}
            </ButtonLink>
          </>
        }
      />
      <form className="filters" role="search" aria-label={t("admin-people-search")} onSubmit={onSearch}>
        <Field id="people-q" label={t("admin-people-username-or-email")}>
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">{t("common-search")}</Button>
          {filters.q !== "" && (
            <Link href={path} className="btn btn--ghost">
              {t("admin-people-reset")}
            </Link>
          )}
        </div>
      </form>
      <DataTable<UserSummary>
        caption={t("admin-people-users")}
        rows={users.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? t("admin-people-empty") : t("admin-people-no-match")}
        columns={[
          {
            key: "username",
            header: t("admin-people-username"),
            rowHeader: true,
            render: (row) => <Link href={peopleUrl(row.id, "edit")}>{row.username}</Link>,
          },
          { key: "email", header: t("admin-people-email"), render: (row) => row.email },
          {
            key: "status",
            header: t("common-status"),
            render: (row) =>
              row.status === "active" ? (
                <Badge tone="success">{t("admin-people-status-active")}</Badge>
              ) : row.status === "pending" ? (
                <>
                  <Badge tone="warning">{t("admin-people-status-pending")}</Badge> <small>{t("admin-people-pending-note")}</small>
                </>
              ) : (
                <Badge tone="danger">{t("admin-people-status-blocked")}</Badge>
              ),
          },
          { key: "roles", header: t("admin-people-roles"), render: (row) => row.roles.join(", ") || "—" },
          {
            key: "card",
            header: t("admin-people-card"),
            render: (row) =>
              typeof row.card === "string" ? (
                <a href={row.card} aria-label={t("admin-people-card-label", { username: row.username })}>
                  {t("admin-people-card-open")}
                </a>
              ) : (
                "—"
              ),
          },
          {
            key: "last_login",
            header: t("admin-people-last-login"),
            render: (row) => (row.last_login_at === null ? t("admin-people-never") : <Time value={row.last_login_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.id === auth.user?.id ? null : (
                <>
                  {row.status === "pending" && registration_open && (
                    <Button
                      aria-label={t("admin-people-resend-label", { email: row.email })}
                      onClick={() => {
                        router.post(resendVerificationUrl(row.id), {}, { preserveScroll: true });
                      }}
                    >
                      {t("admin-people-resend")}
                    </Button>
                  )}
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-people-delete-label", { username: row.username })}
                  title={t("admin-people-delete-title", { username: row.username })}
                  message={t("admin-people-delete-message")}
                  onConfirm={() => {
                    router.delete(peopleUrl(row.id), { preserveScroll: true });
                  }}
                />
                </>
              ),
          },
        ]}
      />
      <Pagination total={users.total} limit={users.limit} offset={users.offset} path={path} query={filters} />
    </>
  );
}
