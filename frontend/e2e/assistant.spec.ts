import { expect, login, test } from "./support";

/**
 * The plugin assistant streams its progress over a same-origin `fetch`. This stack has no
 * model provider, so the server half is checked against the real server's refusal (proving
 * session and CSRF pass for the streamed request), and the browser half with the stream
 * answered by the test — under the production content security policy (the guard of every
 * spec fails the test on any violation).
 */

const EVENTS = [
  { type: "round", round: 1 },
  { type: "text", text: "Planning a greeter." },
  { type: "tool", name: "submit_plugin_draft" },
  {
    type: "draft",
    draft: {
      summary: "Greets visitors.",
      requested_capabilities: [{ capability: "log", reason: "Log greetings." }],
      dependencies: [],
      capability_changes: null,
      warnings: [],
      files: [{ path: "plugin.toml", content: 'id = "greeter"' }],
    },
  },
];

function ndjson(events: unknown[]): string {
  return events.map((event) => `${JSON.stringify(event)}\n`).join("");
}

test.describe("plugin assistant", () => {
  test("the streamed request passes session and CSRF checks on the real server", async ({ page }) => {
    await login(page);
    await page.goto("/admin/assistant");
    await expect(page.getByText("The assistant is not configured")).toBeVisible();
    const answers = await page.evaluate(async () => {
      const token = decodeURIComponent(/(?:^|; )XSRF-TOKEN=([^;]*)/.exec(document.cookie)?.[1] ?? "");
      const send = async (headers: Record<string, string>) => {
        const response = await fetch("/admin/assistant/stream", {
          method: "POST",
          credentials: "same-origin",
          headers: { "Content-Type": "application/json", ...headers },
          body: JSON.stringify({ instructions: "Greet", plugin_id: "greeter" }),
        });
        const text = await response.text();
        let body: { error?: { code?: string; fields?: Record<string, string[]> } } = {};
        try {
          body = JSON.parse(text) as typeof body;
        } catch {
          // An HTML error page.
        }
        return { status: response.status, type: response.headers.get("Content-Type") ?? "", body };
      };
      return { withToken: await send({ "X-XSRF-TOKEN": token }), withoutToken: await send({}) };
    });
    // Accepted by session and CSRF checks, then refused because no provider is configured.
    expect(answers.withToken.status).toBe(422);
    expect(answers.withToken.body.error?.fields?.instructions?.[0]).toContain("not configured");
    // Without the header the CSRF check refuses it before anything else runs.
    expect(answers.withoutToken.status).toBe(403);
    expect(answers.withoutToken.type).not.toContain("ndjson");
  });

  test.describe("with a configured provider", () => {
    test.beforeEach(async ({ page }) => {
      await login(page);
      // Present the page as configured; the stream itself is answered per test.
      await page.route("**/admin/assistant", async (route) => {
        if (route.request().method() !== "GET") {
          await route.continue();
          return;
        }
        const response = await route.fetch();
        const body = (await response.text()).replace(/"configured":false/, '"configured":true');
        await route.fulfill({ response, body });
      });
      await page.goto("/admin/assistant");
      await page.getByLabel("Plugin id").fill("greeter");
      await page.getByLabel("What should the plugin do?").fill("Greet visitors");
    });

    test("shows progress events and the finished draft", async ({ page }) => {
      let xsrf: string | undefined;
      await page.route("**/admin/assistant/stream", async (route) => {
        xsrf = await route.request().headerValue("x-xsrf-token") ?? undefined;
        await route.fulfill({ status: 200, contentType: "application/x-ndjson; charset=utf-8", body: ndjson(EVENTS) });
      });
      await page.getByRole("button", { name: "Generate draft" }).click();
      const draft = page.getByRole("region", { name: "Draft plugin" });
      await expect(draft.getByText("Greets visitors.")).toBeVisible();
      await expect(draft.getByRole("button", { name: "plugin.toml" })).toHaveAttribute("aria-pressed", "true");
      expect(xsrf).toBeTruthy();
    });

    test("cancel stops waiting and says so", async ({ page }) => {
      let release: () => void = () => undefined;
      const held = new Promise<void>((resolve) => {
        release = resolve;
      });
      await page.route("**/admin/assistant/stream", async (route) => {
        await held;
        await route.abort().catch(() => undefined);
      });
      await page.getByRole("button", { name: "Generate draft" }).click();
      await expect(page.getByRole("region", { name: "Generating" })).toBeVisible();
      await expect(page.getByLabel("What should the plugin do?")).toBeDisabled();
      await page.getByRole("button", { name: "Cancel" }).click();
      await expect(page.getByText("Generation cancelled")).toBeVisible();
      await expect(page.getByRole("button", { name: "Generate draft" })).toBeEnabled();
      release();
    });

    test("a failure event is shown as an error", async ({ page }) => {
      await page.route("**/admin/assistant/stream", async (route) => {
        await route.fulfill({
          status: 200,
          contentType: "application/x-ndjson",
          body: ndjson([{ type: "round", round: 1 }, { type: "error", code: "internal", message: "Something went wrong.", fields: {} }]),
        });
      });
      await page.getByRole("button", { name: "Generate draft" }).click();
      const alert = page.getByRole("alert").filter({ hasText: "The draft could not be generated" });
      await expect(alert).toContainText("Something went wrong.");
    });
  });
});
