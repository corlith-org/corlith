/**
 * The demo as a web server gives it out: its own build, in a folder below the root, with the
 * policy a server of it sends. Every request is recorded, so that a test can tell that the page
 * asks for nothing outside its folder.
 *
 * By hand, after `npm run build:demo`: `node e2e/design-demo/site.ts [port]`. Node runs this file
 * as it is, so its imports name their extensions and it uses no syntax that needs compiling.
 */
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { demoPolicy } from "../../src/design/demo/policy.ts";

const FRONTEND = resolve(import.meta.dirname, "../..");
const FOLDER = "/page-designer/try/";
const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript",
  ".css": "text/css",
  ".json": "application/json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".webp": "image/webp",
  ".woff2": "font/woff2",
};

export interface DemoSite {
  /** The demo's folder, ending in a slash. */
  address: string;
  origin: string;
  requests: { method: string; path: string }[];
  close: () => Promise<void>;
}

/** The file of `dir` that `path` (as requested, query and all) names, if it is one of the folder's. */
function fileOf(dir: string, path: string): string | null {
  const [plain = ""] = path.split("?");
  if (!plain.startsWith(FOLDER)) {
    return null;
  }
  let name: string;
  try {
    name = decodeURIComponent(plain.slice(FOLDER.length));
  } catch {
    return null;
  }
  const file = resolve(dir, name === "" ? "index.html" : name);
  return !name.includes("\0") && file.startsWith(resolve(dir) + sep) && existsSync(file) && statSync(file).isFile() ? file : null;
}

/** Serve the build in `dir` on 127.0.0.1; port 0 is a free one. */
async function serveFolder(dir: string, port: number): Promise<DemoSite> {
  const requests: DemoSite["requests"] = [];
  let address = "";
  const server = createServer((request, response) => {
    const { method = "", url = "" } = request;
    requests.push({ method, path: url });
    const file = method === "GET" || method === "HEAD" ? fileOf(dir, url) : null;
    const headers = {
      "content-security-policy": `${demoPolicy(address)}; frame-ancestors 'self'`,
      "x-content-type-options": "nosniff",
      "content-type": file === null ? "text/plain" : (TYPES[extname(file)] ?? "application/octet-stream"),
    };
    response.writeHead(file === null ? 404 : 200, headers);
    response.end(file === null ? "Not found" : readFileSync(file));
  });
  await new Promise<void>((done, failed) => {
    server.once("error", failed);
    server.listen(port, "127.0.0.1", done);
  });
  const origin = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
  address = `${origin}${FOLDER}`;
  return {
    address,
    origin,
    requests,
    close: () =>
      new Promise((done) => {
        server.closeAllConnections();
        server.close(() => {
          done();
        });
      }),
  };
}

/** Build the demo as `npm run build:demo` does, into `outDir`. */
async function buildInto(outDir: string): Promise<void> {
  const { build } = await import("vite");
  const before = process.env.NODE_ENV;
  // Playwright sets NODE_ENV=test, which would build React for development.
  process.env.NODE_ENV = "production";
  try {
    await build({ configFile: join(FRONTEND, "vite.demo.config.ts"), mode: "production", logLevel: "error", build: { outDir, emptyOutDir: true } });
  } finally {
    process.env.NODE_ENV = before;
  }
}

let made: Promise<string> | null = null;

/** The folder of this process's one build, removed when the process ends. */
function builtOnce(): Promise<string> {
  made ??= (async () => {
    const dir = mkdtempSync(join(tmpdir(), "corlith-design-demo-"));
    process.once("exit", () => {
      rmSync(dir, { recursive: true, force: true });
    });
    await buildInto(dir);
    return dir;
  })();
  return made;
}

export async function demoSite(): Promise<DemoSite> {
  return serveFolder(await builtOnce(), 0);
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === import.meta.filename) {
  const dir = resolve(FRONTEND, "../public/demo");
  if (existsSync(join(dir, "index.html"))) {
    const site = await serveFolder(dir, Number(process.argv[2] ?? 0));
    console.log(site.address);
  } else {
    console.error("There is no build to serve: run `npm run build:demo` first.");
    process.exitCode = 1;
  }
}
