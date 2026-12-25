/**
 * The control of any value of the table, chosen by the value's type alone. The few properties that
 * deserve a simpler face (a background, a shadow, the four sides) have one of their own here.
 */
import { useId, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { moveItem } from "../../lib/array";
import type { AutoLength, BackgroundLayer, Colour, FontChoice, LinearGradient, RadialGradient, ShadowLayer, Stop } from "../../types/design";
import { PointField, StopsField } from "../move/handles";
import { initial, initialForm } from "./amounts";
import { ChoiceControl, LengthControl, NumberControl, Segments, SelectControl } from "./basic";
import { ColourControl } from "./ColourControl";
import { cssOf, NO_COLOUR } from "./colours";
import { FileDialog } from "../library/FileDialog";
import { FileField } from "../library/fields";
import { PictureControl } from "./PictureControl";
import { ScreensControl, TurnsControl } from "./MovingControls";
import { namesOf, useSurroundings } from "./surroundings";
import { typeOf, type ControlProps, type TypeRef, type ValueType, type Within } from "./types";
import { fieldName, sizeName } from "./words";
import { messageId } from "../../lib/messages";

const FONT_NAMES: Readonly<Record<string, string>> = {
  body: messageId("admin-design-font-body"),
  heading: messageId("admin-design-font-heading"),
  code: messageId("admin-design-font-code"),
};

const SIDE_NAMES: Readonly<Record<string, string>> = {
  top: messageId("admin-design-side-top"),
  right: messageId("admin-design-side-right"),
  bottom: messageId("admin-design-side-bottom"),
  left: messageId("admin-design-side-left"),
  "top-left": messageId("admin-design-side-top-left"),
  "top-right": messageId("admin-design-side-top-right"),
  "bottom-left": messageId("admin-design-side-bottom-left"),
  "bottom-right": messageId("admin-design-side-bottom-right"),
  rows: messageId("admin-design-side-rows"),
  columns: messageId("admin-design-side-columns"),
};

type Props = ControlProps & { of: TypeRef; within: Within };
type Of<Type extends ValueType["type"]> = Omit<Props, "of"> & { type: Extract<ValueType, { type: Type }> };
type Values = Record<string, unknown>;

const asValues = (value: unknown): Values => (typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Values) : {});
const asList = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);

/** A named line of the panel around a control that shows no name itself. */
function Line({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="design-field">
      <span className="design-field__label" aria-hidden="true">
        {name}
      </span>
      {children}
    </div>
  );
}

export function ValueControl({ of, within, ...props }: Props): ReactNode {
  if (of === "stops") {
    return <StopsControl {...(props as ControlProps<Stop[]>)} />;
  }
  if (within.property === within.key && within.key === "background") {
    return <BackgroundControl {...(props as ControlProps<BackgroundLayer[]>)} of={of} />;
  }
  if (within.property === within.key && within.key === "shadow") {
    return <ShadowControl {...(props as ControlProps<ShadowLayer[]>)} of={of} />;
  }
  if (within.property === "film" && within.key === "file") {
    const { label, value, onChange, onDone } = props as ControlProps<string>;
    return <FileField use="video" label={label} value={value ?? ""} onChange={(file) => { onChange(file); onDone(); }} />;
  }
  if (within.property === "film" && within.key === "not_on") {
    return <ScreensControl {...(props as ControlProps<string[]>)} />;
  }
  if (within.property === "slideshow" && within.key === "files") {
    return <TurnsControl {...(props as ControlProps<string[]>)} />;
  }
  const type = typeOf(of);
  switch (type.type) {
    case "choice":
      return <ChoiceControl {...(props as ControlProps<string>)} type={type} within={within} />;
    case "colour":
      return <ColourControl {...(props as ControlProps<Colour>)} />;
    case "font":
      return <FontControl {...(props as ControlProps<FontChoice>)} />;
    case "file":
      return <PictureControl {...(props as ControlProps<string>)} />;
    case "name":
      return <NameControl {...(props as ControlProps<string>)} scale={type.scale} />;
    case "length":
      return <LengthControl {...(props as ControlProps<AutoLength>)} type={type} within={within} />;
    case "number":
    case "whole":
      return <NumberControl {...(props as ControlProps<number>)} type={type} within={within} />;
    case "list":
      return <SidesControl {...props} type={type} within={within} />;
    case "layers":
      return <LayersControl {...props} type={type} within={within} />;
    case "record":
      return <RecordControl {...props} type={type} within={within} />;
    case "one_of":
      return <FormControl {...props} type={type} within={within} />;
  }
}

