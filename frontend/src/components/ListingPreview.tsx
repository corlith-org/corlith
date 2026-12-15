import { useEffect, useRef, useState } from "react";
import { LISTING_PREVIEW_URL } from "../lib/routes";
import { StreamError, postJson } from "../lib/stream";
import type { ListingDefinition, ListingPreview as Preview } from "../types/contract";
import { PublishedBadge } from "./display";
import { LISTING_TEXT } from "./ListingResults";

/** How long the preview waits after the last change before it asks the server. */
export const PREVIEW_DELAY_MS = 500;

/** User-visible text of the preview, in one place. */
export const PREVIEW_TEXT = {
  heading: "Preview",
  intro: "The first page as you would see it.",
  loading: "Loading the preview…",
  problems: "Fix these to see results:",
  unavailable: (why: string) => `This listing shows nothing: ${why}.`,
  failed: "The preview could not be loaded.",
  none: "Nothing matches.",
  more: "More results follow on later pages.",
  checked: "No total is shown: access rules decide item by item.",
};

type State = { state: "loading" } | { state: "shown"; preview: Preview } | { state: "failed"; message: string };

function isPreview(value: unknown): value is Preview {
  return typeof value === "object" && value !== null && "problems" in value && "results" in value;
}

/**
 * The listing's first page as the editing account would see it, asked for a moment after the
 * last change (`POST /admin/listings/preview`). An answer to an earlier version is ignored.
 */
export function ListingPreview({ listing }: { listing: ListingDefinition }) {
  const [state, setState] = useState<State>({ state: "loading" });
  const latest = useRef(0);
  const body = JSON.stringify(listing);
  useEffect(() => {
    latest.current += 1;
    const request = latest.current;
    const timer = setTimeout(() => {
      setState({ state: "loading" });
      postJson(LISTING_PREVIEW_URL, JSON.parse(body) as unknown).then(
        (answer) => {
          if (request !== latest.current) {
            return;
          }
          setState(isPreview(answer) ? { state: "shown", preview: answer } : { state: "failed", message: PREVIEW_TEXT.failed });
        },
        (error: unknown) => {
          if (request !== latest.current) {
            return;
          }
          setState({ state: "failed", message: error instanceof StreamError ? error.message : PREVIEW_TEXT.failed });
        },
      );
    }, PREVIEW_DELAY_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [body]);
  return (
    <section className="card listing-preview" aria-labelledby="listing-preview">
      <h2 id="listing-preview">{PREVIEW_TEXT.heading}</h2>
      <p>{PREVIEW_TEXT.intro}</p>
      <div aria-live="polite">
        <PreviewBody state={state} />
      </div>
    </section>
  );
}

function PreviewBody({ state }: { state: State }) {
  if (state.state === "loading") {
    return <p>{PREVIEW_TEXT.loading}</p>;
  }
  if (state.state === "failed") {
    return <p>{state.message}</p>;
  }
  const { problems, unavailable, results } = state.preview;
  const entries = Object.entries(problems);
  if (entries.length > 0) {
    return (
      <>
        <p>{PREVIEW_TEXT.problems}</p>
        <ul>
          {entries.map(([key, message]) => (
            <li key={key}>
              <code>{key}</code> {message}
            </li>
          ))}
        </ul>
      </>
    );
  }
  if (unavailable !== null) {
    return <p>{PREVIEW_TEXT.unavailable(unavailable)}</p>;
  }
  if (results === null || results.items.length === 0) {
    return <p>{PREVIEW_TEXT.none}</p>;
  }
  return (
    <>
      {results.total !== null && <p>{LISTING_TEXT.count(results.total)}</p>}
      {results.checked && <p>{PREVIEW_TEXT.checked}</p>}
      <ol>
        {results.items.map((item) => (
          <li key={item.id}>
            {item.href === null ? item.title : <a href={item.href}>{item.title}</a>} <PublishedBadge published={item.published} />
          </li>
        ))}
      </ol>
      {results.more && <p>{PREVIEW_TEXT.more}</p>}
    </>
  );
}
