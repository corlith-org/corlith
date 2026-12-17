import AxeBuilder from "@axe-core/playwright";
import type { Browser, Page, TestInfo } from "@playwright/test";
import { createSubtype, expect, login, logout, submit, test, unique } from "./support";

/**
 * Review stages: an administrator defines a stage set (draft, in review, published — live —
 * and retired; submit, publish under the own-work rule, retire with a note) for a new content
 * type. The author submits an item and may not publish it themselves; a second account finds
 * it in "Awaiting review" and publishes it; a newer version then waits as a pending version
 * while the published one stays public; retiring takes the published version down.
 */

const token = unique("s").slice(2).replace(/[^a-z0-9]/g, "");
const setName = `review_${token}`;
const setLabel = `Review ${token}`;
const subtypeLabel = `Reviewed ${token}`;
const title = `Staged ${token}`;
const reviewer = `reviewer_${token}`;
const PASSWORD = "e2e-password-0123456789";
let subtype = "";
let id = "";

const editUrl = () => `/admin/content/content/${id}/edit`;

/** The HTTP status a visitor who is not signed in gets for the item's public page. */
async function visitorStatus(browser: Browser, testInfo: TestInfo, heading?: string): Promise<number | undefined> {
  const visitor = await browser.newContext({ baseURL: testInfo.project.use.baseURL });
  const visitorPage = await visitor.newPage();
  const response = await visitorPage.goto(`/content/${id}`);
  if (heading !== undefined) {
    await expect(visitorPage.getByRole("heading", { level: 1, name: heading, exact: true })).toBeVisible();
  }
  const status = response?.status();
  await visitor.close();
  return status;
}

async function save(page: Page): Promise<void> {
  await submit(page, () => page.getByRole("button", { name: "Save", exact: true }).click());
}

