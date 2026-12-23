import { useEffect, useRef, useState, type ChangeEvent, type PointerEvent as ReactPointerEvent, type ReactNode, type SelectHTMLAttributes } from "react";
import { cx } from "../../lib/cx";
import { errorList } from "../../lib/errors";
import type { ValidationErrors } from "../../types/contract";
import { Button } from "../Button";
import { Field, Fieldset, type ControlProps } from "../Field";
import { entriesSent, shown, startingOf, type Earlier, type FieldSpec, type Mark, type Pair } from "./answers";
import { useDocument, useWord } from "./context";
import { Linked } from "./Linked";
import { CharacterCount, MailSuggestion } from "./Typing";
import { list, number, text, whole } from "./values";

/** Only a page with a list to search loads what searches it. */
const loadSearch = () => import("./SearchSelect");
type Search = Awaited<ReturnType<typeof loadSearch>>["SearchSelect"];

/** What every field of a form is drawn with. */
export interface FormState {
  /** Descriptions stand below the boxes: some fields are side by side. */
  hintBelow: boolean;
  id: string;
  earlier: Earlier;
  errors: ValidationErrors;
  hydrated: boolean;
  pairs: readonly Pair[];
  /** Read the answers again: an input was changed by something else than typing in it. */
  refresh: () => void;
}

/** What the browser may fill in for the reader, by what plugins usually call it (WCAG 1.3.5). */
const PURPOSES: Readonly<Record<string, string>> = {
  name: "name",
  full_name: "name",
  first_name: "given-name",
  given_name: "given-name",
  last_name: "family-name",
  family_name: "family-name",
  surname: "family-name",
  company: "organization",
  organisation: "organization",
  organization: "organization",
  address: "street-address",
  street: "street-address",
  city: "address-level2",
  town: "address-level2",
  region: "address-level1",
  postcode: "postal-code",
  postal_code: "postal-code",
  zip: "postal-code",
  country: "country-name",
};

function purpose(field: FieldSpec, admin: boolean): string {
  if (admin) {
    return "off";
  }
  if (field.kind === "email" || field.kind === "tel" || field.kind === "url") {
    return field.kind;
  }
  return (Object.hasOwn(PURPOSES, field.name) ? PURPOSES[field.name] : undefined) ?? "on";
}

const MEGABYTE = 1024 * 1024;

function FileField({ field, name, control }: { field: FieldSpec; name: string; control: ControlProps }) {
  const word = useWord();
  const files = whole(field.input.max_files ?? 1, 1, 100);
  const bytes = number(field.input.max_bytes) ?? MEGABYTE;
  // Said by the browser before a large file is sent for nothing; the server checks again.
  const check = (event: ChangeEvent<HTMLInputElement>) => {
    const chosen = Array.from(event.target.files ?? []);
    const problem =
      chosen.length > files
        ? word("file-too-many", { files })
        : chosen.some((file) => file.size > bytes)
          ? word("file-too-large", { size: Math.ceil(bytes / MEGABYTE) })
          : "";
    event.target.setCustomValidity(problem);
    if (problem !== "") {
      event.target.reportValidity();
    }
  };
  return (
    <input
      {...control}
      type="file"
      name={name}
      className="input ui-file"
      multiple={files > 1}
      accept={list(field.input.accept)
        .map((end) => `.${text(end)}`)
        .join(",")}
      onChange={check}
    />
  );
}