// Names --------------------------------------------------------------------------------------

function NameControl({ scale, ...props }: ControlProps<string> & { scale: string }) {
  const t = useT();
  const { site } = useSurroundings();
  return <SelectControl {...props} options={namesOf(scale, site).map(({ name, title }) => ({ value: name, label: title ?? sizeName(t, scale, name) }))} />;
}

export function FontControl(props: ControlProps<FontChoice>) {
  const t = useT();
  const { site } = useSurroundings();
  const { value } = props;
  return (
    <SelectControl
      {...props}
      value={value === undefined ? undefined : "token" in value ? `token ${value.token}` : `site ${value.site}`}
      options={[...(["body", "heading", "code"] as const).map((token) => ({ value: `token ${token}`, label: t(FONT_NAMES[token] ?? token) })), ...site.fonts.map(({ name, title }) => ({ value: `site ${name}`, label: title }))]}
      onChange={(chosen) => {
        const [kind, name = ""] = chosen.split(" ");
        props.onChange(kind === "token" ? { token: name as "body" } : { site: name });
      }}
    />
  );
}

// Sides, corners and pairs -------------------------------------------------------------------

/** One value for all, or each its own. `4` is every side or corner; `2` alone is a pair (rows and columns). */
function SidesControl({ type, within, value, onChange, label, ...props }: Of<"list">) {
  const t = useT();
  const { rightToLeft } = useSurroundings();
  const list = asList(value);
  const [apart, setApart] = useState(false);
  const count = Object.hasOwn(type.css, "4") ? 4 : 2;
  const each = apart || list.length > 1;
  const all = count === 4 ? (list.length === 4 ? list : list.length === 2 ? [list[0], list[1], list[0], list[1]] : [list[0], list[0], list[0], list[0]]) : [list[0], list[1] ?? list[0]];
  const [start, end] = rightToLeft ? ["right", "left"] : ["left", "right"];
  const corners = count === 4 && !Object.hasOwn(type.css, "2");
  const names = count === 2 ? ["rows", "columns"] : corners ? [`top-${start}`, `top-${end}`, `bottom-${end}`, `bottom-${start}`] : ["top", end, "bottom", start];
  // Shown as they lie: above and below, left and right.
  const order = count === 2 ? [0, 1] : corners ? (rightToLeft ? [1, 0, 2, 3] : [0, 1, 3, 2]) : rightToLeft ? [0, 2, 1, 3] : [0, 2, 3, 1];
  const Item = (index: number | null, name: string, compact: boolean) => {
    const of = typeOf(type.of);
    const set = (next: unknown, gesture?: string) => {
      onChange(index === null ? [next] : all.map((one, at) => (at === index ? next : (one ?? initial(type.of, within)))), gesture);
    };
    const common = { ...props, label: name, value: index === null ? list[0] : all[index], onChange: set };
    return of.type === "length" ? <LengthControl {...(common as ControlProps<AutoLength>)} type={of} within={within} compact={compact} /> : <ValueControl {...common} of={type.of} within={within} />;
  };
  return (
    <div className="design-sides">
      {each ? (
        <div className="design-sides__each" role="group" aria-label={label}>
          {order.map((index) => {
            const name = t(SIDE_NAMES[names[index] ?? ""] ?? "");
            return (
              <div key={index}>
                <span aria-hidden="true">{name}</span>
                {Item(index, name, true)}
              </div>
            );
          })}
        </div>
      ) : (
        Item(null, label, false)
      )}
      <button
        type="button"
        className="design-link design-link--small"
        aria-pressed={each}
        aria-label={t(count === 2 ? "admin-design-apart-pair-of" : corners ? "admin-design-apart-corners-of" : "admin-design-apart-of", { name: label })}
        onClick={() => {
          setApart(!each);
          if (each && list.length > 1) {
            onChange([list[0]]);
            props.onDone();
          }
        }}
      >
        {t(each ? "admin-design-together" : count === 2 ? "admin-design-apart-pair" : corners ? "admin-design-apart-corners" : "admin-design-apart")}
      </button>
    </div>
  );
}

