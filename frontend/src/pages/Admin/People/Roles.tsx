import { Link, router } from "@inertiajs/react";
import { ButtonLink } from "../../../components/Button";
import { DataTable } from "../../../components/DataTable";
import { ConfirmAction } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { PageHeader } from "../../../components/PageHeader";
import { useT } from "../../../hooks/useMessages";
import { peopleUrl, rolesUrl } from "../../../lib/routes";
import type { RoleRow, RolesIndexProps } from "../../../types/contract";

export default function Roles({ roles }: RolesIndexProps) {
  const t = useT();
  return (
    <>
      <PageHeader
        title={t("admin-people-roles")}
        description={t("admin-people-roles-description")}
        actions={
          <>
            <ButtonLink href={peopleUrl("permissions")}>{t("admin-people-permissions")}</ButtonLink>
            <ButtonLink variant="primary" href={rolesUrl("new")}>
              {t("admin-people-role-add")}
            </ButtonLink>
          </>
        }
      />
      <DataTable<RoleRow>
        caption={t("admin-people-roles")}
        rows={roles}
        rowKey={(row) => row.name}
        empty={t("admin-people-roles-empty")}
        columns={[
          {
            key: "label",
            header: t("admin-people-role"),
            rowHeader: true,
            render: (row) => <Link href={rolesUrl(row.name, "edit")}>{row.label}</Link>,
          },
          { key: "name", header: t("admin-people-machine-name"), render: (row) => <code>{row.name}</code> },
          { key: "weight", header: t("admin-people-weight"), render: (row) => row.weight },
          {
            key: "kind",
            header: t("admin-people-kind"),
            render: (row) => (
              <>
                {row.is_admin && <Badge tone="warning">{t("admin-people-administrator")}</Badge>} {row.locked && <Badge>{t("admin-people-built-in")}</Badge>}
              </>
            ),
          },
          {
            key: "two_step",
            header: t("admin-people-two-step-heading"),
            render: (row) => (row.two_step_required ? <Badge tone="info">{t("common-required")}</Badge> : <span className="visually-hidden">{t("admin-people-not-required")}</span>),
          },
          {
            key: "actions",
            header: <span className="visually-hidden">{t("common-actions")}</span>,
            className: "table__actions",
            render: (row) =>
              row.locked ? null : (
                <ConfirmAction
                  label={t("common-delete")}
                  ariaLabel={t("admin-people-role-delete-label", { label: row.label })}
                  title={t("admin-people-role-delete-title", { label: row.label })}
                  message={t("admin-people-role-delete-message")}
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
