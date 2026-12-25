/**
 * The styles of the whole site, beside the page they are seen on: named colours, type styles and
 * sizes, looks given to many parts, the usual look of headings and buttons, and the screen sizes.
 */
import { useId, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { ConfirmDialog } from "../../components/Dialog";
import { useT } from "../../hooks/useMessages";
import { moveItem } from "../../lib/array";
import type { AreaStyles, ColourToken, Device, Length, LookState, SiteStyles } from "../../types/design";
import { TABLE } from "../compile/compile";
import { AmountControl, LengthControl, NumberControl } from "../controls/basic";
import { OwnColour, Swatch, tokenName } from "../controls/ColourControl";
import { Fold, type Folds } from "../controls/Fold";
import { useSurroundings } from "../controls/surroundings";
import { ToTopField } from "../controls/ToTop";
import { typeOf, without, type LengthType, type NumberType } from "../controls/types";
import { FontControl } from "../controls/ValueControl";
import { deviceName, sizeName } from "../controls/words";
import { StateSelect } from "../inspector/StateSelect";
import { StyleFields } from "../inspector/StyleFields";
import { useDesignActions } from "../move/actions";
import { historyKey, isTypedIn } from "../move/keys";
import { ActionIcon } from "../move/icons";
import { lookAt } from "../store/commands";
import { useDesign } from "../store/hooks";
import { ownLength, ownScale, type TypeStyle } from "./scales";
import { PartsOffered } from "./PartsOffered";
import { newName, useSite, useSiteStore } from "./store";
import { usesOf } from "./usage";
import { messageId } from "../../lib/messages";

const PART_NAMES: Readonly<Record<string, string>> = {
  colours: messageId("admin-design-site-colours"),
  types: messageId("admin-design-site-types"),
  sizes: messageId("admin-design-site-sizes"),
  shared: messageId("admin-design-site-shared"),
  elements: messageId("admin-design-site-elements"),
  devices: messageId("admin-design-site-devices"),
  parts: messageId("admin-design-site-parts"),
};

const SCALE_NAMES: Readonly<Record<string, string>> = {
  size: messageId("admin-design-scale-size"),
  radius: messageId("admin-design-scale-radius"),
};

const ADD_NAMES: Readonly<Record<string, string>> = {
  size: messageId("admin-design-add-size"),
  radius: messageId("admin-design-add-radius"),
};

const ELEMENT_NAMES: Readonly<Record<string, string>> = {
  heading: messageId("admin-design-element-heading"),
  text: messageId("admin-design-element-text"),
  link: messageId("admin-design-element-link"),
  button: messageId("admin-design-element-button"),
  image: messageId("admin-design-element-image"),
  field: messageId("admin-design-element-field"),
};

const lengthType = (name: string): LengthType => typeOf(TABLE.properties.find((property) => property.name === name)?.value ?? "extent") as LengthType;
const EXTENT = { ...(typeOf("extent") as LengthType), scale: undefined, auto: false };
const WEIGHT = typeOf(TABLE.properties.find(({ name }) => name === "font_weight")?.value ?? "percent") as NumberType;
const LINES = typeOf(TABLE.properties.find(({ name }) => name === "line_height")?.value ?? "percent") as NumberType;
const ELEMENTS: Record<keyof SiteStyles["elements"], readonly string[]> = { heading: ["box", "text"], text: ["box", "text"], link: ["box", "text"], button: ["box", "text"], image: ["box", "picture"], field: ["box", "text"] };

interface Asking {
  name: string;
  uses: number;
  remove: () => void;
}

export function SiteStylesPanel({ folds, may }: { folds: Folds; may: (permission: string) => boolean }) {
  const t = useT();
  const store = useSiteStore();
  const actions = useDesignActions();
  const { value, saved, saving, problem } = useSite((state) => state);
  const [asking, setAsking] = useState<Asking | null>(null);
  const save = () => {
    void store.save().then((done) => {
      actions.say(t(done ? "admin-design-site-saved" : "admin-design-site-not-saved"));
    });
  };
  const parts: { name: string; count: number; body: () => ReactNode }[] = [
    { name: "colours", count: value.colours.length, body: () => <Colours ask={setAsking} /> },
    { name: "types", count: value.type_styles.length, body: () => <TypeStyles ask={setAsking} /> },
    { name: "sizes", count: value.sizes.length, body: () => <Sizes ask={setAsking} /> },
    { name: "shared", count: value.shared.length, body: () => <SharedStyles ask={setAsking} may={may} folds={folds} /> },
    { name: "elements", count: Object.keys(value.elements).length, body: () => <Elements may={may} folds={folds} /> },
    { name: "devices", count: value.devices.length, body: () => <Devices ask={setAsking} /> },
    { name: "parts", count: value.parts_off?.length ?? 0, body: () => <PartsOffered /> },
  ];
  return (
    // The keys that undo belong to the site's styles in here, and to the page everywhere else.
    <div
      className="design-site"
      role="presentation"
      onKeyDown={(event) => {
        if (!isTypedIn(event.target) && historyKey(event, store)) {
          event.preventDefault();
          event.stopPropagation();
        }
      }}
    >
      <p className="design-panel__note">{t("admin-design-site-help")}</p>
      <div className="design-site__bar">
        <Button variant="primary" className="design-small" disabled={value === saved || saving} onClick={save}>
          {t(saving ? "admin-design-save-saving" : "admin-design-site-save")}
        </Button>
        <button type="button" className="design-mini" aria-label={t("admin-design-site-undo")} title={t("admin-design-site-undo")} disabled={!store.canUndo} onClick={() => { store.undo(); }}>
          <ActionIcon name="undo" />
        </button>
        <button type="button" className="design-mini" aria-label={t("admin-design-site-redo")} title={t("admin-design-site-redo")} disabled={!store.canRedo} onClick={() => { store.redo(); }}>
          <ActionIcon name="redo" />
        </button>
      </div>
      {problem !== null && (
        <p role="alert" className="design-legible">
          {t("admin-design-site-problem", { problem })}
        </p>
      )}
      <div className="design-folds">
        {parts.map(({ name, count, body }) => (
          <Fold key={name} name={`site ${name}`} title={t(PART_NAMES[name] ?? name)} note={count === 0 ? undefined : String(count)} folds={folds}>
            {body}
          </Fold>
        ))}
      </div>
      <ToTopField value={value.to_top} onChange={(toTop) => { store.change((now) => (toTop === null ? without(now, "to_top") : { ...now, to_top: toTop }), "to_top"); }} onDone={store.closeStep} />
      <p className="design-note">{t("admin-design-to-top-help")}</p>
      <ConfirmDialog
        open={asking !== null}
        title={t("admin-design-site-remove-title", { name: asking?.name ?? "" })}
        message={t("admin-design-site-remove", { uses: asking?.uses ?? 0 })}
        confirmLabel={t("admin-design-menu-remove")}
        onCancel={() => { setAsking(null); }}
        onConfirm={() => {
          asking?.remove();
          store.closeStep();
          setAsking(null);
        }}
      />
    </div>
  );
}

type Ask = (asking: Asking) => void;

/** Lists of the site's document, changed as one step of its own undo. */
function useList<Key extends "colours" | "type_styles" | "sizes" | "shared" | "devices">(key: Key) {
  type Item = SiteStyles[Key][number] & { name: string };
  const store = useSiteStore();
  const list = useSite((state) => state.value[key]) as readonly Item[];
  const write = (next: readonly Item[], setting: string, gesture?: string) => {
    store.change((value) => ({ ...value, [key]: next }), `${key} ${setting}`, gesture);
  };
  return {
    list,
    done: store.closeStep,
    /** Another value for `name`, or a new entry at the end. */
    put: (item: Item, setting: string, gesture?: string) => {
      write(list.some(({ name }) => name === item.name) ? list.map((one) => (one.name === item.name ? item : one)) : [...list, item], `${item.name} ${setting}`, gesture);
    },
    remove: (name: string) => {
      write(list.filter((one) => one.name !== name), `${name} remove`);
    },
    move: (from: number, to: number) => {
      write(moveItem([...list], from, to), "order");
      store.closeStep();
    },
  };
}

function RemoveButton({ name, onClick }: { name: string; onClick: () => void }) {
  const t = useT();
  return (
    <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} onClick={onClick}>
      ×
    </button>
  );
}

