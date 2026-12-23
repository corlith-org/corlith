import { usePage } from "@inertiajs/react";
import type { FlashMessage, SharedProps } from "../types/contract";

/** The shared props every page receives (docs/PAGES.md). */
export function useShared(): SharedProps {
  return usePage().props;
}

/** The zone the site has chosen, on whose clock everybody reads and enters times; none until then. */
export function useZone(): string | undefined {
  return useShared().site.time_zone;
}

const LEVELS = new Set(["success", "info", "warning", "error"]);

function isFlashMessage(value: unknown): value is FlashMessage {
  return (
    typeof value === "object" &&
    value !== null &&
    "level" in value &&
    "message" in value &&
    typeof value.level === "string" &&
    LEVELS.has(value.level) &&
    typeof value.message === "string"
  );
}

/** Flash messages of this page (Inertia's page-level `flash.messages`, shown once). */
export function useFlashMessages(): FlashMessage[] {
  const messages: unknown = usePage().flash.messages;
  return Array.isArray(messages) ? messages.filter(isFlashMessage) : [];
}

/** The current page URL (path and query). */
export function useCurrentUrl(): string {
  return usePage().url;
}

/** A permission check against the shared `auth` prop: admins may do everything. */
export function useCan(): (permission: string) => boolean {
  const { auth } = useShared();
  return (permission) => auth.is_admin || auth.permissions.includes(permission);
}
