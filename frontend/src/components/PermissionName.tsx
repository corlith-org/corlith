import { useT } from "../hooks/useMessages";
import type { PermissionName as Named } from "../types/contract";

export interface PermissionNameProps {
  permission: Named;
}

/**
 * How every page names a permission (seventeenth review H6): its title in the viewer's
 * language, its key, and — when a catalogue or an override retitled it — the title it was
 * declared with, so new wording never stands alone.
 */
export function PermissionName({ permission }: PermissionNameProps) {
  const t = useT();
  return (
    <span className="permission-name">
      <span className="permission-name__title">{permission.title}</span>{" "}
      <code className="permission-name__key">{permission.id}</code>
      {permission.declared_title !== permission.title && (
        <span className="permission-name__declared">
          {t("admin-people-permission-declared", { title: permission.declared_title })}
        </span>
      )}
    </span>
  );
}