// Records and forms --------------------------------------------------------------------------

const isPercent = (ref: TypeRef | undefined) => ref === "percent";

/** Several values that belong together. Two shares across and down are one point. */
function RecordControl({ type, within, value, onChange, label, describedBy, onDone, id }: Of<"record">) {
  const t = useT();
  const now = asValues(value);
  const point = isPercent(type.fields.x?.value) && isPercent(type.fields.y?.value);
  /** With what a value here must have beside `values`. */
  const set = (values: Values, gesture?: string) => {
    const begun = value === undefined ? asValues(initial(type, within)) : now;
    onChange({ ...begun, ...values }, gesture);
  };
  const others = Object.entries(type.fields).filter(([key]) => !(point && (key === "x" || key === "y")));
  const share = (key: "x" | "y") => (typeof now[key] === "number" ? Math.round((now[key]) / 1000) : 50);
  const pointName = fieldName(t, within.key, "point");
  return (
    <div className="design-record" role="group" aria-label={label} aria-describedby={describedBy} id={id}>
      {others.map(([key, field]) => {
        const name = fieldName(t, within.key, key);
        return (
          <Line key={key} name={name}>
            <ValueControl
              of={field.value}
              within={{ property: within.key, key }}
              label={name}
              value={now[key]}
              onDone={onDone}
              onChange={(next, gesture) => { set({ [key]: next }, gesture); }}
              onClear={
                field.default === undefined || now[key] === undefined
                  ? undefined
                  : () => {
                      onChange(Object.fromEntries(Object.entries(now).filter(([other]) => other !== key)));
                    }
              }
            />
          </Line>
        );
      })}
      {point && <PointField label={pointName} value={{ x: share("x"), y: share("y") }} onDone={onDone} onChange={({ x, y }, gesture) => { set({ x: x * 1000, y: y * 1000 }, gesture); }} />}
    </div>
  );
}

/** One of several forms (a straight or a round gradient): which, and then its value. */
function FormControl({ type, within, value, onChange, onDone, label, describedBy, onClear, id }: Of<"one_of">) {
  const t = useT();
  const [form] = Object.keys(asValues(value));
  const forms = Object.keys(type.variants);
  const chosen = form === undefined ? undefined : type.variants[form];
  const pick = (next: string) => {
    const ref = type.variants[next];
    const begun = ref === undefined ? null : initialForm(next, ref);
    if (begun !== null && ref !== undefined) {
      const of = typeOf(ref);
      const old = form === undefined ? undefined : asValues(value)[form];
      // What both forms have (the colours of a gradient) is kept.
      const kept = of.type === "record" ? Object.fromEntries(Object.entries(asValues(old)).filter(([key]) => Object.hasOwn(of.fields, key))) : null;
      onChange(kept === null ? begun : { [next]: { ...asValues(begun[next]), ...kept } });
      onDone();
    }
  };
  const options = forms.map((name) => ({ value: name, label: fieldName(t, within.key, name) }));
  return (
    <div className="design-record">
      <SelectControl id={id} label={label} describedBy={describedBy} value={form} options={options} onChange={pick} onDone={() => undefined} onClear={onClear} />
      {form !== undefined && chosen !== undefined && (
        <ValueControl
          key={form}
          of={chosen}
          within={{ property: form, key: form }}
          label={fieldName(t, within.key, form)}
          value={asValues(value)[form]}
          onDone={onDone}
          onChange={(next, gesture) => { onChange({ [form]: next }, gesture); }}
        />
      )}
    </div>
  );
}

// Lists --------------------------------------------------------------------------------------

/** One entry of a list with its name, its place and a way out. */
function Entry({ name, index, count, onMove, onRemove, children }: { name: string; index: number; count: number; onMove?: (to: number) => void; onRemove: () => void; children: ReactNode }) {
  const t = useT();
  return (
    <li className="design-layer">
      <div className="design-layer__head">
        <span>{name}</span>
        {onMove !== undefined && count > 1 && (
          <>
            <button type="button" className="design-mini" aria-label={t("admin-design-item-up", { name })} disabled={index === 0} onClick={() => { onMove(index - 1); }}>
              ↑
            </button>
            <button type="button" className="design-mini" aria-label={t("admin-design-item-down", { name })} disabled={index === count - 1} onClick={() => { onMove(index + 1); }}>
              ↓
            </button>
          </>
        )}
        <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} onClick={onRemove}>
          ×
        </button>
      </div>
      {children}
    </li>
  );
}

