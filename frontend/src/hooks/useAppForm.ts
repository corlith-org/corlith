import type { FormDataConvertibleValue, VisitOptions } from "@inertiajs/core";
import { useForm } from "@inertiajs/react";
import { errorList } from "../lib/errors";
import type { ValidationErrors } from "../types/contract";
import { useShared } from "./useShared";

// Values are typed as leaves here; the real (nested) shape is `T`.
type FormShape = Record<string, FormDataConvertibleValue>;

export type SubmitMethod = "get" | "post" | "put" | "patch" | "delete";

function sameShape(initial: unknown, candidate: unknown): boolean {
  if (Array.isArray(initial)) {
    return Array.isArray(candidate);
  }
  if (initial === null) {
    return candidate !== undefined;
  }
  if (typeof initial === "object") {
    return typeof candidate === "object" && candidate !== null && !Array.isArray(candidate);
  }
  return typeof candidate === typeof initial;
}

/**
 * `initial` with values replaced by the server's `old` input (previous submission after a
 * validation failure). Only keys the form knows, and only values of a compatible shape, are
 * taken, so a malformed `old` prop cannot corrupt form state.
 */
export function withOld<T extends object>(initial: T, old: Record<string, unknown>): T {
  const entries: [string, unknown][] = Object.entries(initial);
  const merged: Record<string, unknown> = Object.fromEntries(entries);
  for (const [key, value] of entries) {
    if (Object.hasOwn(old, key) && sameShape(value, old[key])) {
      merged[key] = old[key];
    }
  }
  return merged as T;
}

export interface AppForm<T> {
  data: T;
  /** Set one top-level value. */
  set: <K extends keyof T>(key: K, value: T[K]) => void;
  /** Update the whole form data from the previous value. */
  update: (updater: (previous: T) => T) => void;
  processing: boolean;
  isDirty: boolean;
  /** All validation errors of the current page (shared `errors` prop). */
  errors: ValidationErrors;
  /** The message for one key as a list (`[]` when none), ready for `<Field errors>`. */
  error: (key: string) => string[];
  /** Transform the data just before it is sent. */
  transform: (callback: (data: T) => object) => void;
  submit: (method: SubmitMethod, url: string, options?: VisitOptions) => void;
}

/**
 * The one form hook every page uses. It wraps Inertia's `useForm` so that:
 * - initial values are merged with the server's `old` input,
 * - errors always come from the shared `errors` prop (keyed by the submitted names),
 * - submissions preserve scroll position (validation errors render in place).
 */
export function useAppForm<T extends object>(initial: T): AppForm<T> {
  const { errors, old } = useShared();
  // Inertia's deeply recursive form typing cannot be instantiated for open-ended JSON
  // values (entity fields), so the form is typed at this one boundary and re-typed as `T`.
  const form = useForm<FormShape>(() => withOld(initial, old ?? {}) as unknown as FormShape);
  const data = form.data as unknown as T;
  return {
    data,
    set: (key, value) => {
      form.setData((previous) => ({ ...previous, [key]: value as FormDataConvertibleValue }));
    },
    update: (updater) => {
      form.setData((previous) => updater(previous as unknown as T) as unknown as FormShape);
    },
    processing: form.processing,
    isDirty: form.isDirty,
    errors,
    error: (key) => errorList(errors, key),
    transform: (callback) => {
      form.transform((current) => callback(current as unknown as T));
    },
    submit: (method, url, options = {}) => {
      form.submit(method, url, { preserveScroll: true, ...options });
    },
  };
}
