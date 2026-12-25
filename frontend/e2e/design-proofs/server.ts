/**
 * What the proofs run on: production builds of their pages, and a small server that answers with
 * the public site's exact security headers. The policy is read from the server's own source, so
 * a proof cannot pass under a policy the server does not send.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import type { Page } from "@inertiajs/core";
import react from "@vitejs/plugin-react";
import { build, type InlineConfig } from "vite";

const FRONTEND = resolve(import.meta.dirname, "../..");
export const REPOSITORY = resolve(FRONTEND, "..");

/** The production policy, from `content_security_policy_with_images` with no image host. */
export function productionPolicy(): string {
  const source = readFileSync(join(REPOSITORY, "crates/corlith-http/src/security.rs"), "utf8");
  const literal = /let Some\(dev\) = dev_server else \{\s*return format!\(\s*"([^"]+)"/.exec(source)?.[1];
  if (literal === undefined) {
    throw new Error("the production policy is no longer where the proofs read it (corlith-http/src/security.rs)");
  }
  return literal.replace(/\\\n\s*/g, "").replace("{images}", "");
}

const PAGE_HEADERS = {
  "content-security-policy": productionPolicy(),
  "x-frame-options": "DENY",
  "x-content-type-options": "nosniff",
};
/** Those of theme files, which design sheets take (docs/design/page-designer.md, 4.5). */
const SHEET_HEADERS = {
  "content-security-policy": "default-src 'none'; sandbox",
  "x-content-type-options": "nosniff",
  "cross-origin-resource-policy": "same-origin",
  "cache-control": "public, max-age=31536000, immutable",
};
const TYPES: Record<string, string> = { ".html": "text/html; charset=utf-8", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".png": "image/png" };

export interface Site {
  origin: string;
  /** Path → content; a test may add to it. */
  files: Map<string, string | Buffer>;
  close: () => Promise<void>;
}

/** `post` is told what is sent to an address. */
export async function serve(files: Map<string, string | Buffer>, post?: (path: string, body: string) => void): Promise<Site> {
  const server = createServer((request, response) => {
    const path = new URL(request.url ?? "/", "http://localhost").pathname;
    if (request.method === "POST" && post !== undefined) {
      let sent = "";
      request.on("data", (part: Buffer) => { sent += part.toString("utf8"); });
      request.on("end", () => {
        post(path, sent);
        response.writeHead(200, { "content-type": "application/json" }).end("{}");
      });
      return;
    }
    const body = files.get(path);
    const type = TYPES[extname(path)] ?? "text/html; charset=utf-8";
    const headers = type === "text/css" && !path.startsWith("/build/") ? SHEET_HEADERS : PAGE_HEADERS;
    response.writeHead(body === undefined ? 404 : 200, { ...headers, "content-type": body === undefined ? "text/plain" : type });
    response.end(body ?? "Not found");
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return {
    origin: `http://127.0.0.1:${(server.address() as AddressInfo).port}`,
    files,
    close: () =>
      new Promise((done) => {
        server.closeAllConnections();
        server.close(() => {
          done();
        });
      }),
  };
}

/** Build `input` as production does (minified, React's production build) into `outDir`. */
export async function bundle(input: string, outDir: string, options: { ssr?: boolean } = {}): Promise<void> {
  const config: InlineConfig = {
    configFile: false,
    root: FRONTEND,
    mode: "production",
    logLevel: "error",
    base: "/build/",
    plugins: [react()],
    // Playwright and Vitest set NODE_ENV=test, which would build React for development.
    define: { "process.env.NODE_ENV": JSON.stringify("production") },
    ssr: { noExternal: true },
    build: {
      outDir,
      emptyOutDir: true,
      manifest: options.ssr !== true,
      ...(options.ssr === true ? { ssr: input } : {}),
      rolldownOptions: { input, ...(options.ssr === true ? { output: { entryFileNames: "ssr.js" } } : {}) },
    },
  };
  const before = process.env.NODE_ENV;
  process.env.NODE_ENV = "production";
  try {
    await build(config);
  } finally {
    process.env.NODE_ENV = before;
  }
}

interface Chunk {
  file: string;
  css?: string[];
}

/** A client build in memory: its files by address, and the script and stylesheet of `input`. */
export async function built(input: string): Promise<{ files: Map<string, Buffer>; script: string; style: string }> {
  const dir = mkdtempSync(join(tmpdir(), "corlith-design-proofs-"));
  try {
    await bundle(input, dir);
    const files = new Map<string, Buffer>();
    for (const entry of readdirSync(dir, { recursive: true, withFileTypes: true })) {
      if (entry.isFile()) {
        const path = join(entry.parentPath, entry.name);
        files.set(`/build/${path.slice(dir.length + 1)}`, readFileSync(path));
      }
    }
    const manifest = JSON.parse(readFileSync(join(dir, ".vite/manifest.json"), "utf8")) as Record<string, Chunk>;
    const entry = manifest[input];
    const style = entry?.css?.[0];
    if (entry === undefined || style === undefined) {
      throw new Error(`${input} is not in its build`);
    }
    return { files, script: `/build/${entry.file}`, style: `/build/${style}` };
  } finally {
    rmSync(dir, { recursive: true });
  }
}

/** The bodies of `pages` by name, drawn by the render service's own function, and Corlith's built stylesheet. */
export async function rendered(pages: Record<string, Page>): Promise<{ bodies: Map<string, string>; style: string }> {
  const dir = mkdtempSync(join(tmpdir(), "corlith-design-proofs-"));
  try {
    await bundle("src/render.tsx", dir, { ssr: true });
    // In a Node of its own, as the service runs: Playwright's loader would `require` the module.
    const script = `
      const { renderPage } = await import(process.argv[1]);
      let input = "";
      for await (const chunk of process.stdin) input += chunk;
      const bodies = [];
      for (const [name, page] of Object.entries(JSON.parse(input))) bodies.push([name, (await renderPage(page)).body]);
      process.stdout.write(JSON.stringify(bodies));`;
    const output = execFileSync(process.execPath, ["--input-type=module", "-e", script, pathToFileURL(join(dir, "ssr.js")).href], { input: JSON.stringify(pages), encoding: "utf8", maxBuffer: 1 << 28 });
    const site = await built("src/main.tsx");
    return { bodies: new Map(JSON.parse(output) as [string, string][]), style: String(site.files.get(site.style)) };
  } finally {
    rmSync(dir, { recursive: true });
  }
}
