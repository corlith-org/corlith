import { Link, router } from "@inertiajs/react";
import { ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { peopleUrl, rolesUrl } from "../../../lib/routes";
import type { RoleRow, RolesIndexProps } from "../../../types/contract";

export default function Roles({ roles }: RolesIndexProps) {
  return (
    <>
      <PageHeader
        title="Roles"
        description="Roles group permissions. Assign them to people; grant them permissions on the permissions page. Built-in roles cannot be deleted."
        actions={
          <>
            <ButtonLink href={peopleUrl("permissions")}>Permissions</ButtonLink>
            <ButtonLink variant="primary" href={rolesUrl("new")}>
              Add role
            </ButtonLink>
          </>
        }
      />
      <DataTable<RoleRow>
        caption="Roles"
        rows={roles}
        rowKey={(row) => row.name}
        empty="No roles."
        columns={[
          {
            key: "label",
            header: "Role",
            rowHeader: true,
            render: (row) => <Link href={rolesUrl(row.name, "edit")}>{row.label}</Link>,
          },
          { key: "name", header: "Machine name", render: (row) => <code>{row.name}</code> },
          { key: "weight", header: "Weight", render: (row) => row.weight },
          {
            key: "kind",
            header: "Kind",
            render: (row) => (
              <>
                {row.is_admin && <Badge tone="warning">Administrator</Badge>} {row.locked && <Badge>Built in</Badge>}
              </>
            ),
          },
          {
            key: "two_step",
            header: "Two-step sign-in",
            render: (row) => (row.two_step_required ? <Badge tone="info">Required</Badge> : <span className="visually-hidden">Not required</span>),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">Actions</span>,
            className: "table__actions",
            render: (row) =>
              row.locked ? null : (
                <ConfirmAction
                  label="Delete"
                  ariaLabel={`Delete role ${row.label}`}
                  title={`Delete the role “${row.label}”?`}
                  message="People lose the role and the permissions it gave them. This cannot be undone."
                  onConfirm={() => {
                    router.delete(rolesUrl(row.name), { preserveScroll: true });
                  }}
                />
              ),
          },
        ]}
      />
    </>
  );
}
