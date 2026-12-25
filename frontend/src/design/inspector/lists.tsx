/** Content that is a list or has more than one part: pictures, places, rows, a video, a countdown. */
import { useId, useRef, useState, type ReactNode } from "react";
import { Button } from "../../components/Button";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { Colour, DesignedPart, Draws, EntryPart, SmallPicture } from "../../types/design";
import { AmountControl, NumberInput, SelectControl } from "../controls/basic";
import { ColourControl } from "../controls/ColourControl";
import { useSurroundings } from "../controls/surroundings";
import { without } from "../controls/types";
import { choiceName, deviceName } from "../controls/words";
import { TABLE_COLUMNS, TABLE_ROWS } from "../clipboard/limits";
import { TABLE } from "../compile/compile";
import { FileDialog } from "../library/FileDialog";
import { FileField, IconField } from "../library/fields";
import { fileUrl, smallUrl } from "../library/files";
import { knownFile } from "../library/pages";
import { useDesignStore } from "../store/hooks";
import { LinkField } from "./Fields";
import { outsideAddress, outsideOf } from "./video";

type Of<Kind extends DesignedPart["kind"]> = Extract<DesignedPart, { kind: Kind }>;
export type Picture = Of<"gallery">["items"][number];
export type Side = Of<"compare">["before"];
export type MapPlace = Of<"map">["places"][number];
export type Cells = Of<"table">["rows"];
export type ChartRow = Of<"chart">["rows"][number];
export type IconEntry = Of<"icon_list">["items"][number];
export type VideoSource = Of<"video">["source"];
export type Unit = Of<"countdown">["units"][number];
export type Then = Of<"countdown">["then"];

interface ListProps<Value> {
  value: Value;
  label: string;
  set: (value: Value, gesture?: string) => void;
  done: () => void;
}

const MOST = TABLE.limits.items ?? 50;

/** Rows that can be put in another order and taken away. `least` stay. */
function Rows<Row>({ rows, least, label, nameOf, set, done, children }: { rows: readonly Row[]; least: number; label: string; nameOf: (row: Row, index: number) => string; set: (rows: Row[]) => void; done: () => void; children: (row: Row, index: number) => ReactNode }) {
  const t = useT();
  const list = useRef<HTMLOListElement>(null);
  // What is open in a row goes with it when it is moved. Rows without an id have one here: those there at first,
  // and after each change of the list those that are new since, which `batch` tells from all before.
  const [{ batch, given }, setKeys] = useState<{ batch: number; given: readonly string[] }>({ batch: 0, given: [] });
  const keys = rows.map((row, index) => (typeof row === "object" && row !== null && "id" in row ? String(row.id) : (given[index] ?? `${batch} ${index}`)));
  const change = (next: Row[], nextKeys: string[]) => {
    setKeys({ batch: batch + 1, given: nextKeys });
    set(next);
    done();
  };
  const move = (from: number, to: number, way: string) => {
    const moved = <Item,>(list: readonly Item[]) => {
      const next = [...list];
      next.splice(to, 0, ...next.splice(from, 1));
      return next;
    };
    change(moved(rows), moved(keys));
    // Focus stays on what was moved; at an end its other button takes it.
    requestAnimationFrame(() => {
      const row = list.current?.children[to];
      (row?.querySelector<HTMLElement>(`[data-way="${way}"]:not(:disabled)`) ?? row?.querySelector<HTMLElement>("[data-way]:not(:disabled)"))?.focus();
    });
  };
  return (
    <ol ref={list} className="design-rows" aria-label={label}>
      {rows.map((row, index) => {
        const name = nameOf(row, index);
        return (
          <li key={keys[index]}>
            {children(row, index)}
            <div className="design-rows__tools">
              <button type="button" className="design-mini" data-way="up" aria-label={t("admin-design-item-up", { name })} disabled={index === 0} onClick={() => { move(index, index - 1, "up"); }}>
                ↑
              </button>
              <button type="button" className="design-mini" data-way="down" aria-label={t("admin-design-item-down", { name })} disabled={index === rows.length - 1} onClick={() => { move(index, index + 1, "down"); }}>
                ↓
              </button>
              <button type="button" className="design-mini" aria-label={t("admin-design-remove-named", { name })} disabled={rows.length <= least} onClick={() => { change(rows.filter((_, at) => at !== index), keys.filter((_, at) => at !== index)); }}>
                ×
              </button>
            </div>
          </li>
        );
      })}
    </ol>
  );
}

