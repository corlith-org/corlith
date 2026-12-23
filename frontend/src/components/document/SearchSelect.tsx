import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { ControlProps } from "../Field";
import type { Option } from "./answers";
import { useWord } from "./context";

/** Most options shown at once: typing finds the rest. */
const MOST = 100;
const plain = (words: string) => words.normalize("NFD").replace(/\p{M}/gu, "").toLocaleLowerCase();

export interface SearchSelectProps {
  name: string;
  control: ControlProps;
  label: string;
  options: readonly Option[];
  value: string;
  /** What an empty choice is called; `undefined`: something must be chosen. */
  empty?: string;
  onChosen: () => void;
}

/**
 * A select whose options are found by typing: a combobox with a list, by keyboard as ARIA describes
 * it. The page has an ordinary select until this is there, and without scripts for good.
 */
export function SearchSelect({ name, control, label, options, value, empty, onChosen }: SearchSelectProps) {
  const word = useWord();
  const listId = useId();
  const labelOf = (wanted: string) => options.find((option) => option.value === wanted)?.label ?? "";
  const [chosen, setChosen] = useState(value);
  const [typed, setTyped] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const [at, setAt] = useState(-1);
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  useEffect(onChosen, [chosen, onChosen]);
  const found = useMemo(() => {
    const all = empty === undefined ? options : [{ value: "", label: empty }, ...options];
    const wanted = plain(typed ?? "").split(/\s+/).filter(Boolean);
    return wanted.length === 0 ? all : options.filter(({ label }) => wanted.every((part) => plain(label).includes(part)));
  }, [options, typed, empty]);
  const shown = found.slice(0, MOST);
  const optionId = (index: number) => `${listId}-${String(index)}`;

  useEffect(() => {
    // Typed and nothing chosen: said by the browser when the form is sent, as for any field.
    input.current?.setCustomValidity(typed !== null && typed.trim() !== "" && labelOf(chosen) !== typed ? word("search-choose") : "");
  });
  useEffect(() => {
    list.current?.children[at]?.scrollIntoView({ block: "nearest" });
  }, [at]);

  const show = () => {
    setOpen(true);
    setAt(shown.findIndex((option) => option.value === chosen));
  };
  const close = () => {
    setOpen(false);
    setAt(-1);
  };
  const choose = (option: Option) => {
    setChosen(option.value);
    setTyped(null);
    close();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step !== 0) {
      event.preventDefault();
      if (!open) {
        show();
      } else if (shown.length > 0) {
        setAt((at + step + shown.length + (at < 0 && step < 0 ? 1 : 0)) % shown.length);
      }
    } else if (event.key === "Enter" && open) {
      // The first that fits, when nothing was gone to: what was typed is what is meant.
      const option = shown[at < 0 ? 0 : at];
      event.preventDefault();
      if (option !== undefined && (at >= 0 || typed !== null)) {
        choose(option);
      } else {
        close();
      }
    } else if (event.key === "Escape" && (open || typed !== null)) {
      event.stopPropagation();
      setTyped(null);
      close();
    }
  };
  return (
    <div className="ui-search">
      <input type="hidden" name={name} value={chosen} />
      <input
        {...control}
        ref={input}
        type="text"
        role="combobox"
        className="input input--select"
        autoComplete="off"
        spellCheck={false}
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={listId}
        aria-activedescendant={open && at >= 0 ? optionId(at) : undefined}
        placeholder={empty ?? word("select")}
        value={typed ?? labelOf(chosen)}
        onChange={(event) => {
          setTyped(event.target.value);
          setOpen(true);
          setAt(-1);
        }}
        onClick={show}
        onBlur={() => {
          close();
          if (typed?.trim() === "") {
            setTyped(null);
            setChosen(empty === undefined ? chosen : "");
          }
        }}
        onKeyDown={onKeyDown}
      />
      <div ref={list} id={listId} role="listbox" aria-label={label} className="ui-search__options" hidden={!open || shown.length === 0}>
        {shown.map((option, index) => (
          // The keyboard goes through the list from the box (`aria-activedescendant`).
          // eslint-disable-next-line jsx-a11y/click-events-have-key-events
          <div
            key={option.value}
            id={optionId(index)}
            role="option"
            tabIndex={-1}
            aria-selected={option.value === chosen}
            className={index === at ? "ui-search__option ui-search__option--at" : "ui-search__option"}
            onMouseDown={(event) => {
              event.preventDefault();
            }}
            onClick={() => {
              choose(option);
            }}
          >
            {option.label}
          </div>
        ))}
      </div>
      <p role="status" className="visually-hidden">
        {open && typed !== null ? word(found.length > MOST ? "search-many" : "search-found", { count: found.length }) : ""}
      </p>
    </div>
  );
}