/** Drawn with a pointer or typed; typing is always possible, and the only way without scripts. */
function Signature({ name, control, state }: { name: string; control: ControlProps; state: FormState }) {
  const word = useWord();
  const [drawing, setDrawing] = useState(false);
  const [drawn, setDrawn] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
  const down = useRef(false);
  const { refresh } = state;
  useEffect(refresh, [drawn, drawing, refresh]);

  const at = (event: ReactPointerEvent<HTMLCanvasElement>): [number, number] => {
    const { left, top, width, height } = event.currentTarget.getBoundingClientRect();
    return [
      ((event.clientX - left) / Math.max(width, 1)) * event.currentTarget.width,
      ((event.clientY - top) / Math.max(height, 1)) * event.currentTarget.height,
    ];
  };
  const start = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const pen = event.currentTarget.getContext("2d");
    if (pen === null) {
      return;
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    down.current = true;
    pen.lineWidth = 2.5;
    pen.lineCap = "round";
    pen.lineJoin = "round";
    pen.strokeStyle = "#111";
    pen.beginPath();
    pen.moveTo(...at(event));
  };
  const move = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    const pen = down.current ? event.currentTarget.getContext("2d") : null;
    if (pen !== null) {
      pen.lineTo(...at(event));
      pen.stroke();
    }
  };
  const stop = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (down.current) {
      down.current = false;
      setDrawn(event.currentTarget.toDataURL("image/png"));
    }
  };
  const clear = () => {
    const surface = canvas.current;
    surface?.getContext("2d")?.clearRect(0, 0, surface.width, surface.height);
    setDrawn("");
  };
  if (!drawing) {
    return (
      <div className="ui-signature">
        <input {...control} type="text" name={name} className="input ui-signature__typed" autoComplete="off" placeholder={word("signature-type")} />
        {state.hydrated && (
          <Button
            variant="ghost"
            onClick={() => {
              setDrawing(true);
            }}
          >
            {word("signature-by-drawing")}
          </Button>
        )}
      </div>
    );
  }
  return (
    <div className="ui-signature">
      <input type="hidden" name={name} value={drawn} />
      {/* A picture being made; typing is the way that needs no pointer. */}
      <canvas
        id={control.id}
        ref={canvas}
        className="ui-signature__pad"
        width={600}
        height={180}
        // eslint-disable-next-line jsx-a11y/no-interactive-element-to-noninteractive-role
        role="img"
        aria-label={word("signature-draw")}
        aria-describedby={control["aria-describedby"]}
        onPointerDown={start}
        onPointerMove={move}
        onPointerUp={stop}
        onPointerCancel={stop}
      />
      <div className="form__actions">
        <Button onClick={clear}>{word("signature-clear")}</Button>
        <Button
          variant="ghost"
          onClick={() => {
            setDrawn("");
            setDrawing(false);
          }}
        >
          {word("signature-by-typing")}
        </Button>
      </div>
    </div>
  );
}

/** A content item, searched by title in the administration; elsewhere its number is asked for. */
function ItemField({ field, name, control, value, state }: { field: FieldSpec; name: string; control: ControlProps; value: string; state: FormState }) {
  const word = useWord();
  const { itemPicker: Picker } = useDocument();
  const [chosen, setChosen] = useState(value);
  const { refresh } = state;
  useEffect(refresh, [chosen, refresh]);
  if (!state.hydrated || Picker === undefined) {
    return <input {...control} type="text" name={name} className="input" defaultValue={value} autoComplete="off" placeholder={word("item-id")} />;
  }
  return (
    <>
      <input type="hidden" name={name} value={chosen} />
      <Picker targetType={text(field.input.entity_type)} targetSubtypes={[]} value={chosen} onChange={setChosen} control={control} />
    </>
  );
}

interface ControlledProps {
  name: string;
  control: ControlProps;
  value: string;
  state: FormState;
}

/** A slider that says where it stands; without scripts, which that needs, a number. */
function RangeField({ field, name, control, value, state }: ControlledProps & { field: FieldSpec }) {
  const { min, max, step } = { min: number(field.input.min) ?? 0, max: number(field.input.max) ?? 100, step: number(field.input.step) ?? 1 };
  const [chosen, setChosen] = useState(value === "" ? String(min) : value);
  const { refresh } = state;
  useEffect(refresh, [chosen, refresh]);
  if (!state.hydrated) {
    return <input {...control} type="number" className="input ui-short" name={name} min={min} max={max} step={step} defaultValue={chosen} />;
  }
  return (
    <div className="ui-range">
      <input
        {...control}
        type="range"
        name={name}
        min={min}
        max={max}
        step={step}
        value={chosen}
        onChange={(event) => {
          setChosen(event.target.value);
        }}
      />
      <output htmlFor={control.id}>{chosen}</output>
    </div>
  );
}

