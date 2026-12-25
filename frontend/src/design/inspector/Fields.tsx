/** The controls of a part's content: the same beside the page and where a new part is asked about. */
import { useId, useState, type ReactNode } from "react";
import { ReferencePicker } from "../../components/ReferencePicker";
import { useT } from "../../hooks/useMessages";
import { messageId } from "../../lib/messages";
import type { DesignedPart, Draws, EntryPart, IconChoice, LinkChoice, SmallPicture } from "../../types/design";
import { AmountControl, SelectControl } from "../controls/basic";
import { without } from "../controls/types";
import { useSurroundings } from "../controls/surroundings";
import { choiceName, deviceName, fieldName } from "../controls/words";
import { FileField, IconField, NameField } from "../library/fields";
import { contentValue, LEVELS, LINK_KINDS, linkIsWhole, type ContentField, type LinkKind } from "./content";
import { CellsField, DrawsField, EntriesField, NumbersField, PicturesField, PlacesField, RowsField, ShowsField, SideField, SmallField, SourceField, ThenField, UnitsField, useMissingWords, type Cells, type ChartRow, type IconEntry, type MapPlace, type Picture, type Side, type Then, type Unit, type VideoSource } from "./lists";

const LINK_NAMES: Readonly<Record<string, string>> = {
  path: messageId("admin-design-link-path"),
  web: messageId("admin-design-link-web"),
  email: messageId("admin-design-link-email"),
  phone: messageId("admin-design-link-phone"),
  anchor: messageId("admin-design-link-anchor"),
  item: messageId("admin-design-link-item"),
  file: messageId("admin-design-link-file"),
};

const LINK_HELP: Readonly<Record<string, string>> = {
  path: messageId("admin-design-link-help-path"),
  web: messageId("admin-design-link-help-web"),
  email: messageId("admin-design-link-help-email"),
  phone: messageId("admin-design-link-help-phone"),
  anchor: messageId("admin-design-link-help-anchor"),
};

interface FieldProps {
  field: ContentField;
  part: DesignedPart;
  set: (value: unknown, gesture?: string) => void;
  done: () => void;
}

/** A field made of several controls, under one name. */
function Named({ field, label, children }: { field: ContentField; label: string; children: ReactNode }) {
  return (
    <div className="design-field" data-field={field.key}>
      <span className="design-field__label" aria-hidden="true">{label}</span>
      {children}
    </div>
  );
}