function TitleField({ value, onChange, onDone }: { value: string; onChange: (title: string) => void; onDone: () => void }) {
  const t = useT();
  return <input className="input" maxLength={64} aria-label={t("admin-design-name-of", { name: value })} value={value} onChange={(event) => { onChange(event.target.value); }} onBlur={onDone} />;
}

function Colours({ ask }: { ask: Ask }) {
  const t = useT();
  const { palette } = useSurroundings();
  const doc = useDesign((state) => state.doc);
  const { list, put, remove, done } = useList("colours");
  const [open, setOpen] = useState<string | null>(null);
  return (
    <>
      <p className="design-note">{t("admin-design-theme-colours-help")}</p>
      <ul className="design-theme-colours" aria-label={t("admin-design-theme-colours")}>
        {(Object.keys(TABLE.colours) as ColourToken[]).map((token) => (
          <li key={token}>
            <Swatch css={palette.tokens[token]} />
            <span>{tokenName(t, token)}</span>
          </li>
        ))}
      </ul>
      {list.map((colour) => (
        <div key={colour.name} className="design-layer">
          <div className="design-layer__head">
            <button type="button" className="design-swatch-button" aria-expanded={open === colour.name} aria-label={t("admin-design-change-colour", { name: colour.title })} onClick={() => { setOpen(open === colour.name ? null : colour.name); }}>
              <Swatch css={colour.colour.hex} />
            </button>
            <TitleField value={colour.title} onDone={done} onChange={(title) => { put({ ...colour, title }, "title"); }} />
            <RemoveButton name={colour.title} onClick={() => { ask({ name: colour.title, uses: usesOf(doc, "colour", colour.name), remove: () => { remove(colour.name); } }); }} />
          </div>
          {open === colour.name && <OwnColour value={colour.colour.hex} onDone={done} onChange={(hex, gesture) => { put({ ...colour, colour: { hex } }, "colour", gesture); }} />}
        </div>
      ))}
      <Button
        className="design-small"
        onClick={() => {
          const title = t("admin-design-new-colour", { number: list.length + 1 });
          const name = newName(title, list.map((one) => one.name));
          put({ name, title, colour: { hex: "#2f6f4f" } }, "add");
          done();
          setOpen(name);
        }}
      >
        {t("admin-design-add-site-colour")}
      </Button>
    </>
  );
}

