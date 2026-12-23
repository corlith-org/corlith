import type { Page } from "@inertiajs/core";
import { useEffect, useState, type ComponentType } from "react";
import type { UiDocumentViewProps } from "./UiDocumentView";

let view: ComponentType<UiDocumentViewProps> | undefined;

/** Load what draws plugins' documents: only pages that show one do. */
export async function loadDocumentView(): Promise<void> {
  view ??= (await import("./UiDocumentView")).UiDocumentView;
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const hasDocument = (piece: unknown): boolean => isRecord(piece) && piece.document !== undefined;
const inZones = (zones: unknown): boolean => isRecord(zones) && Object.values(zones).some((pieces) => Array.isArray(pieces) && pieces.some(hasDocument));

/** Whether `page` shows a plugin's document: as itself, in a zone or inside its content. */
export function showsDocument(page: Pick<Page, "component" | "props">): boolean {
  if (page.component === "Site/Plugin" || page.component === "Admin/Plugins/Page") {
    return true;
  }
  const { layout, theme } = page.props as Record<string, unknown>;
  return (
    (isRecord(layout) && (inZones(layout.zones) || (isRecord(layout.parts) && Object.values(layout.parts).some(hasDocument)))) ||
    (isRecord(theme) && inZones(theme.pieces))
  );
}

/** A plugin's document. The code was loaded with the page; if it was not, it is fetched now. */
export function PluginDocument(props: UiDocumentViewProps) {
  const [View, setView] = useState<ComponentType<UiDocumentViewProps> | undefined>(() => view);
  useEffect(() => {
    if (View === undefined) {
      void loadDocumentView().then(() => {
        setView(() => view);
      });
    }
  }, [View]);
  return View === undefined ? null : <View {...props} />;
}
