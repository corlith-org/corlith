import { useEffect, useRef, useState } from "react";
import { useT } from "../hooks/useMessages";
import { messageId } from "../lib/messages";
import { LISTING_PREVIEW_URL } from "../lib/routes";
import { StreamError, postJson } from "../lib/stream";
import type { ListingDefinition, ListingPreview as Preview } from "../types/contract";
import { PublishedBadge } from "./display";
import { ListingGroups } from "./ListingGroups";

/** How long the preview waits after the last change before it asks the server. */
export const PREVIEW_DELAY_MS = 500;

/** User-visible text of the preview, in one place. */
export const PREVIEW_TEXT = {
  heading: messageId("admin-listings-preview-heading"),
  intro: messageId("admin-listings-preview-intro"),
  loading: messageId("admin-listings-preview-loading"),
  problems: messageId("admin-listings-preview-problems"),
  unavailable: messageId("admin-listings-preview-unavailable"),
  failed: messageId("admin-listings-preview-failed"),
  none: messageId("admin-listings-preview-none"),
  more: messageId("admin-listings-preview-more"),
  checked: messageId("admin-listings-preview-checked"),
  partial: messageId("admin-listings-preview-partial"),
  groups: messageId("admin-listings-preview-groups"),
};

type State = { state: "loading" } | { state: "shown"; preview: Preview } | { state: "failed"; message: string | null };

function isPreview(value: unknown): value is Preview {
  return typeof value === "object" && value !== null && "problems" in value && "results" in value;
}

/**
 * The listing's first page as the editing account would see it, asked for a moment after the
 * last change (`POST /admin/listings/preview`). An answer to an earlier version is ignored.
 */
export function ListingPreview({ listing }: { listing: ListingDefinition }) {
  const t = useT();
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
          setState(isPreview(answer) ? { state: "shown", preview: answer } : { state: "failed", message: null });
        },
        (error: unknown) => {
          if (request !== latest.current) {
            return;
          }
          setState({ state: "failed", message: error instanceof StreamError ? error.message : null });
        },
      );
    }, PREVIEW_DELAY_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [body]);
  return (
    <section className="card listing-preview" aria-labelledby="listing-preview">
      <h2 id="listing-preview">{t(PREVIEW_TEXT.heading)}</h2>
      <p>{t(PREVIEW_TEXT.intro)}</p>
      <div aria-live="polite">
        <PreviewBody state={state} />
      </div>
    </section>
  );
}

function PreviewBody({ state }: { state: State }) {
  const t = useT();
  if (state.state === "loading") {
    return <p>{t(PREVIEW_TEXT.loading)}</p>;
  }
  if (state.state === "failed") {
    return <p>{state.message ?? t(PREVIEW_TEXT.failed)}</p>;
  }
  const { problems, unavailable, results, groups } = state.preview;
  const entries = Object.entries(problems);
  if (entries.length > 0) {
    return (
      <>
        <p>{t(PREVIEW_TEXT.problems)}</p>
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
    return <p>{t(PREVIEW_TEXT.unavailable, { why: unavailable })}</p>;
  }
  if (results === null || results.items.length === 0) {
    return <p>{t(PREVIEW_TEXT.none)}</p>;
  }
  return (
    <>
      {results.total !== null && <p>{t("admin-listings-preview-count", { total: results.total })}</p>}
      {results.checked && <p>{t(PREVIEW_TEXT.checked)}</p>}
      {results.partial && <p>{t(PREVIEW_TEXT.partial)}</p>}
      {results.groups !== null && (
        <>
          <ListingGroups listing={{ title: t(PREVIEW_TEXT.heading), empty_text: "", groups: groups === null ? null : { ...groups, link: null } }} groups={results.groups} base={null} level={3} />
          <p>{t(PREVIEW_TEXT.groups)}</p>
        </>
      )}
      <ol>
        {results.items.map((item) => (
          <li key={item.id}>
            {item.href === null ? item.title : <a href={item.href}>{item.title}</a>} <PublishedBadge published={item.published} />
          </li>
        ))}
      </ol>
      {results.more && <p>{t(PREVIEW_TEXT.more)}</p>}
    </>
  );
}
