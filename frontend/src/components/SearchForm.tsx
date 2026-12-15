import { router } from "@inertiajs/react";
import { Fragment, type SubmitEvent } from "react";
import type { SearchSegment } from "../types/contract";
import { Button } from "./Button";

/** User-visible text of search, in one place. */
export const SEARCH_TEXT = {
  label: "Search the site",
  /** The search page's own form (a piece on the same page keeps the other name). */
  again: "Search again",
  field: "Search for",
  submit: "Search",
};

/**
 * The site search form: a labelled search box sending a `GET` to `action` (an Inertia visit;
 * without scripts, the browser's own form submission). `idPrefix` keeps ids unique when a page
 * shows the form twice (the page's own and a piece's).
 */
export function SearchForm({
  action,
  query = "",
  idPrefix = "search",
  label = SEARCH_TEXT.label,
}: {
  action: string;
  query?: string;
  idPrefix?: string;
  label?: string;
}) {
  const id = `${idPrefix}-q`;
  // The words are read from the form, not from state: a visitor may type before the page's
  // scripts took over a server-rendered form, and what they typed is what is searched.
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const typed = new FormData(event.currentTarget).get("q");
    const trimmed = typeof typed === "string" ? typed.trim() : "";
    router.get(action, trimmed === "" ? {} : { q: trimmed });
  };
  return (
    <form className="search-form" role="search" aria-label={label} method="get" action={action} onSubmit={onSubmit}>
      <label htmlFor={id} className="field__label">
        {SEARCH_TEXT.field}
      </label>
      <div className="search-form__row">
        <input key={query} id={id} name="q" type="search" className="input" defaultValue={query} maxLength={200} />
        <Button type="submit" variant="primary">
          {SEARCH_TEXT.submit}
        </Button>
      </div>
    </form>
  );
}

/** Text in segments, the searched words marked: each segment a text node, never markup. */
export function Segments({ segments }: { segments: readonly SearchSegment[] }) {
  return (
    <>
      {segments.map((segment, index) => {
        const key = `${String(index)}-${segment.mark === true ? "m" : "t"}`;
        return segment.mark === true ? <mark key={key}>{segment.text}</mark> : <Fragment key={key}>{segment.text}</Fragment>;
      })}
    </>
  );
}
