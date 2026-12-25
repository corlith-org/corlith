import type { Page } from "@inertiajs/core";
import { useEffect, useState, type ComponentType } from "react";
import type { PluginPieceContent } from "../types/contract";
import type { UiDocumentViewProps } from "./UiDocumentView";

let view: ComponentType<UiDocumentViewProps> | undefined;

/** Load what draws plugins' documents, and what those in `props` have in them: only pages that show one do. */
export async function loadDocumentView(props?: unknown): Promise<void> {
  const { UiDocumentView, prepareDocuments } = await import("./UiDocumentView");
  view ??= UiDocumentView;
  await prepareDocuments(JSON.stringify(props ?? 0));
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const hasDocument = (piece: unknown): boolean => isRecord(piece) && piece.document !== undefined;
type Test = (piece: unknown) => boolean;
const inZones = (zones: unknown, test: Test): boolean => isRecord(zones) && Object.values(zones).some((pieces) => Array.isArray(pieces) && pieces.some(test));

function hasPiece({ props }: Pick<Page, "props">, test: Test): boolean {
  const { layout, theme } = props as Record<string, unknown>;
  return (
    (isRecord(layout) && (inZones(layout.zones, test) || (isRecord(layout.parts) && Object.values(layout.parts).some(test)))) ||
    (isRecord(theme) && inZones(theme.pieces, test))
  );
}

/** Whether a plugin is told what visitors do with a piece on `page`. */
export const countsPieces = (page: Pick<Page, "props">): boolean => hasPiece(page, (piece) => isRecord(piece) && isRecord(piece.counted)) || inDesign(page);

/** The same of a piece on a designed page, which is one of its parts. */
function inDesign({ props }: Pick<Page, "props">): boolean {
  const { display } = props as Record<string, unknown>;
  // Quotes in anybody's words are escaped: only a key is written like this.
  return isRecord(display) && JSON.stringify(display).includes('"counted":{');
}

/** Marks what shows a piece for the script that counts (`lib/measure.ts`). */
export const countedAs = ({ plugin, counted }: PluginPieceContent): string | undefined =>
  counted === undefined ? undefined : [plugin, counted.piece, counted.placement].join(" ");

/** Whether `page` shows a plugin's document: as itself, in a zone or inside its content. */
export function showsDocument(page: Pick<Page, "component" | "props">): boolean {
  if (page.component === "Site/Plugin" || page.component === "Admin/Plugins/Page") {
    return true;
  }
  return hasPiece(page, hasDocument);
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
