/** The small controls the others are built from: a slider with its number, choices, a length. */
import { useId, useRef, useState, type ReactNode } from "react";
import { useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import type { Length, PlainLength } from "../../types/design";
import { amountOf, converted, firstUnit, lengthAmount, shown, stored, type Amount } from "./amounts";
import { ChoiceIcon, hasIcons } from "./icons";
import { namesOf, useSurroundings } from "./surroundings";
import type { ControlProps, LengthType, NumberType, ValueType, Within } from "./types";
import { choiceName, sizeName, unitName } from "./words";
import { messageId } from "../../lib/messages";

const WEIGHT_NAMES: Readonly<Record<string, string>> = {
  100: messageId("admin-design-weight-100"),
  200: messageId("admin-design-weight-200"),
  300: messageId("admin-design-weight-300"),
  400: messageId("admin-design-weight-400"),
  500: messageId("admin-design-weight-500"),
  600: messageId("admin-design-weight-600"),
  700: messageId("admin-design-weight-700"),
  800: messageId("admin-design-weight-800"),
  900: messageId("admin-design-weight-900"),
};

const BETWEEN_NAMES: Readonly<Record<string, string>> = {
  least: messageId("admin-design-between-least"),
  wanted: messageId("admin-design-between-wanted"),
  most: messageId("admin-design-between-most"),
};

/** A number in its own field. What is typed is taken once it is allowed; the rest is held to the bounds on leaving. */
export function NumberInput({ label, id, amount, value, onChange, onDone, onClear, describedBy, hint }: ControlProps<number> & { amount: Amount; hint?: string }) {
  const [typed, setTyped] = useState<string | null>(null);
  const now = value === undefined ? "" : String(shown(value, amount));
  const allowed = (text: string) => text !== "" && Number.isFinite(Number(text)) && Number(text) >= amount.least && Number(text) <= amount.most && (amount.factor !== 1 || Number.isInteger(Number(text)));
  return (
    <input
      id={id}
      type="number"
      className="input"
      aria-label={label}
      aria-describedby={describedBy}
      min={amount.least}
      max={amount.most}
      step={amount.step}
      placeholder={hint}
      value={typed !== null && (!allowed(typed) || stored(Number(typed), amount) === value) ? typed : now}
      onChange={(event) => {
        const text = event.target.value;
        setTyped(text);
        if (allowed(text)) {
          onChange(stored(Number(text), amount));
        }
      }}
      onBlur={() => {
        if (typed === "" && value !== undefined) {
          onClear?.();
        } else if (typed !== null && typed !== "" && !allowed(typed)) {
          onChange(stored(Number(typed), amount));
        }
        if (typed !== null) {
          onDone();
        }
        setTyped(null);
      }}
    />
  );
}

/** A slider: from the press to the release is one step of undo. */
export function Slider({ label, id, amount, value, onChange, onDone, describedBy, className, text }: ControlProps<number> & { amount: Amount; className?: string; text?: string }) {
  const gesture = useRef<string | undefined>(undefined);
  const done = () => {
    if (gesture.current !== undefined) {
      gesture.current = undefined;
      onDone();
    }
  };
  const at = value === undefined ? undefined : shown(value, amount);
  return (
    <input
      id={id}
      type="range"
      className={className}
      aria-label={label}
      aria-describedby={describedBy}
      aria-valuetext={text ?? (at === undefined ? undefined : `${at}${amount.sign === "" ? "" : ` ${amount.sign}`}`)}
      min={amount.from}
      max={amount.to}
      step={amount.step}
      value={at ?? Math.min(amount.to, Math.max(amount.from, 0))}
      onPointerDown={(event) => {
        gesture.current = `slider ${event.timeStamp}`;
      }}
      onPointerUp={done}
      onPointerCancel={done}
      onBlur={done}
      onChange={(event) => {
        onChange(stored(Number(event.target.value), amount), gesture.current);
      }}
    />
  );
}

/** A slider, its number, and what stands after it (a unit). */
export function AmountControl({ amount, after, hint, ...props }: ControlProps<number> & { amount: Amount; after?: ReactNode; hint?: string }) {
  const t = useT();
  const from = props.value ?? (hint === undefined || Number.isNaN(Number(hint)) ? undefined : stored(Number(hint), amount));
  return (
    <div className="design-amount">
      <Slider {...props} value={from} amount={amount} />
      <NumberInput {...props} id={undefined} label={t("admin-design-number-of", { name: props.label })} amount={amount} hint={hint} />
      {after ?? (
        <span className="design-amount__sign" aria-hidden="true">
          {amount.sign}
        </span>
      )}
    </div>
  );
}

const WEIGHTS = [100, 200, 300, 400, 500, 600, 700, 800, 900];

/** A number of the table. */
export function NumberControl({ type, within, ...props }: ControlProps<number> & { type: NumberType; within: Within }) {
  const t = useT();
  const amount = amountOf(type, within);
  if (within.key === "font_weight") {
    const drawn = Number(props.drawn);
    const all = props.value === undefined || WEIGHTS.includes(props.value) ? WEIGHTS : [...WEIGHTS, props.value].sort((a, b) => a - b);
    return (
      <SelectControl
        {...props}
        value={props.value === undefined ? undefined : String(props.value)}
        empty={WEIGHTS.includes(drawn) ? t("admin-design-theme-value", { value: t(WEIGHT_NAMES[drawn] ?? "") }) : undefined}
        options={all.map((weight) => ({ value: String(weight), label: WEIGHTS.includes(weight) ? t(WEIGHT_NAMES[weight] ?? "") : String(weight) }))}
        onChange={(weight) => {
          props.onChange(Number(weight));
        }}
      />
    );
  }
  const hint = Number.parseFloat(props.drawn ?? "");
  return <AmountControl {...props} amount={amount} hint={Number.isNaN(hint) || type.unit !== undefined ? undefined : String(shown(Math.round(hint * (type.type === "whole" ? 1 : 1000)), amount))} />;
}

/** One of several, all in sight: a group of radio buttons drawn as one bar. */
export function Segments({ label, id, value, options, onChange, onDone, describedBy }: Omit<ControlProps<string>, "drawn" | "onClear"> & { options: readonly { value: string; label: string; icon?: ReactNode }[] }) {
  const name = useId();
  return (
    <div role="radiogroup" id={id} aria-label={label} aria-describedby={describedBy} className="design-segments">
      {options.map((option) => (
        <label key={option.value} title={option.icon === undefined ? undefined : option.label}>
          <input
            type="radio"
            className="visually-hidden"
            name={name}
            value={option.value}
            checked={option.value === value}
            onChange={() => {
              onChange(option.value);
              onDone();
            }}
          />
          <span>
            {option.icon}
            <span className={cx(option.icon !== undefined && "visually-hidden")}>{option.label}</span>
          </span>
        </label>
      ))}
    </div>
  );
}

/** One of several in a list. The empty entry is the theme's, or what a wider screen has. */
export function SelectControl({ label, id, value, options, onChange, onDone, onClear, describedBy, empty, className }: ControlProps<string> & { options: readonly { value: string; label: string; group?: string }[]; empty?: string; className?: string }) {
  const t = useT();
  const groups = [...new Set(options.map(({ group }) => group))];
  return (
    <select
      id={id}
      className={cx("input input--select", className)}
      aria-label={label}
      aria-describedby={describedBy}
      value={value ?? ""}
      onChange={(event) => {
        if (event.target.value === "") {
          onClear?.();
        } else {
          onChange(event.target.value);
        }
        onDone();
      }}
    >
      {(value === undefined || onClear !== undefined) && <option value="">{empty ?? t("admin-design-not-set")}</option>}
      {groups.map((group) => {
        const inside = options.filter((option) => option.group === group).map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ));
        return group === undefined ? inside : (
          <optgroup key={group} label={group}>
            {inside}
          </optgroup>
        );
      })}
    </select>
  );
}

