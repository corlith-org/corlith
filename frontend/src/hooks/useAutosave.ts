import { useCallback, useEffect, useRef, useState } from "react";
import type { DraftLine } from "../lib/drafts";
import { fallbackMessages } from "../lib/messages";
import { StreamError, postJson } from "../lib/stream";
import type { WorkingCopySaved } from "../types/contract";

export type AutosaveStatus = "idle" | "pending" | "saving" | "saved" | "failed";

export interface Autosave {
  status: AutosaveStatus;
  /** When the server last stored the working copy. */
  savedAt: string | null;
  /** The item changed since the revision the edit started from. */
  conflict: boolean;
  /** Why the last save failed (the server's message). */
  problem: string | null;
  /** Save now (before a preview); resolves when stored (or failed). */
  flush: () => Promise<boolean>;
}

function isSaved(value: unknown): value is WorkingCopySaved {
  return typeof value === "object" && value !== null && typeof (value as { saved_at?: unknown }).saved_at === "string";
}

/**
 * Save `payload` as the user's working copy at `url` (`POST`, CSRF header added) a little
 * while after it last changed, while `enabled`. The server stores it for this user alone, never
 * publishes it, and says whether the item changed since the edit began. `line` tells it which
 * copy this window has seen last: one that another window has saved since is not written over.
 */
export function useAutosave(url: string, payload: object, line: DraftLine, enabled: boolean, delayMs = 2500): Autosave {
  const [status, setStatus] = useState<AutosaveStatus>("idle");
  const [savedAt, setSavedAt] = useState<string | null>(null);
  const [conflict, setConflict] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const json = JSON.stringify(payload);
  const latest = useRef(json);
  const stored = useRef<string | null>(null);
  const first = useRef(json);
  useEffect(() => {
    latest.current = json;
  }, [json]);

  const save = useCallback(async (): Promise<boolean> => {
    const body = latest.current;
    if (body === stored.current) {
      return true;
    }
    setStatus("saving");
    try {
      const answer = await line.post((sent) => postJson(url, sent), JSON.parse(body) as object);
      stored.current = body;
      if (isSaved(answer)) {
        setSavedAt(answer.saved_at);
        setConflict(answer.conflict);
      }
      setProblem(null);
      setStatus(latest.current === body ? "saved" : "pending");
      return true;
    } catch (error) {
      const message =
        error instanceof StreamError
          ? (Object.values(error.fields).flat()[0] ?? error.message)
          : fallbackMessages().format("admin-content-draft-failed");
      setProblem(message);
      setStatus("failed");
      return false;
    }
  }, [url, line]);

  useEffect(() => {
    // Nothing typed yet: nothing to keep.
    if (!enabled || json === first.current || json === stored.current) {
      return;
    }
    setStatus("pending");
    const timer = window.setTimeout(() => {
      void save();
    }, delayMs);
    return () => {
      window.clearTimeout(timer);
    };
  }, [enabled, json, delayMs, save]);

  const flush = useCallback(() => save(), [save]);

  return { status, savedAt, conflict, problem, flush };
}
