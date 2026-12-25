/**
 * An earlier version put in the place of the present one, as one step of the history: undoing it
 * gives the present work back, to the byte.
 */
import type { Command, PageDesign, PartDesign } from "../../types/design";
import { areaCommands } from "../clipboard/looks";
import { partOf, type DesignDocument } from "../store/document";

export function restoreCommand(now: DesignDocument, version: DesignDocument): Command | null {
  const design = Object.create(null) as Record<string, PartDesign>;
  for (const [id, entry] of version.entries) {
    design[id] = entry;
  }
  const settings: Command[] = [];
  if (!now.follows) {
    const values = Object.fromEntries((["frame", "hide_title", "reading_bar", "to_top", "snaps", "dots"] as const satisfies readonly (keyof PageDesign)[]).flatMap((name) => (now.page?.[name] === version.page?.[name] ? [] : [[name, version.page?.[name] ?? null]])));
    if (Object.keys(values).length > 0) {
      settings.push({ do: "set_page", values });
    }
    if (now.off !== version.off) {
      settings.push({ do: "set_off", off: version.off });
    }
    settings.push(...areaCommands(now, null, "self", version.page?.styles));
  }
  const commands: Command[] = [
    ...(now.top.length === 0 ? [] : [{ do: "remove" as const, ids: [...now.top] }]),
    ...(version.top.length === 0 ? [] : [{ do: "insert" as const, place: { parent: null, slot: 0, index: 0 }, parts: version.top.map((id) => partOf(version.nodes, id)), design }]),
    ...settings,
  ];
  return commands.length === 0 ? null : { do: "together", name: "restore", commands };
}