const EXAMPLE = "#1a2b3c";
const COLOUR = /^#[0-9a-f]{6}$/;

/** A colour as text, so that it can be left out and typed; with scripts also chosen. */
function ColourField({ name, control, value, state }: ControlledProps) {
  const word = useWord();
  const [chosen, setChosen] = useState(value);
  const { refresh } = state;
  useEffect(refresh, [chosen, refresh]);
  return (
    <div className="ui-colour">
      <input
        {...control}
        type="text"
        name={name}
        className="input ui-short"
        pattern="#[0-9a-f]{6}"
        maxLength={7}
        placeholder={EXAMPLE}
        autoComplete="off"
        spellCheck={false}
        value={chosen}
        onChange={(event) => {
          setChosen(event.target.value.toLowerCase());
        }}
      />
      {state.hydrated && (
        <input
          type="color"
          aria-label={word("colour-choose")}
          value={COLOUR.test(chosen) ? chosen : "#000000"}
          onChange={(event) => {
            setChosen(event.target.value);
          }}
        />
      )}
    </div>
  );
}

/** What the browser checks `mask` with; the server decides (`fits_mask` of the SDK). */
export const maskPattern = (mask: string): string =>
  Array.from(mask, (each) => (each === "9" ? "[0-9]" : each === "a" ? "\\p{L}" : each === "*" ? "[\\p{L}\\p{N}]" : each.replace(/[/.()+]/, "\\$&"))).join("");

/** Beside the words of an option, which say what it is: never read out. */
function MarkView({ mark }: { mark: Mark | undefined }) {
  if (mark === undefined) {
    return null;
  }
  if (mark.picture !== null) {
    return <img className="ui-choice__picture" src={mark.picture} alt="" loading="lazy" />;
  }
  return mark.lines === "" ? null : (
    <svg className="ui-choice__icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={mark.lines} />
    </svg>
  );
}