test.describe.serial("review stages", () => {
  test("an administrator defines a stage set for a content type", async ({ page }) => {
    await login(page);
    subtype = await createSubtype(page, subtypeLabel);

    // A second account to review (the own-work rule keeps the author from publishing).
    await page.goto("/admin/people/new");
    await page.getByLabel("Username").fill(reviewer);
    await page.getByLabel("Email").fill(`${reviewer}@example.com`);
    await page.getByRole("checkbox", { name: "Administrator", exact: true }).check();
    await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());

    await page.goto("/admin/stages/new");
    await expect(page.getByRole("heading", { level: 1, name: "New stage set" })).toBeVisible();
    const basics = page.getByRole("region", { name: "The stage set" });
    await basics.getByRole("textbox", { name: "Name shown" }).fill(setLabel);
    await basics.getByRole("textbox", { name: "Key", exact: true }).fill(setName);

    // Stages: the new set starts with Draft and Published (live); add In review between them,
    // and Retired at the end.
    await page.getByRole("button", { name: "Add a stage" }).click();
    await page.getByRole("group", { name: "Stage 3" }).getByRole("textbox", { name: "Name shown" }).fill("In review");
    await expect(page.getByRole("group", { name: "Stage 3" }).getByRole("textbox", { name: "Key", exact: true })).toHaveValue("in_review");
    await page.getByRole("button", { name: "Move stage 3 up" }).click();
    await expect(page.getByRole("group", { name: "Stage 2" }).getByRole("textbox", { name: "Name shown" })).toHaveValue("In review");
    await page.getByRole("button", { name: "Add a stage" }).click();
    await page.getByRole("group", { name: "Stage 4" }).getByRole("textbox", { name: "Name shown" }).fill("Retired");
    await expect(page.getByRole("combobox", { name: "Starting stage" })).toHaveValue("draft");

    // Moves: publish from In review, under the own-work rule; the second becomes Retire, with a note.
    const publish = page.getByRole("group", { name: "Move 1" });
    await publish.getByRole("group", { name: "From" }).getByRole("checkbox", { name: "Draft" }).uncheck();
    await publish.getByRole("group", { name: "From" }).getByRole("checkbox", { name: "In review" }).check();
    await publish.getByRole("checkbox", { name: /own-work rule/ }).check();
    const retire = page.getByRole("group", { name: "Move 2" });
    await retire.getByRole("textbox", { name: "Name shown" }).fill("Retire");
    await expect(retire.getByRole("textbox", { name: "Key", exact: true })).toHaveValue("retire");
    await retire.getByRole("combobox", { name: "To" }).selectOption("retired");
    await retire.getByRole("checkbox", { name: "Needs a note" }).check();
    await page.getByRole("button", { name: "Add a move" }).click();
    const submitMove = page.getByRole("group", { name: "Move 3" });
    await submitMove.getByRole("textbox", { name: "Name shown" }).fill("Submit");
    await submitMove.getByRole("group", { name: "From" }).getByRole("checkbox", { name: "Draft" }).check();
    await submitMove.getByRole("combobox", { name: "To" }).selectOption("in_review");

    await page.getByRole("group", { name: "Content types" }).getByRole("checkbox", { name: subtypeLabel, exact: true }).check();

    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);

    const saved = page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/admin/stages");
    await page.getByRole("button", { name: "Save the stage set" }).click();
    await saved;
    await expect(page.getByText(/Created the stage set/)).toBeVisible();

    await page.goto("/admin/stages");
    const table = page.getByRole("table", { name: "Stage sets" });
    await expect(table.getByRole("link", { name: setLabel })).toHaveAttribute("href", `/admin/stages/${setName}`);
    await expect(table.getByRole("row", { name: new RegExp(setLabel) })).toContainText("3 moves");
    await logout(page);
  });

  test("the author submits an item: it stays unpublished, and they may not publish it themselves", async ({ page, browser }, testInfo) => {
    await login(page);
    await page.goto(`/admin/content/content/new/${subtype}`);
    // The stage decides whether the item is published: no Published checkbox.
    await expect(page.getByRole("checkbox", { name: "Published" })).toHaveCount(0);
    await expect(page.getByRole("region", { name: "Review stage" })).toContainText("A new item begins in Draft");
    await page.getByLabel("Title", { exact: true }).fill(title);
    await save(page);

    await page.goto(`/admin/content/content?subtype=${subtype}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    await page.waitForURL(/\/admin\/content\/content\/[^/]+\/edit$/);
    id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";
    expect(id).not.toBe("");
    await expect(page.getByRole("region", { name: "Review stage" })).toContainText("Stage: Draft");

    await page.getByRole("combobox", { name: "Move" }).selectOption("submit");
    await save(page);
    await page.goto(editUrl());
    await expect(page.getByRole("region", { name: "Review stage" })).toContainText("Stage: In review");
    await expect(page.getByRole("region", { name: "History" })).toContainText("Draft → In review");
    // The own-work rule: the author's publish move is shown, disabled, with the reason.
    const moves = page.getByRole("combobox", { name: "Move" });
    await expect(moves.getByRole("option", { name: /^Publish → Published/ })).toBeDisabled();
    await expect(moves.getByRole("option", { name: /someone else must make this move/ })).toHaveCount(1);
    const results = await new AxeBuilder({ page }).analyze();
    expect(results.violations).toEqual([]);

    // In review is not live: visitors do not see it.
    expect(await visitorStatus(browser, testInfo)).toBe(404);

    // The content list filters by stage.
    await page.goto(`/admin/content/content?subtype=${subtype}&stage=in_review`);
    await expect(page.getByRole("combobox", { name: "Stage" })).toHaveValue("in_review");
    await expect(page.getByRole("link", { name: title, exact: true })).toBeVisible();
    await page.goto(`/admin/content/content?subtype=${subtype}&stage=draft`);
    await expect(page.getByRole("link", { name: title, exact: true })).toHaveCount(0);
    await logout(page);
  });

  test("a reviewer publishes it from the review queue; a newer version waits while the published one stays public", async ({ page, browser }, testInfo) => {
    await login(page, reviewer, PASSWORD);
    await page.goto("/admin/review");
    await expect(page.getByRole("heading", { level: 1, name: "Awaiting review" })).toBeVisible();
    const queue = page.getByRole("table", { name: "Awaiting review" });
    await expect(queue.getByRole("row", { name: new RegExp(title) })).toContainText("In review");
    await queue.getByRole("link", { name: `Review ${title}` }).click();
    await page.waitForURL(/\/edit$/);

    await page.getByRole("combobox", { name: "Move" }).selectOption("publish");
    await save(page);
    expect(await visitorStatus(browser, testInfo, title)).toBe(200);

    // A newer version: the published one stays public while it waits.
    await page.goto(editUrl());
    await expect(page.getByRole("region", { name: "Review stage" })).toContainText("Stage: Published");
    await page.getByLabel("Title", { exact: true }).fill(`${title} v2`);
    await save(page);
    await page.goto(editUrl());
    const stage = page.getByRole("region", { name: "Review stage" });
    await expect(stage).toContainText("You are editing a pending version");
    await expect(stage).toContainText("waits in the stage Draft");
    await expect(page.getByLabel("Title", { exact: true })).toHaveValue(`${title} v2`);
    expect(await visitorStatus(browser, testInfo, title)).toBe(200);

    // Retiring takes the published version down; the move needs a note.
    await page.getByRole("region", { name: "The published version" }).getByRole("button", { name: "Retire → Retired" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "Retire", exact: true }).click();
    await expect(dialog.getByText("Write a note for this move.")).toBeVisible();
    await dialog.getByRole("textbox", { name: "Note" }).fill("Out of date");
    await submit(page, () => dialog.getByRole("button", { name: "Retire", exact: true }).click());
    expect(await visitorStatus(browser, testInfo)).toBe(404);

    await page.goto(editUrl());
    await expect(page.getByRole("region", { name: "History" })).toContainText("Out of date");
    await logout(page);
  });
});
