import type { ReactNode } from "react";
import { useCan } from "../hooks/useShared";

export interface CanProps {
  permission: string;
  children: ReactNode;
  fallback?: ReactNode;
}

/**
 * Renders `children` only when the current user is an admin or holds `permission`.
 * This only hides UI; the server enforces access on every request.
 */
export function Can({ permission, children, fallback = null }: CanProps) {
  const can = useCan();
  return <>{can(permission) ? children : fallback}</>;
}
