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

/**
 * Inertia's client, sending a request refused only for its token once more. The refusal reached
 * no handler, and it set the cookies a second attempt needs; the form is still on screen
 * meanwhile, so nothing typed is lost. A second refusal is shown like any other error.
 */
export class SiteHttpClient extends XhrHttpClient {
  protected override async doRequest(config: HttpRequestConfig): Promise<HttpResponse> {
    try {
      return await super.doRequest(config);
    } catch (error) {
      if (!refusedForToken(error)) {
        throw error;
      }
      return super.doRequest(config);
    }
  }
}