/** A step of the table, or one the site added, with its own settings below once it is opened. */
function Step({ title, own, changed, onTitle, onDone, onBack, onRemove, children }: { title: string; own: boolean; changed: boolean; onTitle: (title: string) => void; onDone: () => void; onBack: () => void; onRemove: () => void; children: ReactNode }) {
  const t = useT();
  return (
    <div className="design-layer">
      <div className="design-layer__head">
        {own ? <TitleField value={title} onChange={onTitle} onDone={onDone} /> : <span>{title}</span>}
        {!own && changed && (
          <button type="button" className="design-link design-link--small" aria-label={t("admin-design-put-back", { name: title })} onClick={onBack}>
            {t("admin-design-put-back-short")}
          </button>
        )}
        {own && <RemoveButton name={title} onClick={onRemove} />}
      </div>
      {children}
    </div>
  );
}

function TypeStyles({ ask }: { ask: Ask }) {
  const t = useT();
  const doc = useDesign((state) => state.doc);
  const { list, put, remove, done } = useList("type_styles");
  const built = Object.keys(TABLE.scales.type ?? {});
  const names = [...built, ...list.map(({ name }) => name).filter((name) => !built.includes(name))];
  return (
    <>
      {names.map((name) => {
        const set = list.find((one) => one.name === name);
        const title = set?.title ?? sizeName(t, "type", name);
        const style: TypeStyle = set ?? { name, title, ...ownScale(name) };
        const look = { ...ownScale(name).look, ...style.look };
        const change = (next: Partial<TypeStyle["look"]>, gesture?: string) => { put({ ...style, look: { ...look, ...next } }, Object.keys(next).join(" "), gesture); };
        const of = (what: string) => t("admin-design-of", { what, name: title });
        return (
          <Step
            key={name}
            title={title}
            own={!built.includes(name)}
            changed={set !== undefined}
            onTitle={(next) => { put({ ...style, title: next }, "title"); }}
            onDone={done}
            onBack={() => { remove(name); done(); }}
            onRemove={() => { ask({ name: title, uses: usesOf(doc, "type", name), remove: () => { remove(name); } }); }}
          >
            <div className="design-type-style">
              <FontControl label={of(t("admin-design-prop-font"))} value={style.font} onDone={done} onChange={(font) => { put({ ...style, font }, "font"); }} />
              <NumberControl type={WEIGHT} within={{ property: "font_weight", key: "font_weight" }} label={of(t("admin-design-prop-font-weight"))} value={look.font_weight} onDone={done} onChange={(font_weight) => { change({ font_weight }); }} />
              <LengthControl compact type={{ ...lengthType("font_size") }} within={{ property: "font_size", key: "font_size" }} label={of(t("admin-design-prop-font-size"))} value={look.font_size} onDone={done} onChange={(font_size, gesture) => { change({ font_size: font_size as Length }, gesture); }} />
              <NumberControl type={LINES} within={{ property: "line_height", key: "line_height" }} label={of(t("admin-design-prop-line-height"))} value={look.line_height} onDone={done} onChange={(line_height, gesture) => { change({ line_height }, gesture); }} />
            </div>
          </Step>
        );
      })}
      <Button className="design-small" onClick={() => { const title = t("admin-design-new-type", { number: list.length + 1 }); put({ name: newName(title, names), title, ...ownScale("") }, "add"); done(); }}>
        {t("admin-design-add-type")}
      </Button>
    </>
  );
}