/** Said under the description of a picture while it is empty, and the attributes of its input that go with it. */
export function useMissingWords(id: string, value: string | undefined) {
  const t = useT();
  const missing = value?.trim() === "";
  return {
    invalid: missing ? { "aria-invalid": true, "aria-describedby": `${id}-missing` } : {},
    note: missing && <p id={`${id}-missing`} className="design-missing">{t("admin-design-picture-says-missing")}</p>,
  };
}

/** What a picture shows. */
function PictureWords({ value, onChange, done }: { value: string; onChange: (value: string) => void; done: () => void }) {
  const t = useT();
  const id = useId();
  const { invalid, note } = useMissingWords(id, value);
  return (
    <div className="design-field">
      <label htmlFor={id}>{t("admin-design-picture-says")}</label>
      <input id={id} className="input" maxLength={512} value={value} {...invalid} onChange={(event) => { onChange(event.target.value); }} onBlur={done} />
      {note}
    </div>
  );
}

/** A text of a row, with its name above it. */
function TextLine({ name, value, onChange, done, help }: { name: string; value: string; onChange: (value: string) => void; done: () => void; help?: string }) {
  const id = useId();
  return (
    <div className="design-field">
      <label htmlFor={id}>{name}</label>
      <input id={id} className="input" maxLength={512} value={value} aria-describedby={help === undefined ? undefined : `${id}-help`} onChange={(event) => { onChange(event.target.value); }} onBlur={done} />
      {help !== undefined && <p id={`${id}-help`} className="design-note">{help}</p>}
    </div>
  );
}

const replaced = <Row,>(rows: readonly Row[], index: number, row: Row) => rows.map((one, at) => (at === index ? row : one));

export function PicturesField({ value, label, set, done }: ListProps<Picture[]>) {
  const t = useT();
  const store = useDesignStore();
  const [open, setOpen] = useState(false);
  return (
    <>
      {value.length > 0 && (
        <Rows rows={value} least={1} label={label} set={set} done={done} nameOf={(picture, index) => (picture.alt.trim() === "" ? t("admin-design-numbered", { name: t("admin-design-kind-image"), number: index + 1 }) : picture.alt)}>
          {(picture, index) => {
            const known = knownFile(picture.file);
            const { caption } = picture;
            // One with marks or links in it is kept as it is: this field would lose them.
            const isPlain = caption === undefined || caption.every((run) => Object.keys(run).every((key) => key === "text"));
            return (
              <>
                <img src={known === undefined ? fileUrl(picture.file) : smallUrl(known)} alt="" />
                <PictureWords value={picture.alt} done={done} onChange={(alt) => { set(replaced(value, index, { ...picture, alt })); }} />
                {isPlain && <TextLine name={t("admin-design-picture-caption")} value={(caption ?? []).map(({ text }) => text).join("")} done={done} onChange={(text) => { set(replaced(value, index, text === "" ? without(picture, "caption") : { ...picture, caption: [{ text }] })); }} />}
              </>
            );
          }}
        </Rows>
      )}
      <Button className="design-small" aria-haspopup="dialog" disabled={value.length >= MOST} onClick={() => { setOpen(true); }}>
        {t("admin-design-pictures-add")}
      </Button>
      {open && (
        <FileDialog
          several
          use="image"
          title={t("admin-design-pictures-add")}
          onClose={() => { setOpen(false); }}
          onChoose={(files) => {
            setOpen(false);
            const newId = store.ids();
            set([...value, ...files.map((file) => ({ id: newId(), file: file.id, alt: "" }))].slice(0, MOST));
            done();
          }}
        />
      )}
    </>
  );
}

