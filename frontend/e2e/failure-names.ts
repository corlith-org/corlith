import path from "node:path";
import type { Reporter, TestCase, TestResult } from "@playwright/test/reporter";

/**
 * Names each failed test in an error annotation on GitHub: a job's log needs a sign-in there,
 * annotations do not. They are public, so only the test's name and place are given, never what
 * it printed or compared (as `xtask/src/failures.rs` does for the Rust tests).
 */
export default class FailureNames implements Reporter {
  onTestEnd(test: TestCase, result: TestResult) {
    if (process.env.GITHUB_ACTIONS !== "true" || test.outcome() !== "unexpected" || result.retry < test.retries) {
      return;
    }
    const engine = test.parent.project()?.name ?? "";
    const file = path.relative(process.cwd(), test.location.file);
    const name = `[${engine}] ${file}:${test.location.line} ${test.title}`;
    const oneLine = name.replaceAll("%", "%25").replaceAll("\r", "%0D").replaceAll("\n", "%0A");
    process.stdout.write(`\n::error title=Browser test failed::${oneLine}\n`);
  }

  printsToStdio() {
    return false;
  }
}