function Sizes({ ask }: { ask: Ask }) {
  const t = useT();
  const doc = useDesign((state) => state.doc);
  const { list, put, remove, done } = useList("sizes");
  return (
    <>
      {(["size", "radius"] as const).map((scale) => {
        const built = Object.keys(TABLE.scales[scale] ?? {});
        const own = list.filter((one) => one.scale === scale);
        return (
          <section key={scale} className="design-record" aria-label={t(SCALE_NAMES[scale] ?? scale)}>
            <h4>{t(SCALE_NAMES[scale] ?? scale)}</h4>
            {[...built, ...own.map(({ name }) => name).filter((name) => !built.includes(name))].map((name) => {
              const set = own.find((one) => one.name === name);
              const title = set?.title ?? sizeName(t, scale, name);
              const size = set ?? { name, title, scale, length: ownLength(scale, name) };
              return (
                <Step
                  key={name}
                  title={title}
                  own={!built.includes(name)}
                  changed={set !== undefined}
                  onTitle={(next) => { put({ ...size, title: next }, "title"); }}
                  onDone={done}
                  onBack={() => { remove(name); done(); }}
                  onRemove={() => { ask({ name: title, uses: usesOf(doc, scale, name), remove: () => { remove(name); } }); }}
                >
                  <LengthControl compact type={EXTENT} within={{ property: scale, key: scale }} label={title} value={size.length} onDone={done} onChange={(length, gesture) => { put({ ...size, length: length as Length }, "length", gesture); }} />
                </Step>
              );
            })}
            {/* One list holds both scales, so a name is used once in all. */}
            <Button className="design-small" onClick={() => { const title = t("admin-design-new-size", { number: own.length + 1 }); put({ name: newName(title, [...list.map((one) => one.name), ...Object.keys(TABLE.scales.size ?? {}), ...Object.keys(TABLE.scales.radius ?? {})]), title, scale, length: ownLength(scale, "m") }, "add"); done(); }}>
              {t(ADD_NAMES[scale] ?? scale)}
            </Button>
          </section>
        );
      })}
    </>
  );
}

