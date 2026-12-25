/**
 * The settings of a look, whatever has it: an area of a part, the page, a shared style of the
 * site. A few first, the rest in groups; each says where its value comes from and can be put back.
 */
import { useEffect, useId, useRef, useState } from "react";
import { useT, type Translate } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import type { AreaStyles, Device, DesignedKind, Look } from "../../types/design";
import type { Property } from "../compile/compile";
import { Fold, type Folds } from "../controls/Fold";
import { useSurroundings } from "../controls/surroundings";
import { ValueControl } from "../controls/ValueControl";
import { deviceName, groupName, propertyName, stateName } from "../controls/words";
import { drawnOf, type Drawn } from "./drawn";
import { allowedType, firstOf, groupsOf, isSeldom, propertiesFor, refusedChoices, stillType, type Arrangement } from "./groups";
import { legibility, type Legibility } from "./legibility";
import { originOf, sharedOrigin, type Origin, type SharedStyle, type Target } from "./origin";

export type LookValues = { [Name in keyof Look]?: Look[Name] | null };

export interface StyleFieldsProps {
  kind: DesignedKind | "page" | null;
  /** What the area takes: the table's `kinds`. */
  groups: readonly string[];
  styles: AreaStyles | undefined;
  target: Target;
  devices: readonly Device[];
  shared?: readonly SharedStyle[];
  /** Further parts that are set together with this one. */
  others?: readonly { styles: AreaStyles | undefined; shared: readonly SharedStyle[] }[];
  arrangement?: Arrangement;
  /** The element on the canvas that has this look, when there is one. */
  element?: () => Element | null;
  /** Whether a film or a slideshow may be behind it. */
  moves?: boolean;
  /** What of that element has it, when not all of it. */
  pseudo?: string;
  /** Another value when the page changed: what is drawn is asked again. */
  version?: number;
  may: (permission: string) => boolean;
  set: (values: LookValues, gesture?: string) => void;
  done: () => void;
  say: (text: string) => void;
  folds: Folds;
  /** Only these, without groups. */
  only?: readonly string[];
}

/** "Phone", or "Phone, pointed at". */
export function whereName(t: Translate, { state, device }: Target): string {
  return state === undefined ? deviceName(t, device) : t("admin-design-where-state", { device: deviceName(t, device), state: stateName(t, state) });
}

function originText(t: Translate, origin: Origin): string {
  if (origin.kind === "mixed") {
    return t("admin-design-from-mixed");
  }
  if (origin.kind === "theme") {
    return t("admin-design-from-theme");
  }
  const where = whereName(t, origin);
  if (origin.shared !== undefined) {
    return t("admin-design-from-shared", { name: origin.shared, where });
  }
  return origin.kind === "here" ? where : t("admin-design-from", { where });
}

const NO_OTHERS: NonNullable<StyleFieldsProps["others"]> = [];
const NONE: Arrangement = { own: undefined, around: undefined };
/**
 * The canvas is asked once the hand rests: it has to lay the page out to answer. A part that was
 * just selected is asked about at once, or its first slider would start from the wrong place.
 */
const ASK_AFTER = 120;

