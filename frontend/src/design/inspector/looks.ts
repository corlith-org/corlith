/** Commands about a whole look, made of the seven there are. */
import type { AreaStyles, Command, Look, LookState, StyleTarget } from "../../types/design";
import { lookAt, stylesOf } from "../store/commands";
import type { DesignDocument } from "../store/document";

const STATES: readonly (LookState | undefined)[] = [undefined, "hover", "focus", "active", "selected"];

/** Each place where `styles` sets something, with what takes it all away. */
function emptied(part: string, area: string, styles: AreaStyles): Command[] {
  return STATES.flatMap((state) => {
    const at = (state === undefined ? styles.at : styles[state]?.at) ?? {};
    return [undefined, ...Object.keys(at)].flatMap((device): Command[] => {
      const look: Look = lookAt(styles, { state, device }) ?? {};
      const names = Object.keys(look);
      const target: StyleTarget = { part, area, ...(state === undefined ? {} : { state }), ...(device === undefined ? {} : { device }) };
      return names.length === 0 ? [] : [{ do: "set_style", target, values: Object.fromEntries(names.map((name) => [name, null])) }];
    });
  });
}

/** Take away the look of `areas` of a part (all of them unless named). */
export function clearLook(doc: DesignDocument, part: string, areas?: readonly string[]): Command[] {
  const all = areas ?? Object.keys(doc.entries.get(part)?.styles ?? {});
  return all.flatMap((area) => emptied(part, area, stylesOf(doc, part, area) ?? {}));
}
