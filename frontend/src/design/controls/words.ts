/**
 * What properties, choices and the values inside values are called: plain words, from the
 * catalogue by their name in the table. These are the only ids made from names: the table grows,
 * and a list here would have to grow with it. `controls.test.tsx` checks that each is there, as
 * `i18n.test.ts` does for the ids that are written out. What has no words yet is shown by its name, and
 * `controls.test.tsx` lists it.
 */
import type { Translate } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";

const STATE_NAMES: Readonly<Record<string, string>> = {
  plain: messageId("admin-design-state-plain"),
  hover: messageId("admin-design-state-hover"),
  focus: messageId("admin-design-state-focus"),
  active: messageId("admin-design-state-active"),
  selected: messageId("admin-design-state-selected"),
};

const dashed = (name: string) => name.replaceAll("_", "-");
/** The first of `ids` the catalogue has. */
function firstOf(t: Translate, ids: readonly string[]): string | null {
  for (const id of ids) {
    const text = t(id);
    if (text !== id) {
      return text;
    }
  }
  return null;
}
const plain = (name: string) => {
  const words = name.replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
};

/** The words there are for what the table, the icons and the site's names call something. */
export const hasWords = {
  unit: (t: Translate, unit: string) => firstOf(t, unitIds(unit)) !== null,
  size: (t: Translate, scale: string, name: string) => firstOf(t, sizeIds(scale, name)) !== null,
  device: (t: Translate, name: string) => firstOf(t, deviceIds(name)) !== null,
  icon: (t: Translate, name: string) => firstOf(t, iconIds(name)) !== null,
  property: (t: Translate, name: string) => firstOf(t, propertyIds(name)) !== null,
  choice: (t: Translate, property: string, name: string) => firstOf(t, choiceIds(property, name)) !== null,
  field: (t: Translate, property: string, name: string) => firstOf(t, fieldIds(property, name)) !== null,
  area: (t: Translate, name: string) => firstOf(t, areaIds(name)) !== null,
  group: (t: Translate, name: string) => firstOf(t, groupIds(name)) !== null,
};

const propertyIds = (name: string) => [`admin-design-prop-${dashed(name)}`];
const choiceIds = (property: string, name: string) => [`admin-design-choice-${dashed(property)}-${dashed(name)}`, `admin-design-choice-${dashed(name)}`];
const fieldIds = (property: string, name: string) => [`admin-design-field-${dashed(property)}-${dashed(name)}`, `admin-design-field-${dashed(name)}`];
const areaIds = (name: string) => [`admin-design-area-${dashed(name)}`];
const groupIds = (name: string) => [`admin-design-settings-${dashed(name)}`];

const unitIds = (unit: string) => [`admin-design-unit-${unit === "%" ? "percent" : unit}`];
const sizeIds = (scale: string, name: string) => [`admin-design-size-${scale}-${dashed(name)}`, `admin-design-size-${dashed(name)}`];
const deviceIds = (name: string) => [`admin-design-device-${dashed(name)}`];
const iconIds = (name: string) => [`admin-design-icon-${name}`];

/** An icon of the core's set. */
export const iconName = (t: Translate, name: string) => firstOf(t, iconIds(name)) ?? plain(name.replaceAll("-", " "));
export const propertyName = (t: Translate, name: string) => firstOf(t, propertyIds(name)) ?? plain(name);
/** One of the words a property takes. */
export const choiceName = (t: Translate, property: string, name: string) => firstOf(t, choiceIds(property, name)) ?? plain(name);
/** A value inside a value (`blur` of a shadow), or one form of it (`linear`). */
export const fieldName = (t: Translate, property: string, name: string) => firstOf(t, fieldIds(property, name)) ?? plain(name);
export const areaName = (t: Translate, name: string) => firstOf(t, areaIds(name)) ?? plain(name);
export const groupName = (t: Translate, name: string) => firstOf(t, groupIds(name)) ?? plain(name);
export const unitName = (t: Translate, unit: string) => firstOf(t, unitIds(unit)) ?? unit;
/** A named size, corner, shadow or type style of the table. */
export const sizeName = (t: Translate, scale: string, name: string) => firstOf(t, sizeIds(scale, name)) ?? plain(name);
/** A screen size: the site's own are called by their name. */
export const deviceName = (t: Translate, name: string | undefined) => firstOf(t, deviceIds(name ?? "wide")) ?? plain(name ?? "wide");
export const stateName = (t: Translate, state: string | undefined) => t(STATE_NAMES[state ?? "plain"] ?? plain(state ?? ""));
