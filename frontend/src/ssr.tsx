import createServer from "@inertiajs/react/server";
import { renderPage } from "./render";

/** Default port of the render service (the server's `ssr.url` points here). */
export const DEFAULT_PORT = 13714;

/**
 * Where the render service listens: `SSR_HOST` (default loopback only; the container sets
 * `0.0.0.0` on its private network, the port is never published) and `SSR_PORT`.
 */
export function listenOptions(env: Record<string, string | undefined>): { host: string; port: number } {
  const port = Number(env.SSR_PORT ?? DEFAULT_PORT);
  return {
    host: env.SSR_HOST ?? "127.0.0.1",
    port: Number.isInteger(port) && port > 0 && port < 65536 ? port : DEFAULT_PORT,
  };
}

// The render service: `POST /render` with a page object answers `{ head, body }`;
// `GET /health` answers 200 (the server's health check probes it).
// A failing render answers 500 (the server then renders in the browser) and keeps serving.
createServer(renderPage, listenOptions(process.env));