export function StyleFields({ kind, groups, styles, target, devices, shared = [], others = NO_OTHERS, arrangement = NONE, element, moves = false, pseudo, version = 0, may, set, done, say, folds, only }: StyleFieldsProps) {
  const t = useT();
  const { palette } = useSurroundings();
  const [asked, setAsked] = useState<{ drawn: Drawn; read: Legibility | null }>({ drawn: {}, read: null });
  const properties = propertiesFor(groups, target.state);
  const origins = new Map(properties.map((property) => [property.name, sharedOrigin([{ styles, shared }, ...others].map((one) => originOf(property.name, one.styles, target, devices, one.shared)))]));
  const valueOf = <Name extends keyof Look>(name: Name) => origins.get(name)?.value as Look[Name];
  const ask = () => {
    const found = element?.() ?? null;
    // Words of several parts stand on several backgrounds: each is judged when it is selected alone.
    const words = (groups.includes("text") || groups.includes("letter")) && others.length === 0 ? legibility(found, { text_colour: valueOf("text_colour"), background: valueOf("background"), text_fill: valueOf("text_fill") }, palette, pseudo) : null;
    setAsked({ drawn: drawnOf(found, pseudo), read: words });
  };
  // Kept apart from what the asking waits for: both are new with every drawing of the panel.
  const latest = useRef({ ask, element });
  useEffect(() => {
    latest.current = { ask, element };
  });
  const { state, device } = target;
  const askedOf = useRef<Element | null>(null);
  useEffect(() => {
    const now = latest.current.element?.() ?? null;
    const timer = setTimeout(() => {
      askedOf.current = now;
      latest.current.ask();
    }, askedOf.current === now ? ASK_AFTER : 0);
    return () => {
      clearTimeout(timer);
    };
  }, [styles, state, device, version, palette, groups]);

  const field = (property: Property) => {
    const origin = origins.get(property.name) ?? { kind: "theme" as const, value: undefined };
    const refused = refusedChoices(property, may);
    if (refused.all && origin.value === undefined) {
      return null;
    }
    return (
      <PropertyField
        key={property.name}
        property={property}
        type={property.name === "background" && !(moves && state === undefined && device === undefined && others.length === 0) ? stillType(property.value, origin.value) : allowedType(property, refused.choices, origin.value)}
        origin={origin}
        target={target}
        // A state is not drawn on the canvas: what is drawn there is the plain look.
        drawn={origin.by === undefined && origin.kind !== "mixed" ? asked.drawn[property.name] : undefined}
        locked={refused.all}
        onChange={(value, gesture) => {
          set({ [property.name]: value }, gesture);
        }}
        onDone={done}
        onClear={() => {
          const without = { ...styles };
          set({ [property.name]: null });
          done();
          const next = originOf(property.name, withoutValue(without, property.name, target), target, devices, shared);
          say(t("admin-design-said-put-value-back", { name: propertyName(t, property.name), where: originText(t, next) }));
        }}
      />
    );
  };
  if (only !== undefined) {
    return <div className="design-fields">{only.flatMap((name) => properties.filter((property) => property.name === name)).map(field)}</div>;
  }
  const { read } = asked;
  const names = firstOf(kind, groups, target.state);
  const first = names.flatMap((name) => properties.filter((property) => property.name === name));
  // A grid's columns belong with its layout.
  const withGrid = arrangement.own === "grid" && names.includes("layout") ? [...first.slice(0, 1), ...properties.filter(({ name }) => name === "grid_columns"), ...first.slice(1)] : first;
  const rest = properties.filter((property) => !withGrid.includes(property));
  return (
    <>
      <div className="design-fields">
        {withGrid.map(field)}
      </div>
      <div className="design-folds">
        {groupsOf(rest).map((group) => {
          const inside = rest.filter((property) => property.group === group);
          const count = inside.filter(({ name }) => origins.get(name)?.kind === "here").length;
          // What is set is never hidden behind the second press.
          const seldom = inside.filter(({ name }) => isSeldom(name, arrangement) && origins.get(name)?.value === undefined);
          const usual = inside.filter((property) => !seldom.includes(property));
          return (
            <Fold key={group} name={group} title={groupName(t, group)} note={count === 0 ? undefined : t("admin-design-count-set", { count })} folds={folds}>
              {() => (
                <>
                  <div className="design-fields">{usual.map(field)}</div>
                  {seldom.length > 0 && (
                    <Fold small name={`${group} more`} title={t(usual.length === 0 ? "admin-design-more-only" : "admin-design-more-settings")} folds={folds}>
                      {() => <div className="design-fields">{seldom.map(field)}</div>}
                    </Fold>
                  )}
                </>
              )}
            </Fold>
          );
        })}
      </div>
      {/* It comes and goes by itself, so it is after all the controls and moves none of them; it is kept in sight by its style. */}
      <p role="status" className="design-legible design-legible--kept">
        {read !== null && read.ratio < read.needed ? t("admin-design-hard-to-read", { ratio: read.ratio, needed: read.needed }) : ""}
      </p>
    </>
  );
}

/** `styles` as they are once `name` is taken away for `target`. */
function withoutValue(styles: AreaStyles, name: string, { state, device }: Target): AreaStyles {
  const drop = (look: Look | undefined): Look => Object.fromEntries(Object.entries(look ?? {}).filter(([key]) => key !== name));
  const plain = state === undefined ? undefined : styles[state];
  const at = (state === undefined ? styles.at : plain?.at) ?? {};
  if (device !== undefined) {
    const next = { ...at, [device]: drop(at[device]) };
    return state === undefined ? { ...styles, at: next } : { ...styles, [state]: { ...plain, at: next } };
  }
  return state === undefined ? { ...styles, base: drop(styles.base) } : { ...styles, [state]: { ...drop(plain), at } };
}

interface PropertyFieldProps {
  property: Property;
  type: Property["value"];
  origin: Origin;
  target: Target;
  drawn: string | undefined;
  locked: boolean;
  onChange: (value: unknown, gesture?: string) => void;
  onDone: () => void;
  onClear: () => void;
}

function PropertyField({ property, type, origin, drawn, locked, onChange, onDone, onClear }: PropertyFieldProps) {
  const t = useT();
  const from = useId();
  const input = useId();
  const root = useRef<HTMLDivElement>(null);
  const label = propertyName(t, property.name);
  // What differs can be put back for all of them.
  const here = origin.kind === "here" || origin.kind === "mixed";
  const clear = () => {
    onClear();
    // The button goes with the value; focus stays with the setting.
    requestAnimationFrame(() => {
      root.current?.querySelector<HTMLElement>(".design-property__control :is(input, select, button, [tabindex='0'])")?.focus();
    });
  };
  return (
    <div ref={root} className="design-property" data-property={property.name} data-from={origin.kind}>
      <div className="design-property__head">
        <label htmlFor={input}>{label}</label>
        <span id={from} className={cx("design-property__from", origin.kind === "here" && "design-property__from--here")}>
          <span className="visually-hidden">{t(origin.kind === "here" ? "admin-design-set-for" : "admin-design-comes-from")} </span>
          {originText(t, origin)}
        </span>
        {here && (
          <button type="button" className="design-mini" aria-label={t("admin-design-put-back", { name: label })} title={t("admin-design-put-back", { name: label })} onClick={clear}>
            <svg className="design-icon" viewBox="0 0 20 20" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M5 4v4h4M5.500 8a6 6 0 1 1-1 4" />
            </svg>
          </button>
        )}
      </div>
      <fieldset className="design-property__control" disabled={locked}>
        <legend className="visually-hidden">{label}</legend>
        <ValueControl of={type} within={{ property: property.name, key: property.name }} id={input} label={label} value={origin.value} drawn={drawn} describedBy={from} onChange={onChange} onDone={onDone} onClear={here ? clear : undefined} />
      </fieldset>
      {origin.by !== undefined && <p className="design-note">{t("admin-design-overruled", { name: propertyName(t, origin.by) })}</p>}
    </div>
  );
}