/** The entries of an icon list. Their words are written on the page too, where they may have marks and links. */
export function EntriesField({ value, label, set, done }: ListProps<IconEntry[]>) {
  const t = useT();
  const store = useDesignStore();
  const nameOf = (entry: IconEntry, index: number) => entry.text.map(({ text }) => text).join("").trim() || t("admin-design-numbered", { name: t("admin-design-kind-icon-list"), number: index + 1 });
  return (
    <>
      <Rows rows={value} least={1} label={label} set={set} done={done} nameOf={nameOf}>
        {(entry, index) => (
          <>
            <IconField label={t("admin-design-icon-of", { name: nameOf(entry, index) })} value={entry.icon} onChange={(icon) => { set(replaced(value, index, { ...entry, icon })); done(); }} onClear={() => { set(replaced(value, index, without(entry, "icon"))); done(); }} />
            {/* One with marks or links in it is kept as it is: this field would lose them. */}
            {entry.text.every((run) => Object.keys(run).every((key) => key === "text")) ? <TextLine name={t("admin-design-field-text")} value={entry.text.map(({ text }) => text).join("")} done={done} onChange={(text) => { set(replaced(value, index, { ...entry, text: text === "" ? [] : [{ text }] })); }} /> : <p className="design-note">{nameOf(entry, index)}</p>}
          </>
        )}
      </Rows>
      <Button className="design-small" disabled={value.length >= MOST} onClick={() => { set([...value, { id: store.ids()(), icon: { name: "check" }, text: [{ text: t("admin-design-new-item", { number: value.length + 1 }) }] }]); done(); }}>
        {t("admin-design-add-item")}
      </Button>
    </>
  );
}

const wordsIn = (cell: Cells[number][number] | undefined) => (cell ?? []).map(({ text }) => text).join("").trim();

/** The rows and the columns of a table: their order and how many. What is in them is written on the page. */
export function CellsField({ value, set, done }: ListProps<Cells>) {
  const t = useT();
  const columns = (value[0] ?? []).map((_, at) => value.map((row) => row[at] ?? []));
  const turned = (next: Cells): Cells => value.map((_, at) => next.map((column) => column[at] ?? []));
  const lines = (lines: Cells, label: string, one: (number: number) => string, add: string, most: number, across: number, change: (next: Cells) => void) => (
    <div className="design-field">
      <span className="design-field__label" aria-hidden="true">{label}</span>
      <Rows rows={lines} least={1} label={label} set={change} done={done} nameOf={(line, index) => wordsIn(line[0]) || one(index + 1)}>
        {(line, index) => <span className="design-rows__name">{wordsIn(line[0]) || one(index + 1)}</span>}
      </Rows>
      <Button className="design-small" disabled={lines.length >= most} onClick={() => { change([...lines, Array.from({ length: across }, () => [])]); done(); }}>
        {t(add)}
      </Button>
    </div>
  );
  return (
    <>
      {lines(value, t("admin-design-field-rows"), (number) => t("admin-design-table-row", { number }), "admin-design-add-row", TABLE_ROWS, columns.length, set)}
      {lines(columns, t("admin-design-table-columns"), (number) => t("admin-design-column", { number }), "admin-design-add-column", TABLE_COLUMNS, value.length, (next) => { set(turned(next)); })}
      <p className="design-note">{t("admin-design-table-help")}</p>
    </>
  );
}

