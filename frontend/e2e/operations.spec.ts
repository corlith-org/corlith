import { confirm, createSubtype, expect, login, submit, test, unique } from "./support";

test.describe("jobs and caches", () => {
  test.beforeEach(async ({ page }) => {
    await login(page);
  });

  test("an unpublished page is gone for visitors at once, though they had it cached", async ({ page, browser }, testInfo) => {
    const subtype = await createSubtype(page, unique("Cached"));
    const title = unique("Story");
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    await page.goto(`/admin/content/content?subtype=${subtype}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
    const id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";
    expect(id).not.toBe("");

    // A visitor who is not signed in sees it, twice (the second time from the cache).
    const visitor = await browser.newContext({ baseURL: testInfo.project.use.baseURL });
    const visitorPage = await visitor.newPage();
    for (let visit = 0; visit < 2; visit += 1) {
      const response = await visitorPage.goto(`/content/${id}`);
      expect(response?.status()).toBe(200);
      await expect(visitorPage.getByRole("heading", { level: 1, name: title })).toBeVisible();
      // Whoever asks, the browser is told to ask the server again.
      expect(response?.headers()["cache-control"]).toBe("no-store");
    }

    // The editor unpublishes it: the visitor's very next request no longer gets it.
    await page.getByRole("checkbox", { name: "Published" }).uncheck();
    await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
    const gone = await visitorPage.goto(`/content/${id}`);
    expect(gone?.status()).toBe(404);
    await expect(visitorPage.getByRole("heading", { level: 1, name: title })).toHaveCount(0);
    await visitor.close();

    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await confirm(page, `Delete ${title}`, "Delete");
  });

  test("the jobs page shows queues, schedules and jobs, and finished jobs can be deleted (audited)", async ({ page }) => {
    await page.goto("/admin/jobs");
    await expect(page.getByRole("heading", { level: 1, name: "Background jobs" })).toBeVisible();
    const queues = page.getByRole("table", { name: "Jobs per queue and state" });
    await expect(queues.getByRole("rowheader", { name: "default" })).toBeVisible();
    const schedules = page.getByRole("table", { name: "Schedules" });
    await expect(schedules.getByText("module:kernel/kernel.jobs_prune")).toBeVisible();
    await expect(schedules.getByText("module:kernel/kernel.plugins_maintain")).toBeVisible();

    // Filter, then reset.
    await page.getByRole("combobox", { name: "State" }).selectOption("succeeded");
    await page.getByRole("button", { name: "Filter" }).click();
    await page.waitForURL(/\/admin\/jobs\?state=succeeded/);
    await page.getByRole("link", { name: "Reset" }).click();
    await page.waitForURL(/\/admin\/jobs$/);

    // Delete every finished job (only those: running and waiting jobs are refused).
    const form = page.getByRole("form", { name: "Delete finished jobs" });
    await form.getByRole("combobox", { name: "Delete" }).selectOption("succeeded");
    await form.getByRole("spinbutton").fill("0");
    await confirm(page, "Delete the chosen jobs", "Delete…");
    await expect(page.getByText(/Deleted \d+ succeeded jobs?\./)).toBeVisible();

    await page.goto("/admin/audit");
    await page.getByRole("combobox", { name: "Change" }).selectOption("job.");
    await page.getByRole("button", { name: "Filter" }).click();
    await page.waitForURL(/\/admin\/audit\?action=job\./);
    await expect(page.getByRole("row").filter({ hasText: "job.purge" }).first()).toBeVisible();
  });

  test("clearing the caches is audited", async ({ page }) => {
    await page.goto("/admin/caches");
    await expect(page.getByRole("heading", { level: 1, name: "Caches" })).toBeVisible();
    await expect(page.getByText("Memory in front of the shared database")).toBeVisible();
    await expect(page.getByText("Pages served from the cache")).toBeVisible();
    await confirm(page, "Clear caches", "Clear caches");
    await expect(page.getByText("Every cache was cleared.")).toBeVisible();

    await page.goto("/admin/audit");
    await page.getByRole("combobox", { name: "Change" }).selectOption("cache.");
    await page.getByRole("button", { name: "Filter" }).click();
    await page.waitForURL(/\/admin\/audit\?action=cache\./);
    await expect(page.getByRole("row").filter({ hasText: "cache.clear" }).first()).toBeVisible();
  });
});
