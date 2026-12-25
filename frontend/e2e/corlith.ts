import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

/**
 * The command line of the site under test, for what no page of the administration does (an import).
 * In the end-to-end stack it runs in the container of the application; with `E2E_CORLITH`, the
 * path of the program, it runs here, with the settings of the environment (docs/guide/quality.md).
 */
const PROGRAM = process.env.E2E_CORLITH;
const COMPOSE_FILE = process.env.E2E_COMPOSE_FILE ?? path.resolve(import.meta.dirname, "../../compose.e2e.yaml");

function inApp(args: readonly string[], input?: string): string {
  return execFileSync("docker", ["compose", "-f", COMPOSE_FILE, "exec", "-T", "app", ...args], { encoding: "utf8", input, timeout: 120_000 });
}

/** Run a command and return what it prints. */
export function corlith(...args: string[]): string {
  if (PROGRAM === undefined) {
    return inApp(["corlith", ...args]);
  }
  return execFileSync(PROGRAM, args, { encoding: "utf8", timeout: 120_000, cwd: process.env.E2E_CORLITH_DIR });
}

/** Put a file where the command line can read it: its path there. */
export function place(name: string, content: string): string {
  if (PROGRAM === undefined) {
    const file = `/tmp/${name}`;
    inApp(["sh", "-c", `cat > ${file}`], content);
    return file;
  }
  const file = path.join(mkdtempSync(path.join(tmpdir(), "corlith-e2e-")), name);
  writeFileSync(file, content);
  return file;
}