export function SideField({ value, label, set, done }: ListProps<Side>) {
  const t = useT();
  return (
    <div className="design-record" role="group" aria-label={label}>
      <FileField use="image" label={t("admin-design-kind-image")} value={value.file} onChange={(file) => { set({ ...value, file }); done(); }} />
      <PictureWords value={value.alt} done={done} onChange={(alt) => { set({ ...value, alt }); }} />
      <TextLine name={t("admin-design-side-word")} value={value.label} done={done} onChange={(word) => { set({ ...value, label: word }); }} />
    </div>
  );
}

/** Another picture on one of the site's smaller screens and those narrower. */
export function SmallField({ value, label, set, done }: Omit<ListProps<SmallPicture>, "value" | "set"> & { value: SmallPicture | undefined; set: (value: SmallPicture | undefined) => void }) {
  const t = useT();
  const id = useId();
  const { site } = useSurroundings();
  const narrow = (site.devices.length === 0 ? TABLE.devices : site.devices).filter(({ max }) => max !== undefined).sort((a, b) => (a.max ?? 0) - (b.max ?? 0));
  const names = narrow.map(({ name }) => name);
  const [first] = names;
  if (first === undefined && value === undefined) {
    return <p className="design-note">{t("admin-design-small-none")}</p>;
  }
  return (
    <div className="design-record">
      <FileField
        use="image"
        label={label}
        value={value?.file ?? ""}
        onChange={(file) => { set({ file, on: value?.on ?? first ?? "" }); done(); }}
        onClear={() => { set(undefined); done(); }}
      />
      {value !== undefined && (
        <div className="design-field">
          <label htmlFor={id}>{t("admin-design-small-on")}</label>
          <SelectControl id={id} label={t("admin-design-small-on")} value={value.on} options={[...new Set([...names, value.on])].map((name) => ({ value: name, label: deviceName(t, name) }))} onChange={(on) => { set({ ...value, on }); }} onDone={done} />
        </div>
      )}
    </div>
  );
}

const DRAWS_WHEN = ["seen", "load", "hover", "scroll"] as const;
const DRAWS_FILLED = ["before", "after"] as const;
const DRAWS_TIME = { factor: 1000, sign: "s", step: 0.1, least: 0.1, most: (TABLE.limits.motion_ms ?? 0) / 1000, from: 0.1, to: 3 };

/** Whether and how the lines of an icon are drawn. */
export function DrawsField({ value, label, set, done }: Omit<ListProps<Draws>, "value" | "set"> & { value: Draws | undefined; set: (value: Draws | undefined, gesture?: string) => void }) {
  const t = useT();
  const id = useId();
  const now = (next: Draws | undefined) => {
    set(next);
    done();
  };
  return (
    <>
      <div className="design-field" data-field="draws">
        <label htmlFor={id}>{label}</label>
        <SelectControl
          id={id}
          label={label}
          value={value?.when}
          empty={t("admin-design-motion-none")}
          options={DRAWS_WHEN.map((when) => ({ value: when, label: choiceName(t, "draws", when) }))}
          onClear={() => { set(undefined); }}
          onChange={(when) => {
            const next = { ...value, when: when as Draws["when"] };
            // Each start keeps only what means something for it.
            set(when === "scroll" ? without(without(next, "time"), "again") : when === "seen" ? next : without(next, "again"));
          }}
          onDone={done}
        />
      </div>
      {value !== undefined && (
        <>
          {value.when !== "scroll" && (
            <div className="design-field" data-field="draws-time">
              <span className="design-field__label" aria-hidden="true">{t("admin-design-motion-time")}</span>
              <AmountControl label={t("admin-design-motion-time")} amount={DRAWS_TIME} value={value.time} onChange={(time, gesture) => { set({ ...value, time }, gesture); }} onDone={done} onClear={() => { now(without(value, "time")); }} />
            </div>
          )}
          {value.when === "seen" && (
            <label className="design-check">
              <input type="checkbox" checked={value.again === true} onChange={(event) => { now(event.target.checked ? { ...value, again: true } : without(value, "again")); }} />
              <span>{t("admin-design-draws-again")}</span>
            </label>
          )}
          <div className="design-field" data-field="draws-filled">
            <label htmlFor={`${id}-filled`}>{t("admin-design-draws-filled")}</label>
            <SelectControl id={`${id}-filled`} label={t("admin-design-draws-filled")} value={value.filled} empty={t("admin-design-draws-not-filled")} options={DRAWS_FILLED.map((filled) => ({ value: filled, label: choiceName(t, "filled", filled) }))} onClear={() => { set(without(value, "filled")); }} onChange={(filled) => { set({ ...value, filled: filled as NonNullable<Draws["filled"]> }); }} onDone={done} />
          </div>
        </>
      )}
    </>
  );
}

