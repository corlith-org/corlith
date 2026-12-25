import { router } from "@inertiajs/react";
import { Fragment, type SubmitEvent } from "react";
import { useT } from "../hooks/useMessages";
import { cx } from "../lib/cx";
import type { SearchSegment } from "../types/contract";
import { Button } from "./Button";

/**
 * The site search form: a labelled search box sending a `GET` to `action` (an Inertia visit;
 * without scripts, the browser's own form submission). `idPrefix` keeps ids unique when a page
 * shows the form twice (the page's own and a piece's).
 */
export function SearchForm({
  action,
  query = "",
  idPrefix = "search",
  label,
  field,
  classes,
}: {
  action: string;
  query?: string;
  idPrefix?: string;
  /** The form's accessible name (the site search's own when omitted). */
  label?: string;
  /** What the box is called, over it. */
  field?: string;
  /** The look a design gives the box and the button. */
  classes?: { field?: string; button?: string };
}) {
  const t = useT();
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
    <form className="search-form" role="search" aria-label={label ?? t("ui-search-site")} method="get" action={action} onSubmit={onSubmit}>
      <label htmlFor={id} className="field__label">
        {field ?? t("ui-search-field")}
      </label>
      <div className="search-form__row">
        <input key={query} id={id} name="q" type="search" className={cx("input", classes?.field)} defaultValue={query} maxLength={200} />
        <Button type="submit" variant="primary" className={classes?.button}>
          {t("common-search")}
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