/** Several of one kind (shadows of the letters, effects, movements). */
function LayersControl({ type, within, value, onChange, onDone, label, describedBy, onClear, id }: Of<"layers">) {
  const t = useT();
  const own = useId();
  const list = asList(value);
  const of = typeOf(type.of);
  const forms = of.type === "one_of" ? Object.keys(of.variants) : [];
  const [next, setNext] = useState("");
  const chosen = next === "" ? (forms.find((form) => form !== "depth") ?? "") : next;
  const set = (all: unknown[], gesture?: string) => {
    if (all.length < (type.min ?? 1)) {
      onClear?.();
    } else {
      onChange(all, gesture);
    }
  };
  const add = () => {
    const ref = of.type === "one_of" ? of.variants[chosen] : undefined;
    const begun = ref === undefined ? initial(type.of, within) : initialForm(chosen, ref);
    if (begun !== null) {
      set([...list, begun]);
      onDone();
    }
  };
  const full = list.length >= type.max;
  return (
    <div className="design-record" role="group" aria-label={label} aria-describedby={describedBy}>
      {list.length > 0 && (
        <ol className="design-layers">
          {list.map((item, index) => {
            const [form = ""] = of.type === "one_of" ? Object.keys(asValues(item)) : [];
            const inner = of.type === "one_of" ? of.variants[form] : undefined;
            const name = inner === undefined ? t("admin-design-numbered", { name: label, number: index + 1 }) : fieldName(t, within.key, form);
            const change = (changed: unknown, gesture?: string) => { set(list.map((one, at) => (at === index ? changed : one)), gesture); };
            return (
              <Entry key={`${form} ${index}`} name={name} index={index} count={list.length} onMove={(to) => { set(moveItem(list, index, to)); onDone(); }} onRemove={() => { set(list.filter((_, at) => at !== index)); onDone(); }}>
                {inner === undefined ? (
                  <ValueControl of={type.of} within={within} label={name} value={item} onDone={onDone} onChange={change} />
                ) : (
                  <ValueControl of={inner} within={{ property: form, key: form }} label={name} value={asValues(item)[form]} onDone={onDone} onChange={(changed, gesture) => { change({ [form]: changed }, gesture); }} />
                )}
              </Entry>
            );
          })}
        </ol>
      )}
      <div className="design-line">
        {forms.length > 0 && (
          <SelectControl id={id ?? own} label={t("admin-design-which-to-add", { name: label })} value={chosen} options={forms.map((form) => ({ value: form, label: fieldName(t, within.key, form) }))} onChange={setNext} onDone={() => undefined} />
        )}
        <Button className="design-small" disabled={full} aria-label={t("admin-design-add-to", { name: label })} onClick={add}>
          {t("admin-design-add")}
        </Button>
      </div>
    </div>
  );
}

// Gradients, backgrounds, shadows ------------------------------------------------------------

/** The colours of a gradient and their places. */
function StopsControl({ value, onChange, onDone }: ControlProps<Stop[]>) {
  const t = useT();
  const { palette } = useSurroundings();
  const stops = value ?? (initial("stops", { property: "stops", key: "stops" }) as Stop[]);
  const type = typeOf("stops");
  const most = type.type === "layers" ? type.max : 8;
  return (
    <div className="design-record">
      <StopsField
        value={stops.map(({ at }) => Math.round(at / 1000))}
        colours={stops.map(({ colour }) => cssOf(colour, palette))}
        onDone={onDone}
        onChange={(places, gesture) => { onChange(stops.map((stop, index) => ({ ...stop, at: (places[index] ?? 0) * 1000 })), gesture); }}
      />
      {stops.map((stop, index) => {
        const name = t("admin-design-colour-number", { number: index + 1 });
        return (
          <div key={index} className="design-line design-line--colour">
            <ColourControl label={name} value={stop.colour} onDone={onDone} onChange={(colour, gesture) => { onChange(stops.map((one, at) => (at === index ? { ...one, colour } : one)), gesture); }} />
            {stops.length > 2 && (
              <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} onClick={() => { onChange(stops.filter((_, at) => at !== index)); onDone(); }}>
                ×
              </button>
            )}
          </div>
        );
      })}
      {stops.length < most && (
        <button
          type="button"
          className="design-link design-link--small"
          onClick={() => {
            const last = stops.at(-1) ?? { colour: { token: "accent" as const }, at: 100_000 };
            const before = stops.at(-2);
            const middle = before === undefined ? 50_000 : Math.round((before.at + last.at) / 2000) * 1000;
            onChange([...stops.slice(0, -1), { colour: last.colour, at: middle }, last]);
            onDone();
          }}
        >
          {t("admin-design-add-colour")}
        </button>
      )}
    </div>
  );
}