/** One of the words a property takes: a bar where they fit, a list where they do not. */
export function ChoiceControl({ type, within, ...props }: ControlProps<string> & { type: Extract<ValueType, { type: "choice" }>; within: Within }) {
  const t = useT();
  const names = Object.keys(type.choices);
  const options = names.map((name) => ({ value: name, label: choiceName(t, within.key, name) }));
  if (names.length <= 6 && hasIcons(within.key, names)) {
    return <Segments {...props} options={options.map((option) => ({ ...option, icon: <ChoiceIcon property={within.key} name={option.value} /> }))} />;
  }
  // What fits in one line of the panel.
  if (names.length <= 4 && options.reduce((sum, option) => sum + option.label.length + 3, 0) <= 34) {
    return <Segments {...props} options={options} />;
  }
  return <SelectControl {...props} options={options} />;
}

const isLength = (value: unknown, key: string): boolean => typeof value === "object" && value !== null && key in value;

/** A length: a number and its unit, a named size, "automatic", or growing with the window. */
export function LengthControl({ type, within, compact = false, plain = false, ...props }: ControlProps<Length | { auto: true }> & { type: LengthType; within: Within; compact?: boolean; plain?: boolean }) {
  const t = useT();
  const { site } = useSurroundings();
  const { value, onChange, onDone, label } = props;
  /** Chosen before there is a number. */
  const [lastUnit, setLastUnit] = useState<string | null>(null);
  const number = value !== undefined && "length" in value ? value : null;
  const unit = number?.unit ?? lastUnit ?? firstUnit(type, within);
  const amount = lengthAmount(type, unit, within);
  const names = type.scale === undefined ? [] : namesOf(type.scale, site);
  const chosen = value === undefined ? `unit ${unit}` : "size" in value ? `size ${value.size}` : isLength(value, "auto") ? "auto" : isLength(value, "between") ? "between" : `unit ${unit}`;
  // "normal" is what a browser says of space nobody added.
  const drawn = props.drawn === "normal" ? "0" : /^(-?[\d.]+)px$/.exec(props.drawn ?? "")?.[1];
  const hint = unit === "px" && drawn !== undefined ? String(Math.round(Number(drawn) * 10) / 10) : undefined;
  const start = (): { length: number; unit: "px" } => number === null ? { length: hint === undefined ? Math.max(0, lengthAmount(type, "px", within).from * 1000) : Math.round(Number(hint) * 1000), unit: "px" } : { length: number.length, unit: number.unit as "px" };
  const kinds = (
    <select
      className={cx("input input--select design-unit", unit !== "px" && unit !== "percent" && "design-unit--worded")}
      aria-label={t("admin-design-unit-of", { name: label })}
      value={chosen}
      onChange={(event) => {
        const [kind, name = ""] = event.target.value.split(" ");
        if (kind === "size") {
          onChange({ size: name });
        } else if (kind === "auto") {
          onChange({ auto: true });
        } else if (kind === "between") {
          const wanted = start();
          const half = { ...wanted, length: Math.max(type.min, Math.round(wanted.length / 2)) };
          onChange({ between: [half, type.units.includes("vw") ? { length: Math.min(type.max, 4000), unit: "vw" } : wanted, wanted] });
        } else {
          setLastUnit(name);
          if (value !== undefined) {
            onChange(converted(start(), name, type, within));
          }
        }
        onDone();
      }}
    >
      {type.units.map((one) => (
        <option key={one} value={`unit ${one}`}>
          {unitName(t, one)}
        </option>
      ))}
      {names.length > 0 && (
        <optgroup label={t("admin-design-named-sizes")}>
          {names.map(({ name, title }) => (
            <option key={name} value={`size ${name}`}>
              {title ?? sizeName(t, type.scale ?? "", name)}
            </option>
          ))}
        </optgroup>
      )}
      {type.auto === true && <option value="auto">{t("admin-design-automatic")}</option>}
      {!plain && <option value="between">{t("admin-design-between")}</option>}
    </select>
  );
  const input = { ...props, value: number?.length, onChange: (length: number, gesture?: string) => { onChange({ length, unit: unit as "px" }, gesture); }, amount, hint };
  if (value !== undefined && "between" in value) {
    return (
      <div className="design-between" role="group" aria-label={label}>
        {kinds}
        {(["least", "wanted", "most"] as const).map((which, index) => (
          <div key={which} className="design-line">
            <span>{t(BETWEEN_NAMES[which] ?? which)}</span>
            <LengthControl
              type={{ ...type, auto: false }}
              within={within}
              compact
              plain
              label={t(BETWEEN_NAMES[which] ?? which)}
              value={value.between[index]}
              onDone={onDone}
              onChange={(next, gesture) => {
                onChange({ between: value.between.map((one, at) => (at === index ? (next as PlainLength) : one)) as [PlainLength, PlainLength, PlainLength] }, gesture);
              }}
            />
          </div>
        ))}
      </div>
    );
  }
  if (value !== undefined && !("length" in value)) {
    return <div className="design-amount design-amount--named">{kinds}</div>;
  }
  if (compact) {
    return (
      <div className="design-amount design-amount--compact">
        <NumberInput {...input} />
        {kinds}
      </div>
    );
  }
  return <AmountControl {...input} after={kinds} />;
}