const ACROSS = { factor: 1, sign: "", step: 1, least: 1, most: 6, from: 1, to: 6 };

/** A number for each of the site's narrower screens; without one, that of the next wider holds. */
export function NumbersField({ value = {}, label, set, done }: Omit<ListProps<Record<string, number>>, "value" | "set"> & { value: Record<string, number> | undefined; set: (value: Record<string, number> | undefined, gesture?: string) => void }) {
  const t = useT();
  const { site } = useSurroundings();
  const names = [...new Set([...(site.devices.length === 0 ? TABLE.devices : site.devices).map(({ name }) => name), ...Object.keys(value)])];
  return names.map((name) => {
    const title = `${label}: ${deviceName(t, name)}`;
    return (
      <div key={name} className="design-field" data-field={`screens-${name}`}>
        <span className="design-field__label" aria-hidden="true">{title}</span>
        <AmountControl
          label={title}
          amount={ACROSS}
          value={value[name]}
          onChange={(number, gesture) => { set({ ...value, [name]: number }, gesture); }}
          onDone={done}
          onClear={() => {
            const rest = without(value, name);
            set(Object.keys(rest).length === 0 ? undefined : rest);
            done();
          }}
        />
      </div>
    );
  });
}

const DEGREE = 1_000_000;

/** Degrees with up to six decimals, as maps give them. What is no such number is not taken. */
function Degrees({ name, most, value, onChange, done }: { name: string; most: number; value: number; onChange: (value: number) => void; done: () => void }) {
  const id = useId();
  const [typed, setTyped] = useState<string | null>(null);
  const read = (text: string) => (/^-?\d{1,3}(?:[.,]\d+)?$/.test(text.trim()) ? Number(text.trim().replace(",", ".")) : Number.NaN);
  const wrong = typed !== null && !(Math.abs(read(typed)) <= most);
  return (
    <div className="design-field">
      <label htmlFor={id}>{name}</label>
      <input
        id={id}
        className="input"
        inputMode="text"
        aria-invalid={wrong}
        placeholder={most === 90 ? "52.3702" : "4.8952"}
        value={typed ?? (value === 0 ? "" : String(value / DEGREE))}
        onChange={(event) => {
          const text = event.target.value;
          setTyped(text);
          const degrees = read(text);
          if (Math.abs(degrees) <= most) {
            onChange(Math.round(degrees * DEGREE));
          }
        }}
        onBlur={() => {
          if (!wrong) {
            setTyped(null);
          }
          done();
        }}
      />
    </div>
  );
}

