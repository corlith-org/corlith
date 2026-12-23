/**
 * How a plugin's form is drawn (`FormLook` of the SDK, `sdk/corlith-plugin-sdk/src/look.rs`): the
 * names there are, the one a form has when nothing is said first. A test there holds this list to
 * the SDK's.
 */
export const LOOK_PARTS = {
  colours: ["page", "surface", "accent", "reversed"],
  boxes: ["outlined", "filled", "underlined"],
  corners: ["theme", "square", "rounded", "round"],
  spacing: ["normal", "tight", "loose"],
  labels: ["above", "beside"],
  controls: ["medium", "small", "large"],
  button: ["filled", "outlined"],
  button_place: ["start", "centre", "end", "whole"],
  frame: ["none", "line"],
} as const;

export type LookPart = keyof typeof LOOK_PARTS;
export type Look = Partial<Record<LookPart, string>>;

/** `FormLook::modern` and `FormLook::classic`. */
export const MODERN = "boxes=filled;corners=rounded;spacing=loose;controls=large";
export const CLASSIC = "corners=square;spacing=tight;controls=small;frame=line";

const PARTS = Object.keys(LOOK_PARTS) as LookPart[];
const known = (part: LookPart, choice: unknown): choice is string => typeof choice === "string" && (LOOK_PARTS[part] as readonly string[]).includes(choice);

/** A look as one line of text, naming only what differs from the theme's own (`FormLook::code`). */
export const lookCode = (look: Look): string =>
  PARTS.filter((part) => known(part, look[part]) && look[part] !== LOOK_PARTS[part][0])
    .map((part) => `${part}=${look[part] ?? ""}`)
    .join(";");

/** The look `code` names, or `null` when it names anything else (`FormLook::from_code`). */
export function readLook(code: string): Look | null {
  const look: Look = {};
  for (const pair of code.split(";").map((each) => each.trim())) {
    if (pair === "") {
      continue;
    }
    const at = pair.indexOf("=");
    const part = PARTS.find((each) => each === pair.slice(0, at).trim());
    const choice = pair.slice(at + 1).trim();
    if (at < 0 || part === undefined || look[part] !== undefined || !known(part, choice)) {
      return null;
    }
    look[part] = choice;
  }
  return look;
}

/** The classes of a form with `look`, which comes from a plugin: only names that are known. */
export function lookClasses(look: unknown): string {
  if (typeof look !== "object" || look === null) {
    return "";
  }
  const given = look as Record<string, unknown>;
  const made = PARTS.flatMap((part) => {
    const choice = given[part];
    return known(part, choice) && choice !== LOOK_PARTS[part][0] ? [`ui-look--${part.replace("_", "-")}-${choice}`] : [];
  });
  return made.length === 0 ? "" : ["ui-look", ...made].join(" ");
}