/** A look that is no part's: the same settings, writing to the site's document. */
function LookEditor({ styles, groups, onChange, may, folds, name }: { styles: AreaStyles | undefined; groups: readonly string[]; onChange: (styles: AreaStyles, setting: string, gesture?: string) => void; may: (permission: string) => boolean; folds: Folds; name: string }) {
  const t = useT();
  const store = useSiteStore();
  const actions = useDesignActions();
  const device = useDesign((state) => state.device);
  const devices = useSite((state) => state.value.devices);
  const [state, setState] = useState<LookState | undefined>(undefined);
  return (
    <div className="design-record" role="group" aria-label={t("admin-design-looks-of", { name })}>
      <StateSelect value={state} onChange={setState} />
      {device !== undefined && <p className="design-target">{t("admin-design-for", { where: deviceName(t, device) })}</p>}
      <StyleFields
        kind={null}
        groups={groups}
        styles={styles}
        target={{ state, device }}
        devices={devices}
        may={may}
        folds={folds}
        done={store.closeStep}
        say={(text) => { actions.say(text); }}
        set={(values, gesture) => {
          onChange(withValues(styles, { state, device }, values), `${state ?? ""} ${device ?? ""} ${Object.keys(values).join(" ")}`, gesture);
        }}
      />
    </div>
  );
}

/** `styles` with `values` for one state and device; `null` takes a value away, and what is empty goes. */
export function withValues(styles: AreaStyles | undefined, { state, device }: { state?: LookState; device?: string }, values: object): AreaStyles {
  const look = Object.fromEntries((Object.entries({ ...lookAt(styles, { state, device }), ...values }) as [string, unknown][]).filter(([, value]) => value !== null && value !== undefined));
  const kept = <T extends object>(object: T): T => Object.fromEntries(Object.entries(object).filter(([, value]) => value !== undefined && Object.keys(value as object).length > 0)) as T;
  if (state === undefined) {
    return kept(device === undefined ? { ...styles, base: look } : { ...styles, at: kept({ ...styles?.at, [device]: look }) });
  }
  const at = styles?.[state]?.at;
  const next = device === undefined ? { ...look, ...(at === undefined ? {} : { at }) } : { ...styles?.[state], at: kept({ ...at, [device]: look }) };
  return kept({ ...styles, [state]: Object.keys(next.at ?? {}).length === 0 ? Object.fromEntries(Object.entries(next).filter(([key]) => key !== "at")) : next });
}

const SHARED_GROUPS = ["box", "holder", "text"] as const;

function SharedStyles({ ask, may, folds }: { ask: Ask; may: (permission: string) => boolean; folds: Folds }) {
  const t = useT();
  const doc = useDesign((state) => state.doc);
  const { list, put, remove, move, done } = useList("shared");
  const [open, setOpen] = useState<string | null>(null);
  return (
    <>
      <p className="design-note">{t("admin-design-shared-help")}</p>
      {list.map((style, index) => (
        <div key={style.name} className="design-layer">
          <div className="design-layer__head">
            <TitleField value={style.title} onDone={done} onChange={(title) => { put({ ...style, title }, "title"); }} />
            <button type="button" className="design-mini" aria-label={t("admin-design-item-up", { name: style.title })} disabled={index === 0} onClick={() => { move(index, index - 1); }}>
              ↑
            </button>
            <button type="button" className="design-mini" aria-label={t("admin-design-item-down", { name: style.title })} disabled={index === list.length - 1} onClick={() => { move(index, index + 1); }}>
              ↓
            </button>
            <RemoveButton name={style.title} onClick={() => { ask({ name: style.title, uses: usesOf(doc, "shared", style.name), remove: () => { remove(style.name); } }); }} />
          </div>
          <div className="design-line">
            <span className="design-note">{t("admin-design-used-here", { count: usesOf(doc, "shared", style.name) })}</span>
            <button type="button" className="design-link design-link--small" aria-expanded={open === style.name} aria-label={t("admin-design-edit-look-of", { name: style.title })} onClick={() => { setOpen(open === style.name ? null : style.name); }}>
              {t("admin-design-edit-look")}
            </button>
          </div>
          {open === style.name && <LookEditor name={style.title} styles={style.styles} groups={SHARED_GROUPS} may={may} folds={folds} onChange={(styles, setting, gesture) => { put({ ...style, styles }, setting, gesture); }} />}
        </div>
      ))}
      <Button className="design-small" onClick={() => { const title = t("admin-design-new-shared", { number: list.length + 1 }); const name = newName(title, list.map((one) => one.name)); put({ name, title, styles: {} }, "add"); done(); setOpen(name); }}>
        {t("admin-design-add-shared")}
      </Button>
    </>
  );
}

