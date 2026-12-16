/**
 * The browser's English catalogues, compiled from the Fluent sources by the server's own
 * compiler (`cargo xtask catalogues` writes them; the `corlith-i18n` tests fail while they
 * are stale).
 */
import type { Translate } from "../hooks/useMessages";
import { isCatalogue, Messages } from "../lib/messages";
import admin from "./catalogues/en.admin.json";
import site from "./catalogues/en.public.json";

function load(data: unknown): Messages {
  if (!isCatalogue(data)) {
    throw new Error("not a catalogue: run `cargo xtask catalogues`");
  }
  return new Messages(data);
}

/** The admin catalogue (public and admin messages). */
export const ENGLISH = load(admin);
/** The public catalogue (what public and sign-in pages are sent). */
export const ENGLISH_PUBLIC = load(site);

/** `t` over the English catalogue, for helpers that take one. */
export const t: Translate = (id, args) => ENGLISH.format(id, args);