/** A select, or, once its script is there, a box that finds the options by typing. */
function SelectField({ field, name, control, value, required, state, common }: ControlledProps & { field: FieldSpec; required: boolean; common: SelectHTMLAttributes<HTMLSelectElement> }) {
  const word = useWord();
  const [Search, setSearch] = useState<Search | null>(null);
  const [now, setNow] = useState(value);
  const { searchable } = field;
  const { id } = control;
  useEffect(() => {
    let here = searchable;
    if (searchable) {
      // Without it the select is there.
      loadSearch().then(
        ({ SearchSelect }) => {
          if (here) {
            // What was chosen in the select before this was there stays chosen.
            const select = document.getElementById(id);
            if (select instanceof HTMLSelectElement) {
              setNow(select.value);
            }
            setSearch(() => SearchSelect);
          }
        },
        () => undefined,
      );
    }
    return () => {
      here = false;
    };
  }, [searchable, id]);
  if (Search !== null) {
    return <Search name={name} control={control} label={field.label} options={field.options} value={now} empty={required ? undefined : word("select")} onChosen={state.refresh} />;
  }
  return (
    <select
      {...common}
      className="input input--select"
      defaultValue={value}
      onChange={(event) => {
        setNow(event.target.value);
      }}
    >
      {!required && <option value="">{word("select")}</option>}
      {field.options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </select>
  );
}

function Choices({
  field,
  name,
  id,
  values,
  type,
  required,
  describedBy,
  invalid,
}: {
  field: FieldSpec;
  name: string;
  id: string;
  values: readonly string[];
  type: "radio" | "checkbox";
  required: boolean;
  describedBy?: string;
  invalid: boolean;
}) {
  return (
    <div className={cx("ui-choices", field.layout.arrange !== "" && `ui-choices--${field.layout.arrange}`)}>
      {field.options.map((option, index) => (
        <label key={option.value} className="ui-choice">
          <input
            id={`${id}-${String(index)}`}
            type={type}
            name={name}
            value={option.value}
            defaultChecked={values.includes(option.value)}
            required={type === "radio" && required}
            aria-describedby={describedBy}
            aria-invalid={invalid ? true : undefined}
          />
          <MarkView mark={field.marks.get(option.value)} />
          <span>{option.label}</span>
        </label>
      ))}
    </div>
  );
}

function Stars({ name, id, max, values, required }: { name: string; id: string; max: number; values: readonly string[]; required: boolean }) {
  const word = useWord();
  return (
    <div className="ui-stars-input">
      {Array.from({ length: max }, (_, index) => String(index + 1)).map((stars) => (
        <label key={stars} className="ui-stars-input__star">
          <input
            id={`${id}-${stars}`}
            type="radio"
            name={name}
            value={stars}
            defaultChecked={values.includes(stars)}
            required={required}
            aria-label={word("stars", { value: stars, max })}
          />
          <span aria-hidden="true">{stars} ★</span>
        </label>
      ))}
    </div>
  );
}

/**
 * Fields, each with its share of the row. Only fields that ask for one are put in a grid: every other
 * form is drawn as ever.
 */
const inGrid = (fields: readonly FieldSpec[]) => fields.some(({ layout }) => layout.width !== "" || layout.size !== "");

/** Whether some of `fields` stand side by side. */
export const inRows = (fields: readonly FieldSpec[]): boolean => fields.some(({ layout }) => layout.width !== "");

export function Placed({ fields, shown: isShown, draw }: { fields: readonly FieldSpec[]; shown: (field: FieldSpec) => boolean; draw: (field: FieldSpec) => ReactNode }): ReactNode {
  if (!inGrid(fields)) {
    return fields.map(draw);
  }
  return (
    <>
      {fields.filter((field) => field.kind === "hidden").map(draw)}
      <div className="ui-fields">
        {fields
          .filter((field) => field.kind !== "hidden")
          .map((field) => (
            <div
              key={field.name}
              hidden={!isShown(field)}
              className={cx("ui-fields__part", field.layout.width !== "" && `ui-fields__part--${field.layout.width.replace("_", "-")}`, field.layout.size !== "" && `ui-fields__part--${field.layout.size}`)}
            >
              {draw(field)}
            </div>
          ))}
      </div>
    </>
  );
}

/** The same fields several times. Without scripts, a few empty entries are ready to be used. */
function Repeated({ field, id, state, errors, note }: { field: FieldSpec; id: string; state: FormState; errors: string[]; note: string }) {
  const word = useWord();
  const max = whole(field.input.max, 1, 50);
  const min = whole(field.input.min ?? 0, 0, max);
  const sent = entriesSent(state.earlier, field.name);
  // Each entry keeps the number it began with (what was sent before belongs to it); its place in
  // the list is the number it is sent under.
  const [entries, setEntries] = useState<number[]>(() => Array.from({ length: Math.min(max, Math.max(min, sent)) }, (_, at) => at));
  const { refresh, hydrated } = state;
  useEffect(refresh, [entries, refresh]);
  const rows = hydrated ? entries : Array.from({ length: Math.min(max, Math.max(min, sent, 3)) }, (_, at) => at);
  const description = [field.description, note, hydrated || rows.length <= min ? "" : word("entry-optional")].filter(Boolean).join(" ");
  return (
    <Fieldset id={id} legend={field.label} description={description} errors={errors} className="ui-repeat">
      {rows.map((origin, place) => {
        const prefix = `${field.name}.${String(place)}.`;
        const inside = state.pairs.filter(([name]) => name.startsWith(prefix)).map(([name, value]) => [name.slice(prefix.length), value] as const);
        const { names } = shown(field.fields, inside);
        return (
          <fieldset key={origin} className="ui-repeat__entry">
            <legend>{word("entry", { number: place + 1 })}</legend>
            <Placed
              fields={field.fields}
              shown={(inner) => !hydrated || names.has(inner.name)}
              draw={(inner) => (
                <FieldView
                  key={inner.name}
                  field={hydrated || place < min ? inner : { ...inner, required: false }}
                  name={`${prefix}${inner.name}`}
                  origin={`${field.name}.${String(origin)}.${inner.name}`}
                  state={state}
                  visible={names.has(inner.name)}
                />
              )}
            />
            {hydrated && rows.length > min && (
              <Button
                variant="ghost"
                className="ui-repeat__remove"
                onClick={() => {
                  setEntries(entries.filter((entry) => entry !== origin));
                }}
              >
                {word("entry-remove", { number: place + 1 })}
              </Button>
            )}
          </fieldset>
        );
      })}
      {hydrated && rows.length < max && (
        <Button
          className="ui-repeat__add"
          onClick={() => {
            setEntries([...entries, Math.max(-1, ...entries) + 1]);
          }}
        >
          {word("entry-add")}
        </Button>
      )}
    </Fieldset>
  );
}

export interface FieldViewProps {
  field: FieldSpec;
  /** The name it is sent under. */
  name: string;
  /** The name what was sent before is kept under, when that differs (a moved entry). */
  origin?: string;
  state: FormState;
  visible: boolean;
}

/** One field: its label, help, errors and control, by kind. */
export function FieldView({ field, name, origin = name, state, visible }: FieldViewProps): ReactNode {
  const word = useWord();
  const { admin } = useDocument();
  const { earlier, hydrated } = state;
  if (field.kind === "hidden") {
    return <input type="hidden" name={name} value={text(field.input.value)} />;
  }
  if (field.kind === "connection") {
    // Nothing is sent for it; who signs in where is kept with the plugin's settings.
    return (
      <p className="ui-connection">
        <strong>{field.label}</strong> {field.description} {word("connection", { name: text(field.input.connection) })}
      </p>
    );
  }
  const conditional = field.conditions.length > 0;
  if (field.kind === "note") {
    return (
      <div className="ui-note" hidden={conditional && hydrated && !visible}>
        {field.label !== "" && <p className="ui-note__title">{field.label}</p>}
        <p className="prewrap">
          <Linked text={field.description} links={field.links} />
        </p>
      </div>
    );
  }
  const id = `${state.id}-${name.replaceAll(".", "-")}`;
  const values = startingOf(field, earlier, origin);
  const value = values[0] ?? "";
  const errors = errorList(state.errors, name);
  // Without scripts every field is shown, so one that may not apply cannot be demanded.
  const required = field.required && (hydrated || !conditional);
  const note = conditional && !hydrated ? word("conditional") : "";
  const max = whole(field.input.max_files ?? 1, 1, 100);
  const about =
    field.kind === "file"
      ? word(max > 1 ? "file-many" : "file-one", {
          files: max,
          size: Math.max(1, Math.ceil((number(field.input.max_bytes) ?? 0) / MEGABYTE)),
          types: list(field.input.accept).map(text).join(", "),
        })
      : field.kind === "masked"
        ? word("masked", { mask: text(field.input.mask) })
        : field.kind === "account"
          ? word("account-id")
          : "";
  const words = [field.description, about, note].filter(Boolean).join(" ");
  // A tick's links are where its label says them first.
  const inLabel = field.kind === "checkbox" ? field.links.filter((link) => field.label.includes(link.text)) : [];
  const links = field.links.filter((link) => !inLabel.includes(link));
  const description = words === "" ? undefined : links.length === 0 ? words : <Linked text={words} links={links} />;
  const describedBy = [description === undefined ? "" : `${id}-description`, errors.length > 0 ? `${id}-error` : ""].filter(Boolean).join(" ") || undefined;
  let drawn: ReactNode;
  switch (field.kind) {
    case "repeat":
      drawn = <Repeated field={field} id={id} state={state} errors={errors} note={note} />;
      break;
    case "checkbox":
      drawn = (
        <div className={cx("field", "field--checkbox", errors.length > 0 && "field--invalid")}>
          <div className="field__check">
            <input
              id={id}
              type="checkbox"
              name={name}
              value="true"
              defaultChecked={value === "true"}
              required={required}
              aria-describedby={describedBy}
              aria-invalid={errors.length > 0 ? true : undefined}
            />
            <label htmlFor={id} className={cx("field__label", required && "field__label--required")}>
              <Linked text={field.label} links={inLabel} />
            </label>
          </div>
          {description !== undefined && (
            <p id={`${id}-description`} className="field__description">
              {description}
            </p>
          )}
          {errors.length > 0 && (
            <div id={`${id}-error`} className="field__errors">
              {errors.map((message) => (
                <p key={message}>{message}</p>
              ))}
            </div>
          )}
        </div>
      );
      break;
    case "radio":
    case "checkboxes":
    case "rating":
      drawn = (
        <Fieldset id={id} legend={field.label} description={description} errors={errors} required={required} labelHidden={field.layout.labelHidden} hintBelow={state.hintBelow} className="ui-group">
          {field.kind === "rating" ? (
            <Stars name={name} id={id} max={whole(field.input.max ?? 5, 1, 10)} values={values} required={required} />
          ) : (
            <Choices
              field={field}
              name={name}
              id={id}
              values={values}
              type={field.kind === "radio" ? "radio" : "checkbox"}
              required={required}
              describedBy={describedBy}
              invalid={errors.length > 0}
            />
          )}
        </Fieldset>
      );
      break;
    default:
      drawn = (
        <Field id={id} label={field.label} description={description} errors={errors} required={required} labelHidden={field.layout.labelHidden} hintBelow={state.hintBelow}>
          {(control) => {
            const common = { ...control, name, autoComplete: purpose(field, admin), className: "input", placeholder: text(field.placeholder) || undefined, readOnly: field.readonly || undefined };
            const { input } = field;
            const typed = state.pairs.find(([of]) => of === name)?.[1] ?? value;
            const counted = field.count && hydrated ? <CharacterCount value={typed} max={number(input.max_length)} /> : null;
            switch (field.kind) {
              case "textarea":
                return (
                  <>
                    <textarea {...common} className="input input--textarea" rows={5} defaultValue={value} />
                    {counted}
                  </>
                );
              case "number":
                return (
                  <input
                    {...common}
                    className="input input--number"
                    type="number"
                    step={field.step ?? "any"}
                    inputMode={field.step !== undefined && Number.isInteger(field.step) && Number.isInteger(number(input.min) ?? 0) ? "numeric" : "decimal"}
                    min={number(input.min)}
                    max={number(input.max)}
                    defaultValue={value}
                  />
                );
              case "select":
                return <SelectField field={field} name={name} control={control} value={value} required={required} state={state} common={common} />;
              case "date":
                return (
                  <input {...common} className="input ui-short" type="date" min={text(input.min) || undefined} max={text(input.max) || undefined} defaultValue={value} />
                );
              case "time":
                return <input {...common} className="input ui-short" type="time" defaultValue={value} />;
              case "datetime":
                return <input {...common} className="input ui-short" type="datetime-local" defaultValue={value} />;
              case "file":
                return <FileField field={field} name={name} control={control} />;
              case "signature":
                return <Signature name={name} control={control} state={state} />;
              case "item":
                return <ItemField field={field} name={name} control={control} value={value} state={state} />;
              case "email":
                return (
                  <>
                    <input {...common} type="email" defaultValue={value} />
                    {field.suggest && hydrated && <MailSuggestion value={typed} id={id} onTaken={state.refresh} />}
                  </>
                );
              case "url":
              case "tel":
                return <input {...common} type={field.kind} defaultValue={value} />;
              case "range":
                return <RangeField field={field} name={name} control={control} value={value} state={state} />;
              case "colour":
                return <ColourField name={name} control={control} value={value} state={state} />;
              case "masked":
                return <input {...common} type="text" maxLength={text(input.mask).length} pattern={maskPattern(text(input.mask))} defaultValue={value} />;
              case "account":
                return <input {...common} type="text" autoComplete="off" spellCheck={false} defaultValue={value} />;
              default:
                return (
                  <>
                    <input {...common} type="text" maxLength={number(input.max_length)} defaultValue={value} />
                    {counted}
                  </>
                );
            }
          }}
        </Field>
      );
  }
  // Kept with what was typed, but neither sent nor checked, while its conditions do not hold.
  return conditional && hydrated ? (
    <fieldset className="ui-conditional" hidden={!visible} disabled={!visible}>
      {drawn}
    </fieldset>
  ) : (
    drawn
  );
}