export function PlacesField({ value, label, set, done }: ListProps<MapPlace[]>) {
  const t = useT();
  return (
    <>
      <Rows rows={value} least={1} label={label} set={set} done={done} nameOf={(place, index) => (place.name.trim() === "" ? t("admin-design-place-number", { number: index + 1 }) : place.name)}>
        {(place, index) => {
          const put = (next: MapPlace) => { set(replaced(value, index, next)); };
          return (
            <>
              <TextLine name={t("admin-design-place-name")} value={place.name} done={done} onChange={(name) => { put({ ...place, name }); }} />
              <div className="design-two">
                <Degrees name={t("admin-design-latitude")} most={90} value={place.latitude} done={done} onChange={(latitude) => { put({ ...place, latitude }); }} />
                <Degrees name={t("admin-design-longitude")} most={180} value={place.longitude} done={done} onChange={(longitude) => { put({ ...place, longitude }); }} />
              </div>
              <TextLine name={t("admin-design-place-text")} value={place.text ?? ""} done={done} onChange={(text) => { put(text === "" ? without(place, "text") : { ...place, text }); }} />
            </>
          );
        }}
      </Rows>
      <p className="design-note">{t("admin-design-degrees-help")}</p>
      <Button className="design-small" disabled={value.length >= MOST} onClick={() => { set([...value, { name: "", latitude: 0, longitude: 0 }]); done(); }}>
        {t("admin-design-add-place")}
      </Button>
    </>
  );
}

const ROW_VALUE = { factor: 1000, sign: "", step: 1, least: 0, most: 1_000_000_000_000, from: 0, to: 1000 };

export function RowsField({ value, label, set, done }: ListProps<ChartRow[]>) {
  const t = useT();
  const store = useDesignStore();
  return (
    <>
      <Rows rows={value} least={1} label={label} set={set} done={done} nameOf={(row, index) => (row.label.trim() === "" ? String(index + 1) : row.label)}>
        {(row, index) => {
          const put = (next: ChartRow, gesture?: string) => { set(replaced(value, index, next), gesture); };
          const name = t("admin-design-colour-number", { number: index + 1 });
          return (
            <>
              <div className="design-two">
                <TextLine name={t("admin-design-row-label")} value={row.label} done={done} onChange={(text) => { put({ ...row, label: text }); }} />
                <div className="design-field">
                  <span className="design-field__label" aria-hidden="true">{t("admin-design-row-value")}</span>
                  <NumberInput label={t("admin-design-row-value-of", { name: row.label === "" ? String(index + 1) : row.label })} amount={ROW_VALUE} value={row.value} onChange={(next) => { put({ ...row, value: next }); }} onDone={done} />
                </div>
              </div>
              {store.mayDesign && <ColourControl label={name} value={row.colour} onDone={done} onClear={() => { put(without(row, "colour")); done(); }} onChange={(colour: Colour, gesture) => { put({ ...row, colour }, gesture); }} />}
            </>
          );
        }}
      </Rows>
      <Button className="design-small" disabled={value.length >= MOST} onClick={() => { set([...value, { label: t("admin-design-new-item", { number: value.length + 1 }), value: 10_000 }]); done(); }}>
        {t("admin-design-add-row")}
      </Button>
    </>
  );
}

const EXAMPLE = "https://vimeo.com/76979871";

/** A file of the site, or a video on one of the three sites the server knows. */
export function SourceField({ value, label, set, done }: ListProps<VideoSource>) {
  const t = useT();
  const id = useId();
  const [place, setPlace] = useState<"own" | "outside">("outside" in value ? "outside" : "own");
  const [typed, setTyped] = useState<string | null>(null);
  const wrong = typed !== null && typed !== "" && outsideOf(typed) === null;
  return (
    <div className="design-record" role="group" aria-label={label}>
      <SelectControl label={t("admin-design-video-from")} value={place} options={[{ value: "own", label: t("admin-design-video-own") }, { value: "outside", label: t("admin-design-video-outside") }]} onChange={(next) => { setPlace(next as "own" | "outside"); }} onDone={() => undefined} />
      {place === "own" ? (
        <FileField use="video" label={t("admin-design-video-own")} value={"file" in value ? value.file : ""} onChange={(file) => { set({ file }); done(); }} />
      ) : (
        <div className="design-field">
          <label htmlFor={id}>{t("admin-design-video-address")}</label>
          <input
            id={id}
            className="input"
            type="url"
            aria-invalid={wrong}
            aria-describedby={`${id}-help`}
            placeholder={EXAMPLE}
            value={typed ?? ("outside" in value ? outsideAddress(value) : "")}
            onChange={(event) => {
              setTyped(event.target.value);
              const found = outsideOf(event.target.value);
              if (found !== null) {
                set(found);
              }
            }}
            onBlur={() => {
              if (!wrong) {
                setTyped(null);
              }
              done();
            }}
          />
          <p id={`${id}-help`} className="design-note">{t("admin-design-video-help")}</p>
        </div>
      )}
    </div>
  );
}