const ADD_MOVING = { film: messageId("admin-design-add-film"), slideshow: messageId("admin-design-add-slideshow") };
const GRADIENTS = ["linear", "radial"] as const;

/** A colour behind everything, and over it the gradients and pictures there are. */
function BackgroundControl({ value, onChange, onDone, onClear, label, id, describedBy, drawn, of }: ControlProps<BackgroundLayer[]> & { of: TypeRef }) {
  const t = useT();
  const type = typeOf(of);
  const layers = value ?? [];
  const last = layers.at(-1);
  const colour = last !== undefined && "colour" in last ? last.colour : undefined;
  const upper = colour === undefined ? layers : layers.slice(0, -1);
  const most = type.type === "layers" ? type.max : 4;
  const [choosing, setChoosing] = useState<"picture" | "film" | "slideshow" | null>(null);
  const set = (above: BackgroundLayer[], under: Colour | undefined, gesture?: string) => {
    const all = [...above, ...(under === undefined ? [] : [{ colour: under }])];
    if (all.length === 0) {
      onClear?.();
    } else {
      onChange(all, gesture);
    }
  };
  const variants = type.type === "layers" ? typeOf(type.of) : null;
  const known = variants?.type === "one_of" ? variants.variants : {};
  const full = layers.length >= most;
  // One at a time, or there would be several buttons that stop them.
  const moving = layers.some((layer) => "film" in layer || "slideshow" in layer);
  return (
    <div className="design-record">
      <ColourControl none id={id} describedBy={describedBy} label={label} value={colour} drawn={upper.length === 0 ? drawn : undefined} onDone={onDone} onChange={(next, gesture) => { set(upper, next, gesture); }} />
      {upper.length > 0 && (
        <ol className="design-layers">
          {upper.map((layer, index) => {
            const [form = ""] = Object.keys(layer);
            const ref = known[form];
            const gradient = (GRADIENTS as readonly string[]).includes(form);
            const name = fieldName(t, "background", gradient ? "gradient" : form);
            const change = (next: BackgroundLayer, gesture?: string) => { set(upper.map((one, at) => (at === index ? next : one)), colour, gesture); };
            return (
              <li className="design-layer" key={`${gradient ? "gradient" : form} ${index}`}>
                <div className="design-layer__head">
                  <span>{name}</span>
                  {upper.length > 1 && (
                    <>
                      <button type="button" className="design-mini" aria-label={t("admin-design-item-up", { name })} disabled={index === 0} onClick={() => { set(moveItem(upper, index, index - 1), colour); onDone(); }}>
                        ↑
                      </button>
                      <button type="button" className="design-mini" aria-label={t("admin-design-item-down", { name })} disabled={index === upper.length - 1} onClick={() => { set(moveItem(upper, index, index + 1), colour); onDone(); }}>
                        ↓
                      </button>
                    </>
                  )}
                  <button type="button" className="design-mini" aria-label={gradient ? t("admin-design-remove-gradient") : t("admin-design-remove-named", { name })} onClick={() => { set(upper.filter((_, at) => at !== index), colour); onDone(); }}>
                    ×
                  </button>
                </div>
                {gradient && (
                  <Segments
                    label={t("admin-design-gradient-form")}
                    value={form}
                    options={GRADIENTS.map((one) => ({ value: one, label: fieldName(t, "background", one) }))}
                    onDone={onDone}
                    onChange={(next) => {
                      const { stops } = (layer as Record<string, LinearGradient | RadialGradient>)[form] ?? { stops: [] };
                      change(next === "linear" ? { linear: { angle: 90_000, stops } } : { radial: { stops } });
                    }}
                  />
                )}
                {ref !== undefined && (
                  <ValueControl of={ref} within={{ property: form, key: form }} label={name} value={asValues(layer)[form]} onDone={onDone} onChange={(next, gesture) => { change({ [form]: next } as unknown as BackgroundLayer, gesture); }} />
                )}
              </li>
            );
          })}
        </ol>
      )}
      <div className="design-line design-line--buttons">
        <Button className="design-small" disabled={full} onClick={() => { set([initialForm("linear", "linear") as unknown as BackgroundLayer, ...upper], colour); onDone(); }}>
          {t("admin-design-add-gradient")}
        </Button>
        <Button className="design-small" disabled={full} aria-expanded={choosing === "picture"} onClick={() => { setChoosing(choosing === "picture" ? null : "picture"); }}>
          {t("admin-design-add-picture")}
        </Button>
        {(["film", "slideshow"] as const).map((form) => Object.hasOwn(known, form) && (
          <Button key={form} className="design-small" disabled={full || moving} aria-haspopup="dialog" onClick={() => { setChoosing(form); }}>
            {t(ADD_MOVING[form])}
          </Button>
        ))}
      </div>
      {(choosing === "film" || choosing === "slideshow") && (
        <FileDialog
          use={choosing === "film" ? "video" : "image"}
          several={choosing === "slideshow"}
          least={choosing === "slideshow" ? 2 : 1}
          title={t(ADD_MOVING[choosing])}
          onClose={() => { setChoosing(null); }}
          onChoose={(files) => {
            const [file] = files;
            setChoosing(null);
            if (file !== undefined) {
              set([...upper, choosing === "film" ? { film: { file: file.id } } : { slideshow: { files: files.slice(0, 10).map(({ id: chosen }) => chosen), every: 6000 } }], colour);
              onDone();
            }
          }}
        />
      )}
      {choosing === "picture" && (
        <PictureControl
          label={t("admin-design-add-picture")}
          value={undefined}
          onDone={onDone}
          onChange={(file) => {
            setChoosing(null);
            set([...upper, { picture: { file, fit: "cover" } }], colour);
          }}
        />
      )}
    </div>
  );
}

