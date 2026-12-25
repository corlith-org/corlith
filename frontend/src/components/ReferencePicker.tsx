import { useEffect, useMemo, useState } from "react";
import { useT } from "../hooks/useMessages";
import type { ReferenceCandidate } from "../types/contract";
import { Button } from "./Button";
import type { ControlProps } from "./Field";

/** Where the picker searches (JSON; restricted to what the user may view). */
export const REFERENCE_SEARCH_URL = "/admin/references";
/** Milliseconds between the last keystroke and the search. */
export const SEARCH_DELAY = 250;

export interface ReferencePickerProps {
  /** Target entity type and allowed subtypes (from the field settings). */
  targetType: string;
  targetSubtypes: readonly string[];
  /** The referenced entity id, or "" for none; a menu link may name `key:<type>/<key>`. */
  value: string;
  /** The title of a value that names a key: the search knows ids only. */
  keyTitle?: string;
  onChange: (value: string) => void;
  control: ControlProps & { "aria-label"?: string };
}

/** `/admin/references?…` for a title search, or to label known ids. */
export function referenceSearchUrl(targetType: string, subtypes: readonly string[], query: { q?: string; ids?: string[] }) {
  const params = new URLSearchParams({ type: targetType });
  if (subtypes.length > 0) {
    params.set("subtypes", subtypes.join(","));
  }
  if (query.ids !== undefined) {
    params.set("ids", query.ids.join(","));
  } else {
    params.set("q", query.q ?? "");
  }
  return `${REFERENCE_SEARCH_URL}?${params.toString()}`;
}

/** Fetch candidates; `null` when the request failed (network, refused, not JSON). */
export async function fetchCandidates(url: string, signal?: AbortSignal): Promise<ReferenceCandidate[] | null> {
  try {
    const response = await fetch(url, { credentials: "same-origin", headers: { Accept: "application/json" }, signal });
    if (!response.ok) {
      return null;
    }
    const body = (await response.json()) as { items?: unknown };
    return Array.isArray(body.items) ? (body.items as ReferenceCandidate[]) : null;
  } catch {
    return null;
  }
}

type Status = "idle" | "searching" | "done" | "failed";

/**
 * Pick the referenced entity by searching titles within the allowed type and subtypes.
 * Only entities the user may view are offered (the server restricts the search like
 * every list). The current value is shown by title once resolved.
 */
export function ReferencePicker({ targetType, targetSubtypes, value, keyTitle, onChange, control }: ReferencePickerProps) {
  const t = useT();
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<ReferenceCandidate[]>([]);
  const [status, setStatus] = useState<Status>("idle");
  const [selected, setSelected] = useState<ReferenceCandidate | null>(null);
  const subtypesKey = targetSubtypes.join(",");
  const subtypes = useMemo(() => (subtypesKey === "" ? [] : subtypesKey.split(",")), [subtypesKey]);
  const term = query.trim();

  // Label the current value.
  useEffect(() => {
    if (value === "" || value.startsWith("key:") || selected?.id === value) {
      return;
    }
    const controller = new AbortController();
    void fetchCandidates(referenceSearchUrl(targetType, subtypes, { ids: [value] }), controller.signal).then(
      (found) => {
        if (!controller.signal.aborted) {
          setSelected(found?.find((candidate) => candidate.id === value) ?? null);
        }
      },
    );
    return () => {
      controller.abort();
    };
  }, [value, selected, targetType, subtypes]);

  // Search after a pause in typing; a newer search cancels the older one.
  useEffect(() => {
    if (term === "") {
      return;
    }
    const controller = new AbortController();
    const timer = setTimeout(() => {
      setStatus("searching");
      void fetchCandidates(referenceSearchUrl(targetType, subtypes, { q: term }), controller.signal).then(
        (found) => {
          if (controller.signal.aborted) {
            return;
          }
          setResults(found ?? []);
          setStatus(found === null ? "failed" : "done");
        },
      );
    }, SEARCH_DELAY);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [term, targetType, subtypes]);

  // `required` stays off the search box: the value, not the search text, is required.
  const searchControl = {
    id: control.id,
    "aria-describedby": control["aria-describedby"],
    "aria-invalid": control["aria-invalid"],
    "aria-label": control["aria-label"],
  };
  const shown = term === "" ? [] : results;
  const resultsId = `${control.id}-results`;
  let message = "";
  if (term === "") {
    message = "";
  } else if (status === "searching") {
    message = t("admin-editor-searching");
  } else if (status === "failed") {
    message = t("admin-editor-search-failed");
  } else if (status === "done") {
    message = shown.length === 0 ? t("admin-editor-nothing-found") : t("admin-editor-found", { count: shown.length });
  }
  return (
    <div className="reference-picker">
      <p className="reference-picker__current">
        {value === "" ? (
          t("admin-editor-nothing-selected")
        ) : (
          <>
            {t("admin-editor-selected")} <strong>{selected?.id === value ? selected.title : (keyTitle ?? t("admin-editor-selected-hidden"))}</strong>{" "}
            <Button
              variant="secondary"
              onClick={() => {
                onChange("");
                setSelected(null);
              }}
            >
              {t("admin-editor-clear")}
            </Button>
          </>
        )}
      </p>
      <input
        {...searchControl}
        type="search"
        className="input"
        autoComplete="off"
        placeholder={t("admin-editor-search-placeholder", { type: targetType })}
        aria-controls={resultsId}
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
        }}
      />
      <p className="reference-picker__status" role="status">
        {message}
      </p>
      <ul id={resultsId} className="reference-picker__results">
        {shown.map((candidate) => (
          <li key={candidate.id}>
            <Button
              variant="secondary"
              aria-pressed={candidate.id === value}
              onClick={() => {
                onChange(candidate.id);
                setSelected(candidate);
                setQuery("");
              }}
            >
              {candidate.title}
            </Button>{" "}
            <span className="reference-picker__meta">
              {candidate.subtype}
              {candidate.published ? "" : ` · ${t("admin-editor-reference-unpublished")}`}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
