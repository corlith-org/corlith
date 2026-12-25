import type { ComponentType, ReactNode } from "react";
import { AdminLayout } from "./AdminLayout";
import { AuthLayout } from "./AuthLayout";
import { DesignLayout } from "./DesignLayout";
import { SetupLayout } from "./SetupLayout";
import { SiteLayout } from "./SiteLayout";

export type Layout = ComponentType<{ children: ReactNode }>;

/** The persistent layout for a page component name (`Admin/Content/Index` → admin shell). */
export function layoutFor(component: string): Layout {
  // The designer takes the whole window: no menu of the admin beside it.
  if (component === "Admin/Design/Edit") {
    return DesignLayout;
  }
  if (component.startsWith("Admin/")) {
    return AdminLayout;
  }
  if (component.startsWith("Auth/")) {
    return AuthLayout;
  }
  if (component.startsWith("Setup/")) {
    return SetupLayout;
  }
  return SiteLayout;
}
