/**
 * What the site styles panel asks of the server: one request.
 *
 * `POST /admin/design/site-styles` with `{ value: SiteStyles, before: SiteStyles }`, for people
 * with `design.site.administer`. `before` is what the edit started from: when the stored styles are
 * not equal to it the answer is 409, so nobody's change is written over. `{ saved_at: string }`
 * when stored; otherwise the usual report, with the reasons on `fields`. Existing pages are not
 * touched: a name still used by a page may be taken away, and the page then falls back.
 */
import { fallbackMessages, messageId } from "../../lib/messages";
import { postJson, StreamError } from "../../lib/stream";
import type { SiteStyles } from "../../types/design";

export const SITE_STYLES_URL = "/admin/design/site-styles";

export type SiteSaved = { done: true } | { done: false; problem: string };

export interface SiteStylesBackend {
  save: (value: SiteStyles, before: SiteStyles) => Promise<SiteSaved>;
}

const say = (id: string) => fallbackMessages().format(id);

export const siteStylesBackend: SiteStylesBackend = {
  async save(value, before) {
    try {
      await postJson(SITE_STYLES_URL, { value, before });
      return { done: true };
    } catch (error) {
      if (!(error instanceof StreamError)) {
        return { done: false, problem: say(messageId("admin-design-save-unreachable")) };
      }
      if (error.status === 409) {
        return { done: false, problem: say(messageId("admin-design-site-changed")) };
      }
      if (error.status === 0 || error.status === 401) {
        return { done: false, problem: say(messageId("admin-design-signed-out")) };
      }
      return { done: false, problem: Object.values(error.fields).flat()[0] ?? error.message };
    }
  },
};
