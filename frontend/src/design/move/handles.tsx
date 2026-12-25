/**
 * Controls that are dragged, each with a number field that says and sets the same (section 7 and
 * criterion 2.5.7): a slider, the stops of a gradient, a point of a picture. A drag is one step of
 * undo: `onChange` gets a `gesture` while the pointer is down, and `onDone` is called at its end.
 * The inspector builds its controls from these.
 */
import { useId, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useT } from "../../hooks/useMessages";

export interface Changing<T> {
  value: T;
  onChange: (value: T, gesture?: string) => void;
  /** The drag is over: the next change is a step of its own. */
  onDone?: () => void;
}

const within = (value: number, least: number, most: number) => Math.min(most, Math.max(least, Math.round(value)));

/** A whole number in its own field, held to its bounds once it is left. */
export function NumberField({ label, unit, least, most, value, onChange }: Changing<number> & { label: string; unit?: string; least: number; most: number }) {
  /** What is in the field while it is typed: "4" on the way to "40" may be less than the least. */
  const [typed, setTyped] = useState<string | null>(null);
  const allowed = (text: string) => text !== "" && Number.isInteger(Number(text)) && Number(text) >= least && Number(text) <= most;
  return (
    <span className="design-number">
      <input
        type="number"
        className="input"
        aria-label={label}
        min={least}
        max={most}
        step={1}
        value={typed !== null && (!allowed(typed) || Number(typed) === value) ? typed : value}
        onChange={(event) => {
          const text = event.target.value;
          setTyped(text);
          if (allowed(text)) {
            onChange(Number(text));
          }
        }}
        onBlur={() => {
          if (typed !== null && typed !== "" && !allowed(typed)) {
            onChange(within(Number(typed), least, most));
          }
          setTyped(null);
        }}
      />
      {unit !== undefined && <span aria-hidden="true">{unit}</span>}
    </span>
  );
}

/** A slider and its number. */
export function SliderField({ label, unit, least, most, value, onChange, onDone }: Changing<number> & { label: string; unit?: string; least: number; most: number }) {
  const t = useT();
  const id = useId();
  const gesture = useRef<string | undefined>(undefined);
  return (
    <div className="design-field">
      <label htmlFor={id}>{label}</label>
      <div className="design-field__row">
        <input
          id={id}
          type="range"
          min={least}
          max={most}
          step={1}
          value={value}
          onPointerDown={(event) => {
            gesture.current = `slider ${event.timeStamp}`;
          }}
          onPointerUp={() => {
            gesture.current = undefined;
            onDone?.();
          }}
          onChange={(event) => {
            onChange(Number(event.target.value), gesture.current);
          }}
        />
        <NumberField label={t("admin-design-number-of", { name: label })} unit={unit} least={least} most={most} value={value} onChange={onChange} />
      </div>
    </div>
  );
}

/** The pointer kept by a handle: where it is over `track`, from 0 to 1 each way. */
function dragOver(event: PointerEvent<HTMLElement>, track: HTMLElement | null, move: (x: number, y: number, gesture: string) => void, done: (() => void) | undefined) {
  if (track === null || event.button !== 0) {
    return;
  }
  const handle = event.currentTarget;
  const box = track.getBoundingClientRect();
  const gesture = `handle ${event.timeStamp}`;
  handle.setPointerCapture(event.pointerId);
  const onMove = (now: globalThis.PointerEvent) => {
    move((now.clientX - box.left) / box.width, (now.clientY - box.top) / box.height, gesture);
  };
  const end = () => {
    handle.removeEventListener("pointermove", onMove);
    handle.removeEventListener("pointerup", end);
    handle.removeEventListener("pointercancel", end);
    done?.();
  };
  handle.addEventListener("pointermove", onMove);
  handle.addEventListener("pointerup", end);
  handle.addEventListener("pointercancel", end);
}

/** Per cent after an arrow key, or `null` for another key. */
function stepped(event: KeyboardEvent, value: number, more: readonly string[], less: readonly string[]): number | null {
  const step = event.shiftKey ? 10 : 1;
  if (more.includes(event.key)) {
    return within(value + step, 0, 100);
  }
  if (less.includes(event.key)) {
    return within(value - step, 0, 100);
  }
  return event.key === "Home" ? 0 : event.key === "End" ? 100 : null;
}

