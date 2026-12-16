import { useState, type SubmitEvent } from "react";
import { Button, ButtonLink } from "../../../components/Button";
import { ConfirmDialog } from "../../../components/Dialog";
import { Badge } from "../../../components/display";
import { FieldErrors } from "../../../components/Field";
import { Checkbox } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { peopleUrl, rolesUrl } from "../../../lib/routes";
import type { PermissionInfo, PermissionsPayload, PermissionsProps } from "../../../types/contract";

function byProvider(permissions: readonly PermissionInfo[]): [string, PermissionInfo[]][] {
  const groups = new Map<string, PermissionInfo[]>();
  for (const permission of permissions) {
    groups.set(permission.provider, [...(groups.get(permission.provider) ?? []), permission]);
  }
  return [...groups.entries()];
}

/** Each distinct reason a cell is unavailable, with the id of the note that explains it. */
function reasonNotes(permissions: readonly PermissionInfo[]): Map<string, string> {
  const notes = new Map<string, string>();
  for (const permission of permissions) {
    for (const reason of Object.values(permission.unavailable)) {
      if (!notes.has(reason)) {
        notes.set(reason, `unavailable-note-${String(notes.size)}`);
      }
    }
  }
  return notes;
}

export default function Permissions({ roles, permissions, grants, confirm_restricted_roles }: PermissionsProps) {
  const t = useT();
  const form = useAppForm<PermissionsPayload>({ grants });
  const [pending, setPending] = useState<string[]>([]);
  const notes = reasonNotes(permissions);
  const granted = (role: string, permission: string) => form.data.grants[role]?.includes(permission) ?? false;
  const toggle = (role: string, permission: string, checked: boolean) => {
    form.update((data) => {
      const current = data.grants[role] ?? [];
      const next = checked ? [...current, permission] : current.filter((id) => id !== permission);
      return { grants: { ...data.grants, [role]: next } };
    });
  };
  const roleLabel = (name: string) => roles.find((role) => role.name === name)?.label ?? name;
  /** Restricted permissions newly granted to a role that needs confirmation. */
  const needingConfirmation = (): string[] =>
    confirm_restricted_roles.flatMap((role) =>
      permissions
        .filter(
          (permission) =>
            permission.restricted && granted(role, permission.id) && !(grants[role] ?? []).includes(permission.id),
        )
        .map((permission) => t("admin-people-grant-label", { role: roleLabel(role), permission: permission.title })),
    );
  const send = (confirmRestricted: boolean) => {
    form.transform((data): PermissionsPayload => ({ grants: data.grants, confirm_restricted: confirmRestricted }));
    form.submit("put", peopleUrl("permissions"));
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const risky = needingConfirmation();
    if (risky.length > 0) {
      setPending(risky);
      return;
    }
    send(false);
  };
  return (
    <>
      <PageHeader
        title={t("admin-people-permissions")}
        description={t("admin-people-permissions-description")}
        actions={<ButtonLink href={rolesUrl()}>{t("admin-people-roles")}</ButtonLink>}
      />
      {notes.size > 0 && (
        <ul className="matrix__notes">
          {[...notes.entries()].map(([reason, id]) => (
            <li key={id} id={id}>
              {reason}
            </li>
          ))}
        </ul>
      )}
      <form className="form form--wide" onSubmit={onSubmit}>
        <FieldErrors id={undefined} errors={form.error("grants")} />
        <FieldErrors id={undefined} errors={form.error("confirm_restricted")} />
        {roles.map((role) => (
          <FieldErrors key={role.name} id={undefined} errors={form.error(`grants.${role.name}`)} />
        ))}
        <div className="table-wrap">
          <table className="table matrix">
            <caption className="visually-hidden">{t("admin-people-permissions-by-role")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("admin-people-permission")}</th>
                {roles.map((role) => (
                  <th key={role.name} scope="col">
                    {role.label}
                  </th>
                ))}
              </tr>
            </thead>
            {byProvider(permissions).map(([provider, group]) => (
              <tbody key={provider}>
                <tr className="matrix__group">
                  <th scope="rowgroup" colSpan={roles.length + 1}>
                    {provider}
                  </th>
                </tr>
                {group.map((permission) => (
                  <tr key={permission.id} className={permission.restricted ? "matrix__restricted" : undefined}>
                    <th scope="row">
                      <span className="matrix__title">{permission.title}</span>
                      {permission.restricted && <Badge tone="warning">{t("admin-people-restricted")}</Badge>}
                      <code className="matrix__key">{permission.id}</code>
                      {permission.declared_title !== permission.title && (
                        <span className="matrix__declared">
                          {t("admin-people-permission-declared", { title: permission.declared_title })}
                        </span>
                      )}
                      {permission.description && <span className="matrix__description">{permission.description}</span>}
                    </th>
                    {roles.map((role) => {
                      const reason = permission.unavailable[role.name];
                      return (
                        <td key={role.name} className="matrix__cell">
                          <Checkbox
                            aria-label={t("admin-people-grant-label", { role: role.label, permission: permission.title })}
                            aria-describedby={reason === undefined ? undefined : notes.get(reason)}
                            title={reason}
                            checked={role.is_admin || (reason === undefined && granted(role.name, permission.id))}
                            disabled={role.is_admin || reason !== undefined}
                            onCheckedChange={(checked) => {
                              toggle(role.name, permission.id, checked);
                            }}
                          />
                        </td>
                      );
                    })}
                  </tr>
                ))}
              </tbody>
            ))}
          </table>
        </div>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-people-save-permissions")}
          </Button>
        </div>
      </form>
      <ConfirmDialog
        open={pending.length > 0}
        title={t("admin-people-restricted-title")}
        tone="danger"
        confirmLabel={t("admin-people-restricted-confirm")}
        message={t("admin-people-restricted-message", { list: pending.join("; ") })}
        onCancel={() => {
          setPending([]);
        }}
        onConfirm={() => {
          setPending([]);
          send(true);
        }}
      />
    </>
  );
}
