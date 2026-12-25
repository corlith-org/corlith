/** The width of a part as a share of what it is in: what its edge, the keys and the field set. */
import type { Command, DeviceName } from "../../types/design";
import { lookAt, stylesOf } from "../store/commands";
import type { DesignDocument } from "../store/document";

export const LEAST_WIDTH = 5;
export const MOST_WIDTH = 100;

/** The width set for the device, in whole per cent; `null` when none is, or it is not a share. */
export function shareSet(doc: DesignDocument, id: string, device: DeviceName | undefined): number | null {
  const width = lookAt(stylesOf(doc, id, "self"), { device })?.width;
  return width !== undefined && "length" in width && width.unit === "%" ? Math.round(width.length / 1000) : null;
}

export function widthCommand(id: string, device: DeviceName | undefined, share: number | null): Command {
  const length = share === null ? null : Math.min(MOST_WIDTH, Math.max(LEAST_WIDTH, Math.round(share))) * 1000;
  return {
    do: "set_style",
    target: { part: id, area: "self", ...(device === undefined ? {} : { device }) },
    values: { width: length === null ? null : { length, unit: "%" } },
  };
}
