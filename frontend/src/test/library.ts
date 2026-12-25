/** The admin's lists as the server answers them to the designer (unit tests and Playwright). */
import type { FileView } from "../types/contract";

const uuid = (n: number) => `0190a000-0000-7000-8000-${String(n).padStart(12, "0")}`;
const file = (n: number, filename: string, mime: string): FileView => ({
  id: uuid(n), filename, mime, size: 1000, width: null, height: null, visibility: "public", image: mime.startsWith("image/"), url: `/files/${uuid(n)}`, renditions: {}, created_at: "2026-12-01T10:00:00Z",
});
export const FILES: readonly FileView[] = [file(1, "bread.jpg", "image/jpeg"), file(2, "oven.jpg", "image/jpeg"), file(3, "baking.mp4", "video/mp4"), file(4, "bell.mp3", "audio/mpeg"), file(5, "words.vtt", "text/vtt"), file(6, "prices.pdf", "application/pdf")];
/** On the library's second page. */
export const OLDER = file(7, "old.jpg", "image/jpeg");
/** What the site takes; tests change it. */
export const UPLOAD = { allowed: true, max_bytes: 1_000_000, types: ["image/jpeg", "video/mp4", "audio/mpeg", "text/vtt"], extensions: ["jpg", "mp4", "mp3", "vtt"], url: "/admin/media" };
export const PICTURES = [uuid(1), uuid(2)] as const;

const PAGES: Record<string, { component: string; props: Record<string, unknown> }> = {
  "/admin/media?offset=0": { component: "Admin/Media/Index", props: { files: { items: FILES, total: 7, limit: 6, offset: 0 }, upload: UPLOAD } },
  "/admin/media?offset=6": { component: "Admin/Media/Index", props: { files: { items: [OLDER], total: 7, limit: 6, offset: 6 } } },
  "/admin/listings": { component: "Admin/Listings/Index", props: { listings: [{ name: "news", label: "News" }, { name: "events", label: "Events" }] } },
  "/admin/menus": { component: "Admin/Menus/Index", props: { menus: [{ name: "main", label: "Main menu" }] } },
  "/admin/terms": { component: "Admin/Terms/Index", props: { term_sets: [{ name: "tags", label: "Tags" }] } },
  "/admin/structure/content/page/edit": { component: "Admin/Structure/Form", props: { subtype: { fields: [{ name: "body", label: "Body" }, { name: "price", label: "Price" }] } } },
};

/** What the server says to `url`; `null` when it is none of the admin's lists. */
export function adminAnswer(url: string): object | null {
  if (url.startsWith("/admin/references?")) {
    return { items: [{ id: uuid(9), title: "Opening hours", subtype: "page", published: true }] };
  }
  if (url.endsWith("/design/render")) {
    // The site holds nothing for visitors.
    return { parts: {}, sheets: [] };
  }
  return PAGES[url] ?? null;
}

export function adminPage(url: string): Response | null {
  const answer = adminAnswer(url);
  return answer === null ? null : new Response(JSON.stringify(answer), { headers: { "content-type": "application/json" } });
}
