/**
 * The content security policy of the demo. It is served from the address of a real site, whose cookies
 * the browser would send along, so the page may ask for nothing outside its own folder. The page
 * itself carries the policy (`vite.demo.config.ts`); whoever serves the folder sends it too, with the
 * folder's full address, which a page cannot know when it is built (`folder` below).
 */
const RULES = ["script-src", "style-src", "img-src", "font-src", "connect-src"] as const;

/** `folder`: where the demo is served from, as `https://example.org/try/`; its whole origin when left out. */
export function demoPolicy(folder = "'self'"): string {
  return ["default-src 'none'", ...RULES.map((name) => `${name} ${folder}${name === "img-src" ? " data:" : ""}`), "base-uri 'none'", "form-action 'none'"].join("; ");
}
