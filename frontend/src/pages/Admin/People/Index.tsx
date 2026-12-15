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
import { useShared } from "../../../hooks/useShared";
import { peopleUrl, resendVerificationUrl, rolesUrl } from "../../../lib/routes";
import { buildUrl } from "../../../lib/url";
import type { PeopleIndexProps, UserSummary } from "../../../types/contract";

export default function PeopleIndex({ users, filters, registration_open }: PeopleIndexProps) {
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
        title="People"
        actions={
          <>
            <ButtonLink href={rolesUrl()}>Roles</ButtonLink>
            <ButtonLink href={peopleUrl("permissions")}>Permissions</ButtonLink>
            <ButtonLink variant="primary" href={peopleUrl("new")}>
              Add user
            </ButtonLink>
          </>
        }
      />
      <form className="filters" role="search" aria-label="Search people" onSubmit={onSearch}>
        <Field id="people-q" label="Username or email">
          {(control) => <TextInput {...control} type="search" value={q} onValueChange={setQ} />}
        </Field>
        <div className="filters__actions">
          <Button type="submit">Search</Button>
          {filters.q !== "" && (
            <Link href={path} className="btn btn--ghost">
              Reset
            </Link>
          )}
        </div>
      </form>
      <DataTable<UserSummary>
        caption="Users"
        rows={users.items}
        rowKey={(row) => row.id}
        empty={filters.q === "" ? "No users yet." : "No users match this search."}
        columns={[
          {
            key: "username",
            header: "Username",
            rowHeader: true,
            render: (row) => <Link href={peopleUrl(row.id, "edit")}>{row.username}</Link>,
          },
          { key: "email", header: "Email", render: (row) => row.email },
          {
            key: "status",
            header: "Status",
            render: (row) =>
              row.status === "active" ? (
                <Badge tone="success">Active</Badge>
              ) : row.status === "pending" ? (
                <>
                  <Badge tone="warning">Pending</Badge> <small>waiting for the address to be confirmed</small>
                </>
              ) : (
                <Badge tone="danger">Blocked</Badge>
              ),
          },
          { key: "roles", header: "Roles", render: (row) => row.roles.join(", ") || "—" },
          {
            key: "last_login",
            header: "Last login",
            render: (row) => (row.last_login_at === null ? "Never" : <Time value={row.last_login_at} />),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.id === auth.user?.id ? null : (
                <>
                  {row.status === "pending" && registration_open && (
                    <Button
                      aria-label={`Send ${row.email} a new verification link`}
                      onClick={() => {
                        router.post(resendVerificationUrl(row.id), {}, { preserveScroll: true });
                      }}
                    >
                      Resend link
                    </Button>
                  )}
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete ${row.username}`}
                  title={`Delete the account “${row.username}”?`}
                  message="The account is deleted permanently. Content they created is kept."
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