/** A stored moment as the clock of this computer has it, for the browser's own field. */
function localTime(moment: string): string {
  const at = new Date(moment);
  return Number.isNaN(at.getTime()) ? "" : new Date(at.getTime() - at.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

/** The control of one field. Nothing in it knows whether the part is on the page yet. */
export function Field({ field, part, set, done }: FieldProps) {
  const t = useT();
  const id = useId();
  const { devices } = useSurroundings().site;
  const label = fieldName(t, part.kind, field.key);
  const missing = useMissingWords(id, part.kind === "image" && field.key === "alt" ? part.alt : undefined);
  const value = contentValue(part, field.key);
  if (field.type === "yes") {
    return (
      <label className="design-check" data-field={field.key}>
        <input type="checkbox" checked={value === true} onChange={(event) => { set(event.target.checked); done(); }} />
        <span>{label}</span>
      </label>
    );
  }
  if (field.type === "link") {
    return <LinkField label={label} value={value as LinkChoice | undefined} set={(link) => { set(link); }} done={done} />;
  }
  const text = typeof value === "string" ? value : "";
  const chosen = (next: unknown) => {
    set(next);
    done();
  };
  const clear = field.optional === true ? () => { chosen(undefined); } : undefined;
  if (field.type === "file") {
    return (
      <Named field={field} label={label}>
        <FileField use={field.use} label={label} value={text} onChange={chosen} onClear={clear} />
      </Named>
    );
  }
  if (field.type === "icon") {
    return (
      <Named field={field} label={label}>
        <IconField label={label} value={value as IconChoice | undefined} onChange={chosen} onClear={clear} />
      </Named>
    );
  }
  if (field.type === "pictures") {
    return (
      <Named field={field} label={label}>
        <PicturesField value={value as Picture[]} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "small") {
    return (
      <Named field={field} label={label}>
        <SmallField value={value as SmallPicture | undefined} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "draws") {
    return <DrawsField value={value as Draws | undefined} label={label} set={set} done={done} />;
  }
  if (field.type === "screens") {
    return <NumbersField value={value as Record<string, number> | undefined} label={label} set={set} done={done} />;
  }
  if (field.type === "side") {
    return (
      <Named field={field} label={label}>
        <SideField value={value as Side} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "places") {
    return (
      <Named field={field} label={label}>
        <PlacesField value={value as MapPlace[]} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "rows") {
    return (
      <Named field={field} label={label}>
        <RowsField value={value as ChartRow[]} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "cells") {
    return <CellsField value={value as Cells} label={label} set={set} done={done} />;
  }
  if (field.type === "entries") {
    return (
      <Named field={field} label={label}>
        <EntriesField value={value as IconEntry[]} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "source") {
    return (
      <Named field={field} label={label}>
        <SourceField value={value as VideoSource} label={label} set={set} done={done} />
      </Named>
    );
  }
  if (field.type === "shows") {
    return (
      <Named field={field} label={label}>
        <ShowsField value={value as EntryPart[] | undefined} set={chosen} />
      </Named>
    );
  }
  if (field.type === "units") {
    return (
      <Named field={field} label={label}>
        <UnitsField value={value as Unit[]} set={chosen} />
      </Named>
    );
  }
  if (field.type === "then") {
    return (
      <Named field={field} label={label}>
        <ThenField value={value as Then} label={label} set={set} done={done} />
      </Named>
    );
  }
  const words = typeof value === "string" ? value : Array.isArray(value) ? value.join("\n") : "";
  return (
    <div className="design-field" data-field={field.key}>
      <label htmlFor={id}>{label}</label>
      {field.type === "text" && <input id={id} className="input" value={words} {...missing.invalid} onChange={(event) => { set(event.target.value); }} onBlur={done} />}
      {missing.note}
      {field.type === "long" && <textarea id={id} className="input input--textarea input--code" rows={6} value={words} onChange={(event) => { set(event.target.value); }} onBlur={done} />}
      {field.type === "moment" && <input id={id} type="datetime-local" className="input" value={localTime(text)} onChange={(event) => { const moment = new Date(event.target.value); if (!Number.isNaN(moment.getTime())) { set(moment.toISOString().replace(/\.\d+/, "")); } }} onBlur={done} />}
      {field.type === "name" && <NameField id={id} from={field.from} label={label} value={text} onChange={set} onDone={done} />}
      {field.type === "item" && <ReferencePicker targetType={part.kind === "embed" ? part.entity_type : "content"} targetSubtypes={[]} value={text} onChange={chosen} control={{ id }} />}
      {field.type === "words" && <WordsField id={id} value={words} set={set} done={done} />}
      {field.type === "choice" && <SelectControl id={id} label={label} value={typeof value === "string" ? value : undefined} empty={field.optional === true ? choiceName(t, field.key, "usual") : undefined} onClear={field.optional === true ? () => { set(undefined); } : undefined} options={field.choices.map((name) => ({ value: name, label: choiceName(t, field.key, name) }))} onChange={set} onDone={done} />}
      {field.type === "device" && <SelectControl id={id} label={label} value={typeof value === "string" ? value : undefined} empty={t("admin-design-device-none")} onClear={() => { set(undefined); }} options={[...new Set([...devices.map(({ name }) => name), ...(text === "" ? [] : [text])])].map((name) => ({ value: name, label: deviceName(t, name) }))} onChange={set} onDone={done} />}
      {field.type === "level" && (
        <SelectControl
          id={id}
          label={label}
          value={typeof value === "number" ? String(value) : "0"}
          options={[...LEVELS.map((level) => ({ value: String(level), label: t("admin-design-level", { level }) })), { value: "0", label: t("admin-design-level-none") }]}
          onChange={(level) => { set(level !== "0" || part.kind === "heading" ? Number(level) : part.kind === "accordion" ? null : undefined); }}
          onDone={done}
        />
      )}
      {field.type === "number" && <AmountControl id={id} label={label} amount={field.amount} value={typeof value === "number" ? value : undefined} onChange={set} onDone={done} onClear={field.optional === true ? () => { set(undefined); } : undefined} />}
    </div>
  );
}

/** One word or phrase on each line; empty lines are kept while typing and left out of the page. */
function WordsField({ id, value, set, done }: { id: string; value: string; set: (value: unknown) => void; done: () => void }) {
  const t = useT();
  const [typed, setTyped] = useState<string | null>(null);
  return (
    <>
      <textarea
        id={id}
        className="input input--textarea"
        rows={4}
        aria-describedby={`${id}-help`}
        value={typed ?? value}
        onChange={(event) => {
          setTyped(event.target.value);
          const lines = event.target.value.split("\n").map((line) => line.trim()).filter((line) => line !== "");
          if (lines.length > 0) {
            set(lines);
          }
        }}
        onBlur={() => {
          setTyped(null);
          done();
        }}
      />
      <p id={`${id}-help`} className="design-note">{t("admin-design-words-help")}</p>
    </>
  );
}

export function LinkField({ label, value, set, done, field = "link" }: { field?: string; label: string; value: LinkChoice | undefined; set: (value: LinkChoice | undefined) => void; done: () => void }) {
  const t = useT();
  const id = useId();
  const stored = value === undefined ? undefined : LINK_KINDS.find((kind) => kind in value);
  const [started, setStarted] = useState<LinkKind | "file" | "item" | null>(null);
  const [typed, setTyped] = useState<string | null>(null);
  const kind = started === "file" || started === "item" ? undefined : (started ?? stored);
  const address = typed ?? (kind !== undefined && value !== undefined && kind in value ? String((value as unknown as Record<string, unknown>)[kind]) : "");
  const wrong = kind !== undefined && typed !== null && typed !== "" && !linkIsWhole(kind, typed);
  const extra = { ...(value?.new_tab === true ? { new_tab: true } : {}), ...(value?.rel === undefined ? {} : { rel: value.rel }) };
  const file = value !== undefined && "file" in value ? value.file : null;
  const item = value !== undefined && "item" in value ? value.item : null;
  const target = started ?? stored ?? (file !== null ? "file" : item !== null ? "item" : undefined);
  return (
    <div className="design-field" data-field={field} role="group" aria-label={label}>
      <span className="design-field__label" aria-hidden="true">{label}</span>
      <SelectControl
        label={t("admin-design-link-to")}
        value={target}
        empty={t("admin-design-link-none")}
        options={[...LINK_KINDS, "item", "file"].map((one) => ({ value: one, label: t(LINK_NAMES[one] ?? one) }))}
        onClear={() => { setStarted(null); setTyped(null); set(undefined); }}
        onChange={(next) => {
          setStarted(next as LinkKind | "file" | "item");
          setTyped("");
        }}
        onDone={done}
      />
      {target === "file" && <FileField use="any" label={t("admin-design-link-file")} value={file ?? ""} onChange={(id) => { setStarted(null); set({ file: id, ...extra }); done(); }} />}
      {target === "item" && <ReferencePicker targetType={item?.entity_type ?? "content"} targetSubtypes={[]} value={item?.id ?? ""} control={{ id: `${id}-item`, "aria-label": t("admin-design-link-item") }} onChange={(chosen) => { if (chosen === "") { setStarted("item"); set(undefined); } else { setStarted(null); set({ item: { entity_type: item?.entity_type ?? "content", id: chosen }, ...extra }); } done(); }} />}
      {kind !== undefined && (
        <>
          <input
            className="input"
            aria-label={t(LINK_NAMES[kind] ?? kind)}
            aria-invalid={wrong}
            aria-describedby={wrong ? `${id}-wrong` : undefined}
            placeholder={{ path: "/shop", web: "https://example.org", email: "name@example.org", phone: "+31 20 123 45 67", anchor: "prices" }[kind]}
            value={address}
            onChange={(event) => {
              const text = event.target.value.trim();
              setTyped(text);
              // The page keeps the last whole address: half of one is never saved.
              if (linkIsWhole(kind, text)) {
                set({ [kind]: text, ...extra } as LinkChoice);
              }
            }}
            onBlur={() => {
              if (!wrong && typed !== "") {
                setTyped(null);
                setStarted(null);
              }
              done();
            }}
          />
          {wrong && <p id={`${id}-wrong`} className="design-note">{t(LINK_HELP[kind] ?? kind)}</p>}
        </>
      )}
      {value !== undefined && (
        <label className="design-check">
          <input
            type="checkbox"
            checked={value.new_tab === true}
            onChange={(event) => {
              set((event.target.checked ? { ...value, new_tab: true } : without(value, "new_tab")) as LinkChoice);
              done();
            }}
          />
          <span>{t("admin-design-link-new-tab")}</span>
        </label>
      )}
    </div>
  );
}