function Elements({ may, folds }: { may: (permission: string) => boolean; folds: Folds }) {
  const t = useT();
  const id = useId();
  const store = useSiteStore();
  const elements = useSite((state) => state.value.elements);
  const [chosen, setChosen] = useState<keyof SiteStyles["elements"]>("heading");
  const title = t(ELEMENT_NAMES[chosen] ?? chosen);
  return (
    <>
      <p className="design-note">{t("admin-design-elements-help")}</p>
      <div className="design-line design-line--choice">
        <label htmlFor={id}>{t("admin-design-element")}</label>
        <select id={id} className="input input--select" value={chosen} onChange={(event) => { setChosen(event.target.value as keyof SiteStyles["elements"]); }}>
          {Object.keys(ELEMENTS).map((name) => (
            <option key={name} value={name}>
              {t(ELEMENT_NAMES[name] ?? name)}
            </option>
          ))}
        </select>
      </div>
      <LookEditor
        key={chosen}
        name={title}
        styles={elements[chosen]}
        groups={ELEMENTS[chosen]}
        may={may}
        folds={folds}
        onChange={(styles, setting, gesture) => {
          store.change((value) => ({ ...value, elements: Object.fromEntries(Object.entries({ ...value.elements, [chosen]: styles }).filter(([, one]) => Object.keys(one).length > 0)) }), `elements ${chosen} ${setting}`, gesture);
        }}
      />
    </>
  );
}

const PIXELS = { factor: 1, sign: "px", step: 1, least: 200, most: 4000, from: 320, to: 2000 };

function Devices({ ask }: { ask: Ask }) {
  const t = useT();
  const doc = useDesign((state) => state.doc);
  const { list, put, remove, done } = useList("devices");
  const add = (device: Pick<Device, "max" | "min">, title: string) => {
    put({ name: newName(title, ["wide", ...list.map(({ name }) => name)]), ...device }, "add");
    done();
  };
  const full = list.length >= (TABLE.limits.devices ?? 7);
  return (
    <>
      <p className="design-note">{t("admin-design-devices-help")}</p>
      {list.map((device) => {
        const title = deviceName(t, device.name);
        const wider = device.min !== undefined;
        return (
          <div key={device.name} className="design-layer">
            <div className="design-layer__head">
              <span>{title}</span>
              <RemoveButton name={title} onClick={() => { ask({ name: title, uses: usesOf(doc, "device", device.name), remove: () => { remove(device.name); } }); }} />
            </div>
            <span className="design-note" aria-hidden="true">{t(wider ? "admin-design-from-width" : "admin-design-up-to-width")}</span>
            <AmountControl label={t(wider ? "admin-design-from-width-of" : "admin-design-up-to-width-of", { name: title })} amount={PIXELS} value={device.min ?? device.max} onDone={done} onChange={(limit, gesture) => { put({ name: device.name, ...(wider ? { min: limit } : { max: limit }) }, "limit", gesture); }} />
          </div>
        );
      })}
      <div className="design-line">
        <Button className="design-small" disabled={full} onClick={() => { add({ max: 480 }, t("admin-design-new-small")); }}>
          {t("admin-design-add-small")}
        </Button>
        <Button className="design-small" disabled={full} onClick={() => { add({ min: 1600 }, t("admin-design-new-large")); }}>
          {t("admin-design-add-large")}
        </Button>
      </div>
    </>
  );
}