/** The places of a gradient's stops, in whole per cent. */
export function StopsField({ value, colours, onChange, onDone }: Changing<readonly number[]> & { colours: readonly string[] }) {
  const t = useT();
  const track = useRef<HTMLDivElement>(null);
  const set = (index: number, at: number, gesture?: string) => {
    onChange(
      value.map((now, other) => (other === index ? within(at, 0, 100) : now)),
      gesture,
    );
  };
  const draw = (element: HTMLElement | null, at: number, colour: string) => {
    // Through the style object: a style attribute would be refused.
    element?.style.setProperty("left", `${at}%`);
    element?.style.setProperty("background-color", colour);
  };
  return (
    <div className="design-field" role="group" aria-label={t("admin-design-stops")}>
      <span className="design-field__label">{t("admin-design-stops")}</span>
      <div
        className="design-stops"
        ref={(element) => {
          track.current = element;
          element?.style.setProperty("background-image", `linear-gradient(90deg, ${value.map((at, index) => `${colours[index] ?? "#000"} ${at}%`).join(", ")})`);
        }}
      >
        {value.map((at, index) => (
          <div
            key={index}
            className="design-handle"
            role="slider"
            tabIndex={0}
            aria-label={t("admin-design-stop", { number: index + 1 })}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={at}
            aria-valuetext={t("admin-design-percent", { value: at })}
            ref={(element) => {
              draw(element, at, colours[index] ?? "#000");
            }}
            onPointerDown={(event) => {
              dragOver(
                event,
                track.current,
                (x, _, gesture) => {
                  set(index, x * 100, gesture);
                },
                onDone,
              );
            }}
            onKeyDown={(event) => {
              const next = stepped(event, at, ["ArrowRight", "ArrowUp"], ["ArrowLeft", "ArrowDown"]);
              if (next !== null) {
                event.preventDefault();
                set(index, next);
              }
            }}
          />
        ))}
      </div>
      <div className="design-field__row">
        {value.map((at, index) => (
          <NumberField
            key={index}
            label={t("admin-design-number-of", { name: t("admin-design-stop", { number: index + 1 }) })}
            unit="%"
            least={0}
            most={100}
            value={at}
            onChange={(next) => {
              set(index, next);
            }}
          />
        ))}
      </div>
    </div>
  );
}

/** A point of a picture that stays in sight when it is cut, in whole per cent. */
export function PointField({ label, value, onChange, onDone }: Changing<{ x: number; y: number }> & { label: string }) {
  const t = useT();
  const pad = useRef<HTMLDivElement>(null);
  const { x, y } = value;
  return (
    <div className="design-field" role="group" aria-label={label}>
      <span className="design-field__label">{label}</span>
      <div className="design-point" ref={pad}>
        <div
          className="design-handle"
          role="slider"
          tabIndex={0}
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={x}
          aria-valuetext={t("admin-design-point-value", { x, y })}
          ref={(element) => {
            element?.style.setProperty("left", `${x}%`);
            element?.style.setProperty("top", `${y}%`);
          }}
          onPointerDown={(event) => {
            dragOver(
              event,
              pad.current,
              (across, down, gesture) => {
                onChange({ x: within(across * 100, 0, 100), y: within(down * 100, 0, 100) }, gesture);
              },
              onDone,
            );
          }}
          onKeyDown={(event) => {
            const across = event.key === "ArrowUp" || event.key === "ArrowDown" ? null : stepped(event, x, ["ArrowRight"], ["ArrowLeft"]);
            const down = across === null ? stepped(event, y, ["ArrowDown"], ["ArrowUp"]) : null;
            if (across !== null || down !== null) {
              event.preventDefault();
              onChange({ x: across ?? x, y: down ?? y });
            }
          }}
        />
      </div>
      <div className="design-field__row">
        <NumberField label={t("admin-design-across")} unit="%" least={0} most={100} value={x} onChange={(next) => { onChange({ x: next, y }); }} />
        <NumberField label={t("admin-design-down")} unit="%" least={0} most={100} value={y} onChange={(next) => { onChange({ x, y: next }); }} />
      </div>
    </div>
  );
}