/** Drawn, and not to be seen: how one screen or state takes back what another has. */
const NO_SHADOW: ShadowLayer = { drawn: { x: { length: 0, unit: "px" }, y: { length: 0, unit: "px" }, blur: { length: 0, unit: "px" }, colour: { hex: NO_COLOUR } } };
const isNoShadow = (layer: ShadowLayer | undefined) => layer !== undefined && "drawn" in layer && "hex" in layer.drawn.colour && layer.drawn.colour.hex === NO_COLOUR;

/** None, one of the ready ones, or drawn by hand. */
function ShadowControl({ value, onChange, onDone, onClear, label, id, describedBy, of }: ControlProps<ShadowLayer[]> & { of: TypeRef }) {
  const t = useT();
  const { site } = useSurroundings();
  const layers = value ?? [];
  const [first] = layers;
  const form = layers.length === 0 ? undefined : isNoShadow(first) && layers.length === 1 ? "none" : layers.length === 1 && first !== undefined && "size" in first ? `size ${first.size}` : "own";
  const type = typeOf(of);
  return (
    <div className="design-record">
      <SelectControl
        id={id}
        label={label}
        describedBy={describedBy}
        value={form}
        onClear={onClear}
        onDone={onDone}
        options={[{ value: "none", label: t("admin-design-no-shadow") }, ...namesOf("shadow", site).map(({ name, title }) => ({ value: `size ${name}`, label: title ?? sizeName(t, "shadow", name) })), { value: "own", label: t("admin-design-own-shadow") }]}
        onChange={(next) => {
          if (next === "none") {
            onChange([NO_SHADOW]);
          } else if (next === "own") {
            onChange([initialForm("drawn", "drawn_shadow") as unknown as ShadowLayer]);
          } else {
            onChange([{ size: next.slice("size ".length) }]);
          }
        }}
      />
      {form === "own" && type.type === "layers" && <LayersControl type={type} within={{ property: "shadow", key: "shadow" }} label={label} value={value} onChange={onChange as (value: unknown, gesture?: string) => void} onDone={onDone} onClear={onClear} />}
    </div>
  );
}
