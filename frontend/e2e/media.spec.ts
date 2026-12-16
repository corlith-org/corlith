import { deflateSync } from "node:zlib";
import type { Page } from "@playwright/test";
import { expect, login, logout, submit, test, unique } from "./support";

/**
 * File and image uploads against the real stack: who may upload (a role an administrator
 * assigns, never `anonymous` or `authenticated`), the image field of the content form from
 * upload to the public page, and what happens to files that try to run script.
 */
const PASSWORD = "e2e-password-0123456789";
const ADMIN_ACCESS_TITLE = "Use the administration interface";
const ALT = "A tiny test pixel";

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k += 1) {
    c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  return c >>> 0;
});

function crc32(bytes: Buffer): number {
  let c = 0xffffffff;
  for (const byte of bytes) {
    c = (CRC_TABLE[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type: string, data: Buffer): Buffer {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, crc]);
}

/** A valid 2x2 RGB PNG, built here so the spec depends on no fixture file. */
function png(): Buffer {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(2, 0);
  header.writeUInt32BE(2, 4);
  header[8] = 8; // bit depth
  header[9] = 2; // colour type: RGB
  const row = Buffer.from([0, 255, 0, 0, 0, 255, 0]);
  const pixels = Buffer.concat([row, row.subarray(0, 1), Buffer.from([0, 0, 255, 255, 255, 0])]);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(pixels)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const SVG = '<svg xmlns="http://www.w3.org/2000/svg"><script>window.__pwned=1</script></svg>';

async function xsrf(page: Page): Promise<string> {
  const cookie = (await page.context().cookies()).find((item) => item.name === "XSRF-TOKEN");
  return decodeURIComponent(cookie?.value ?? "");
}

/** `POST /admin/media` the way the page does it, from the page's session. */
async function postFile(page: Page, name: string, mimeType: string, buffer: Buffer) {
  return page.request.post("/admin/media", {
    headers: { "X-XSRF-TOKEN": await xsrf(page), Accept: "application/json" },
    multipart: { file: { name, mimeType, buffer } },
  });
}

async function createImageSubtype(page: Page, label: string): Promise<string> {
  await page.goto("/admin/structure/content/new");
  await page.locator("#label").fill(label);
  const machineName = await page.locator("#name").inputValue();
  await page.getByRole("button", { name: "Add field" }).click();
  await page.locator("#def-0-label").fill("Photo");
  await page.locator("#def-0-type").selectOption("image");
  await expect(page.getByRole("checkbox", { name: "Alternative text is required" })).toBeChecked();
  await page.getByRole("button", { name: "Save subtype" }).click();
  await expect(page.getByRole("link", { name: label, exact: true })).toBeVisible();
  return machineName;
}

async function createRole(page: Page, label: string): Promise<void> {
  await page.goto("/admin/people/roles");
  await page.getByRole("link", { name: "Add role" }).click();
  await page.getByLabel("Label").fill(label);
  await submit(page, () => page.getByRole("button", { name: "Save role" }).click());
  await page.goto("/admin/people/roles");
  await expect(page.getByRole("link", { name: label, exact: true })).toBeVisible();
}

async function grant(page: Page, role: string, titles: string[]): Promise<void> {
  await page.goto("/admin/people/permissions");
  for (const title of titles) {
    await page.getByRole("checkbox", { name: `${role}: ${title}` }).check();
  }
  await submit(page, () => page.getByRole("button", { name: "Save permissions" }).click());
  await page.goto("/admin/people/permissions");
  for (const title of titles) {
    await expect(page.getByRole("checkbox", { name: `${role}: ${title}` })).toBeChecked();
  }
}

async function createUser(page: Page, username: string, role: string | null): Promise<void> {
  await page.goto("/admin/people/new");
  await page.getByLabel("Username").fill(username);
  await page.getByLabel("Email").fill(`${username}@example.com`);
  if (role !== null) {
    await page.getByRole("checkbox", { name: role, exact: true }).check();
  }
  await page.getByLabel("Password", { exact: false }).fill(PASSWORD);
  await submit(page, () => page.getByRole("button", { name: "Save" }).click());
  await page.goto(`/admin/people?q=${username}`);
  await expect(page.getByRole("link", { name: username })).toBeVisible();
}

test.describe.configure({ mode: "serial" });

test.describe("files and images", () => {
  const subtypeLabel = unique("Gallery");
  const role = unique("media_editor");
  const editor = unique("uploader");
  // A self-registered account has no roles. Registration needs the mail catcher
  // (`accounts.spec.ts`); an account without roles made on the People page is the same
  // principal for this purpose: signed in, holding only what `authenticated` holds.
  const plain = unique("plainuser");
  let subtype = "";
  let fileUrl = "";

  test("setup: only an administrator-assigned role can hold the upload permission", async ({ page }) => {
    await login(page);
    subtype = await createImageSubtype(page, subtypeLabel);
    await createRole(page, role);

    await page.goto("/admin/people/permissions");
    for (const title of ["Upload files", "Administer files"]) {
      for (const broad of ["Anonymous user", "Authenticated user"]) {
        const cell = page.getByRole("checkbox", { name: `${broad}: ${title}` });
        await expect(cell).toBeDisabled();
        await expect(cell).not.toBeChecked();
        // Visitors get the general restricted-permission reason; every signed-in user gets
        // the trusted-roles reason.
        await expect(cell).toHaveAccessibleDescription(
          broad === "Anonymous user"
            ? /cannot be granted to visitors who are not signed in/
            : /only to roles an administrator assigns/,
        );
      }
    }

    await grant(page, role, [ADMIN_ACCESS_TITLE, "Upload files", `${subtypeLabel}: create new`, `${subtypeLabel}: edit own`]);
    await createUser(page, editor, role);
    await createUser(page, plain, null);
    await logout(page);
  });

  test("an editor uploads an image into an image field and the public page shows it", async ({ page }) => {
    await login(page, editor, PASSWORD);
    const title = unique("Photo post");
    await page.goto(`/admin/content/content/new/${subtype}`);
    await page.getByLabel("Title", { exact: true }).fill(title);

    const picker = page.getByLabel("Photo", { exact: true });
    await expect(picker).toHaveAttribute("type", "file");
    await picker.setInputFiles({ name: "pixel.png", mimeType: "image/png", buffer: png() });
    await expect(page.getByRole("status").filter({ hasText: "Uploaded pixel.png." })).toBeAttached();
    await expect(page.locator("img.file-input__thumb")).toHaveAttribute("src", /^\/files\//);

    // Alternative text is required: the field refuses to be saved without it.
    const alt = page.getByRole("textbox", { name: "Alternative text" });
    await expect(alt).toHaveAttribute("required", "");
    await alt.fill(ALT);
    await page.getByRole("checkbox", { name: "Published" }).check();
    await submit(page, () => page.getByRole("button", { name: "Save" }).click());

    await page.goto(`/admin/content/content?q=${encodeURIComponent(title)}`);
    await page.getByRole("link", { name: title, exact: true }).click();
    // The saved value comes back with its thumbnail and alternative text.
    await expect(page.getByRole("textbox", { name: "Alternative text" })).toHaveValue(ALT);
    const id = /\/admin\/content\/content\/([^/]+)\/edit/.exec(page.url())?.[1] ?? "";

    await page.goto(`/content/${id}`);
    const image = page.getByRole("img", { name: ALT });
    await expect(image).toBeVisible();
    const src = (await image.getAttribute("src")) ?? "";
    expect(src).toMatch(/^\/files\//);
    await expect.poll(() => image.evaluate((element) => (element as HTMLImageElement).naturalWidth)).toBeGreaterThan(0);
    fileUrl = src;

    // The library lists it for its owner, with a usage count.
    await page.goto("/admin/media");
    await expect(page.getByRole("row", { name: /pixel\.png/ })).toContainText("1 time");
    await logout(page);
  });

  test("an SVG with a script is refused and nothing ever runs", async ({ page }) => {
    await login(page, editor, PASSWORD);
    await page.goto(`/admin/content/content/new/${subtype}`);
    const picker = page.getByLabel("Photo", { exact: true });
    await picker.setInputFiles({ name: "evil.svg", mimeType: "image/svg+xml", buffer: Buffer.from(SVG) });
    // Either the page's own check or the server's refusal: SVG is not an accepted type.
    await expect(page.getByRole("alert").first()).toBeVisible();
    await expect(page.getByRole("textbox", { name: "Alternative text" })).toHaveCount(0);

    // The server decides: the same file sent directly is refused too.
    const refused = await postFile(page, "evil.svg", "image/svg+xml", Buffer.from(SVG));
    expect(refused.status()).toBe(422);
    const body = (await refused.json()) as { error: { fields?: { file?: string[] } } };
    expect(body.error.fields?.file?.length ?? 0).toBeGreaterThan(0);

    // A stored file is served as inert bytes.
    const served = await page.request.get(fileUrl);
    expect(served.status()).toBe(200);
    expect(served.headers()["x-content-type-options"]).toBe("nosniff");
    expect(served.headers()["content-security-policy"]).toContain("sandbox");
    // Not opened in the browser's own file viewer: that document styles itself inline, which
    // the file route's `default-src 'none'` policy rightly blocks and the guard would report.
    expect((await served.body()).subarray(1, 4).toString("latin1")).toBe("PNG");
    expect(await page.evaluate(() => (window as unknown as { __pwned?: unknown }).__pwned)).toBeUndefined();
    await logout(page);
  });

  test("an account without roles cannot reach the library or upload", async ({ page }) => {
    await login(page, plain, PASSWORD);
    await page.goto("/admin/media");
    await expect(page.getByRole("heading", { level: 1, name: "Access denied" })).toBeVisible();
    const refused = await postFile(page, "pixel.png", "image/png", png());
    expect(refused.status()).toBe(403);
    expect(await page.evaluate(() => (window as unknown as { __pwned?: unknown }).__pwned)).toBeUndefined();
    await logout(page);
  });
});
