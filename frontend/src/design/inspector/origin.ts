/**
 * Where the value of a property comes from for one device and state: set right there, on a wider
 * screen, in the plain look, by a shared style, or by nobody (the theme decides). It walks the
 * rules in the order the compiler writes them, last first.
 */
import type { AreaStyles, Device, DeviceName, Look, LookState, SiteStyles } from "../../types/design";
import { lookAt } from "../store/commands";

export interface Target {
  state?: LookState;
  device?: DeviceName;
}

export interface Origin {
  /** `here`: for this device and state, and so to be put back here. `mixed`: not the same for all of several parts. */
  kind: "here" | "elsewhere" | "theme" | "mixed";
  state?: LookState;
  device?: DeviceName;
  /** The title of the shared style that sets it. */
  shared?: string;
  value: unknown;
  /** A property that overrules this one, wherever it is set (`type` sets the font, the size and more). */
  by?: string;
}

/** The devices whose rules hold on `device`, the one that wins first; `undefined` is the wide screen's look, which always holds. */
export function deviceChain(devices: readonly Device[], device: DeviceName | undefined): (DeviceName | undefined)[] {
  const own = devices.find(({ name }) => name === device);
  if (own === undefined) {
    return [undefined];
  }
  const { max, min } = own;
  const wider = max === undefined
    ? devices.filter((one) => one.min !== undefined && min !== undefined && one.min <= min).sort((a, b) => (b.min ?? 0) - (a.min ?? 0))
    : devices.filter((one) => one.max !== undefined && one.max >= max).sort((a, b) => (a.max ?? 0) - (b.max ?? 0));
  return [own.name, ...wider.filter(({ name }) => name !== own.name).map(({ name }) => name), undefined];
}

/** What a state shows beside its own look: pressing a part is also pointing at it. */
export function stateChain(state: LookState | undefined): (LookState | undefined)[] {
  switch (state) {
    case undefined:
      return [undefined];
    case "active":
      return ["active", "hover", undefined];
    case "focus":
      return ["focus", "hover", undefined];
    default:
      return [state, undefined];
  }
}

/** Written later in the same rule, these take the place of the others. `type` is written first: only one from a nearer rule wins. */
const COVERS: Record<string, { by: string; always: boolean }> = {
  font: { by: "type", always: false },
  font_size: { by: "type", always: false },
  font_weight: { by: "type", always: false },
  font_style: { by: "type", always: false },
  line_height: { by: "type", always: false },
  text_colour: { by: "text_fill", always: true },
  background: { by: "text_fill", always: true },
};

/** A shared style with what it is called. */
export type SharedStyle = SiteStyles["shared"][number];

/** Where several parts have a value from: the one place, or `mixed` when it or the value differs. */
export function sharedOrigin(origins: readonly Origin[]): Origin {
  const [first = { kind: "theme" as const, value: undefined }, ...rest] = origins;
  const same = JSON.stringify(first);
  return rest.every((one) => JSON.stringify(one) === same) ? first : { kind: "mixed", value: undefined };
}

export function originOf(property: string, styles: AreaStyles | undefined, target: Target, devices: readonly Device[], shared: readonly SharedStyle[] = []): Origin {
  const name = property as keyof Look;
  const cover = Object.hasOwn(COVERS, property) ? COVERS[property] : undefined;
  // The part's own sheet comes after the site's, and of shared styles the later of the list wins;
  // but a state's selector is stronger than a plain one, whichever sheet it is in.
  const sources: { styles: AreaStyles | undefined; title?: string }[] = [{ styles }, ...shared.toReversed().map((one) => ({ styles: one.styles, title: one.title }))];
  const chain = deviceChain(devices, target.device);
  for (const state of stateChain(target.state)) {
    for (const source of sources) {
      for (const device of chain) {
        const look = lookAt(source.styles, { state, device });
        const covered = cover !== undefined && look?.[cover.by as keyof Look] !== undefined;
        const value = look?.[name];
        if (value === undefined && !covered) {
          continue;
        }
        const here = source.title === undefined && state === target.state && device === target.device && value !== undefined;
        return {
          kind: here ? "here" : "elsewhere",
          ...(state === undefined ? {} : { state }),
          ...(device === undefined ? {} : { device }),
          ...(source.title === undefined ? {} : { shared: source.title }),
          value,
          ...(covered && (value === undefined || cover.always) ? { by: cover.by } : {}),
        };
      }
    }
  }
  return { kind: "theme", value: undefined };
}
