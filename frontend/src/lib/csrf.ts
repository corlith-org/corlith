/**
 * The client side of the site's CSRF protection. Inertia's XHR client reads the readable
 * `XSRF-TOKEN` cookie the server sets and sends it as `X-XSRF-TOKEN` on every same-origin
 * request (JSON and multipart alike).
 */
import { HttpResponseError, XhrHttpClient, type HttpClientOptions, type HttpRequestConfig, type HttpResponse } from "@inertiajs/core";

/** These are the client's defaults; they are pinned here because the server contract names them. */
export const HTTP_OPTIONS: HttpClientOptions = {
  xsrfCookieName: "XSRF-TOKEN",
  xsrfHeaderName: "X-XSRF-TOKEN",
};

/** Whether `error` is the server's refusal of a request for its CSRF token alone: the `Error` page with code `csrf`. */
function refusedForToken(error: unknown): boolean {
  if (!(error instanceof HttpResponseError) || error.response.status !== 403 || error.response.headers["x-inertia"] === undefined) {
    return false;
  }
  try {
    const page = JSON.parse(error.response.data) as { component?: unknown; props?: { code?: unknown } } | null;
    return page?.component === "Error" && page.props?.code === "csrf";
  } catch {
    return false;
  }
}

/** Names the page a form is sent from: where the server leads back to when it refuses the input. */
export const FROM_HEADER = "X-Corlith-From";

/**
 * `config` naming the page on the screen. `Referer` would say the same, but a page about
 * credentials sends none, and whoever mistyped there would be led to the front page.
 */
function namingPage(config: HttpRequestConfig): HttpRequestConfig {
  const { origin, pathname, search } = window.location;
  if (config.method === "get" || new URL(config.url, window.location.href).origin !== origin) {
    return config;
  }
  return { ...config, headers: { ...config.headers, [FROM_HEADER]: pathname + search } };
}

/** Where the site's sign-out buttons post. */
export const LOGOUT_URL = "/logout";

/** How often a request refused only for its token is sent again. */
function repeats({ method, url }: HttpRequestConfig): number {
  return method === "post" && new URL(url, window.location.href).pathname === LOGOUT_URL ? 2 : 1;
}

/**
 * Inertia's client, sending a request refused only for its token once more. The refusal changed
 * nothing, and the browser has the cookies a second attempt needs: the refusal set them, or, when
 * it is that of a sign-out whose session another request ended, that request's answer did. The
 * form is still on screen meanwhile, so nothing typed is lost. A second refusal is shown like any
 * other error.
 *
 * But a sign-out is sent a third time. When the other request's answer had not arrived by the
 * second attempt, that one named a session that is gone, and its refusal set the cookies of a new
 * one. The third ends whatever session the browser names by then, so the page it leads to never
 * says "signed out" to somebody who still is signed in (fifty-second review AS2).
 */
export class SiteHttpClient extends XhrHttpClient {
  protected override async doRequest(config: HttpRequestConfig): Promise<HttpResponse> {
    const named = namingPage(config);
    for (let left = repeats(config); ; left -= 1) {
      try {
        return await super.doRequest(named);
      } catch (error) {
        if (left === 0 || !refusedForToken(error)) {
          throw error;
        }
      }
    }
  }
}