const UNITS: readonly (readonly [Unit, string])[] = [
  ["days", messageId("admin-design-unit-days")],
  ["hours", messageId("admin-design-unit-hours")],
  ["minutes", messageId("admin-design-unit-minutes")],
  ["seconds", messageId("admin-design-unit-seconds")],
];

const ENTRY_PARTS: readonly EntryPart[] = ["picture", "title", "date", "author", "text", "more"];

/** What entries show: those ticked, in their order, which the buttons change; none ticked is what the listing shows. */
export function ShowsField({ value = [], set }: { value: EntryPart[] | undefined; set: (value: EntryPart[] | undefined) => void }) {
  const t = useT();
  const name = (part: EntryPart) => choiceName(t, "shows", part);
  const put = (next: EntryPart[]) => {
    set(next.length === 0 ? undefined : next);
  };
  return (
    <>
      {[...value, ...ENTRY_PARTS.filter((part) => !value.includes(part))].map((part) => {
        const at = value.indexOf(part);
        return (
          <div key={part} className="design-line">
            <label className="design-check">
              <input type="checkbox" checked={at >= 0} onChange={(event) => { put(event.target.checked ? [...value, part] : value.filter((one) => one !== part)); }} />
              <span>{name(part)}</span>
            </label>
            {at > 0 && (
              <Button className="design-small" variant="ghost" aria-label={t("admin-design-shows-earlier", { name: name(part) })} onClick={() => { put(value.toSpliced(at - 1, 2, part, value[at - 1] ?? part)); }}>
                <span aria-hidden="true">↑</span>
              </Button>
            )}
          </div>
        );
      })}
      {value.length === 0 && <p className="design-note">{t("admin-design-shows-usual")}</p>}
    </>
  );
}

export function UnitsField({ value, set }: { value: Unit[]; set: (value: Unit[]) => void }) {
  const t = useT();
  return (
    <>
      {UNITS.map(([unit, name]) => (
        <label key={unit} className="design-check">
          {/* One stays: a countdown without any shows nothing. */}
          <input type="checkbox" checked={value.includes(unit)} disabled={value.length === 1 && value.includes(unit)} onChange={(event) => { set(UNITS.map(([one]) => one).filter((one) => (one === unit ? event.target.checked : value.includes(one)))); }} />
          <span>{t(name)}</span>
        </label>
      ))}
    </>
  );
}

export function ThenField({ value, label, set, done }: ListProps<Then>) {
  const t = useT();
  const form = "hide" in value ? "hide" : "text" in value ? "text" : "link";
  const text = "text" in value ? value.text : [];
  return (
    <div className="design-record" role="group" aria-label={label}>
      <SelectControl
        label={label}
        value={form}
        options={[{ value: "text", label: t("admin-design-then-text") }, { value: "hide", label: t("admin-design-then-hide") }, { value: "link", label: t("admin-design-then-link") }]}
        onDone={done}
        onChange={(next) => { set(next === "hide" ? { hide: true } : next === "link" ? { link: { path: "/" } } : { text: [{ text: t("admin-design-new-text") }] }); }}
      />
      {form === "text" && <TextLine name={t("admin-design-then-words")} value={text.map((run) => run.text).join("")} done={done} onChange={(words) => { set({ text: [{ text: words }] }); }} />}
      {"link" in value && <LinkField field="then-link" label={t("admin-design-then-link")} value={value.link} done={done} set={(link) => { set({ link: link ?? { path: "/" } }); }} />}
    </div>
  );
}
