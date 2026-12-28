/**
 * Every page there is, and where its accessibility is checked. `src/accessible-pages.test.ts`
 * fails when a page of `src/pages` or of docs/PAGES.md is not in here: a new page gets its line
 * with the page itself.
 */

/** What `accessible-site.ts` puts on the site: something of every kind to look at. */
export interface Arranged {
  type: string;
  item: string;
  french: string;
  set: string;
  term: string;
  listing: string;
  file: string;
  account: string;
  card: string;
  agent: string;
  request: string;
  imported: string;
  audit: string;
  event: string;
  job: string;
}

type Address = (site: Arranged) => string;

/** Opened by `a11y.spec.ts` in every view, in English and in French. */
export interface Opened {
  /** Its addresses: states of a page that an address opens are more than one. */
  at: readonly (string | Address)[];
  /** Whom the page is for: an administrator unless given. */
  as?: "visitor";
}

/** Reached only in the course of something: the spec that does it checks the page there. */
export interface Elsewhere {
  spec: string;
  /** The check, as it stands in that spec. */
  check: string;
}

const visitor = (...at: Opened["at"]): Opened => ({ at, as: "visitor" });
const admin = (...at: Opened["at"]): Opened => ({ at });
const during = (spec: string, check: string): Elsewhere => ({ spec, check });

/** Another developer's specs, which have a helper of their own (`fairs.ts`). */
const ofPlugins = (spec: string): Elsewhere => during(spec, "expect(await violations(page)");

export const PAGES: Readonly<Record<string, Opened | Elsewhere>> = {
  "Admin/Account/Security": admin("/admin/account/security"),
  "Admin/Account/Tokens": admin("/admin/account/tokens"),
  "Admin/Agents/Index": admin("/admin/agents"),
  "Admin/Agents/Show": admin((site) => `/admin/agents/${site.agent}`),
  "Admin/Approvals/Index": admin("/admin/approvals", "/admin/approvals?all=1"),
  "Admin/Approvals/Show": admin((site) => `/admin/approvals/${site.request}`),
  "Admin/Assistant": admin("/admin/assistant"),
  "Admin/Audit/Index": admin("/admin/audit", "/admin/audit?q=nothing-like-it"),
  "Admin/Audit/Show": admin((site) => `/admin/audit/${site.audit}`),
  "Admin/Caches/Index": admin("/admin/caches"),
  "Admin/Config/Index": admin("/admin/config"),
  "Admin/ConfigTranslation/Edit": admin((site) => `/admin/config-translation?language=fr&document=listing.${site.listing}`),
  "Admin/ConfigTranslation/Index": admin("/admin/config-translation"),
  "Admin/Content/Form": admin(
    (site) => `/admin/content/content/new/${site.type}`,
    (site) => `/admin/content/content/${site.item}/edit`,
    (site) => `/admin/content/content/${site.french}/edit`,
    (site) => `/admin/content/term/${site.term}/edit`,
  ),
  "Admin/Content/Index": admin("/admin/content/content", "/admin/content/content?q=nothing-like-it"),
  "Admin/Content/References": admin((site) => `/admin/content/term/${site.term}/references`),
  "Admin/Content/Revisions": admin((site) => `/admin/content/content/${site.item}/revisions`),
  "Admin/Content/Scheduled": admin("/admin/scheduled"),
  "Admin/Content/ShareLinks": admin((site) => `/admin/content/content/${site.item}/share-links`),
  "Admin/Content/Show": admin((site) => `/admin/content/content/${site.item}`),
  "Admin/Content/Translations": admin((site) => `/admin/content/content/${site.item}/translations`),
  "Admin/Dashboard": admin("/admin"),
  "Admin/Design/Edit": during("design-editor.spec.ts", "axe finds nothing: ${scheme}, a part selected"),
  "Admin/Display/EntryForm": admin((site) => `/admin/structure/content/${site.type}/entry-forms/default`),
  "Admin/Display/Index": admin((site) => `/admin/structure/content/${site.type}/display`),
  "Admin/Display/Presentation": admin((site) => `/admin/structure/content/${site.type}/presentations/full`),
  "Admin/Events/Index": admin("/admin/events", "/admin/events?q=nothing-like-it"),
  "Admin/Events/Show": admin((site) => `/admin/events/${site.event}`),
  "Admin/Imports/Index": admin("/admin/imports"),
  "Admin/Imports/Show": admin((site) => `/admin/imports/${site.imported}`),
  "Admin/Interface/Index": admin("/admin/interface?language=fr"),
  "Admin/Jobs/Index": admin("/admin/jobs", "/admin/jobs?state=failed"),
  "Admin/Jobs/Show": admin((site) => `/admin/jobs/${site.job}`),
  "Admin/Languages/Index": admin("/admin/languages"),
  "Admin/Listings/Form": admin("/admin/listings/new", (site) => `/admin/listings/${site.listing}`),
  "Admin/Listings/Index": admin("/admin/listings"),
  "Admin/Mail/Index": admin("/admin/mail"),
  "Admin/Media/Index": admin("/admin/media"),
  "Admin/Media/Rendition": admin("/admin/media/new-rendition", "/admin/media/renditions/medium"),
  "Admin/Media/Renditions": admin("/admin/media/renditions"),
  "Admin/Media/Show": admin((site) => `/admin/media/${site.file}`),
  "Admin/Menus/Form": admin("/admin/menus/main"),
  "Admin/Menus/Index": admin("/admin/menus"),
  "Admin/Paths/Aliases": admin("/admin/paths"),
  "Admin/Paths/Patterns": admin("/admin/paths/patterns"),
  "Admin/Paths/Plugins": admin("/admin/paths/plugins"),
  "Admin/Paths/Settings": admin("/admin/paths/settings"),
  "Admin/People/Card": admin((site) => `/admin/people/${site.account}/card`),
  "Admin/People/CardSettings": admin("/admin/people/cards"),
  "Admin/People/Form": admin("/admin/people/new", (site) => `/admin/people/${site.account}/edit`),
  "Admin/People/Index": admin("/admin/people", "/admin/people?q=nothing-like-it"),
  "Admin/People/Permissions": admin("/admin/people/permissions"),
  "Admin/People/PersonalData": admin("/admin/people/personal-data"),
  "Admin/People/RoleForm": admin("/admin/people/roles/new"),
  "Admin/People/Roles": admin("/admin/people/roles"),
  "Admin/Placements/Index": admin("/admin/placements"),
  "Admin/Plugins/Browse": during("browse.spec.ts", 'holdsEverywhere(page, "the list")'),
  "Admin/Plugins/BrowsePlugin": during("browse.spec.ts", 'holdsEverywhere(page, "a plugin")'),
  "Admin/Plugins/Index": admin("/admin/plugins"),
  "Admin/Plugins/Page": ofPlugins("plugins.spec.ts"),
  "Admin/Plugins/Show": ofPlugins("plugins.spec.ts"),
  "Admin/Plugins/Site": admin("/admin/plugins/site"),
  "Admin/Previews": admin("/admin/previews"),
  "Admin/Redirects/Index": admin("/admin/redirects"),
  "Admin/Search/Index": admin("/admin/search"),
  "Admin/SiteAssistant": admin("/admin/site-assistant"),
  "Admin/Stages/Form": admin("/admin/stages/new"),
  "Admin/Stages/Index": admin("/admin/stages"),
  "Admin/Stages/Queue": admin("/admin/review"),
  "Admin/Structure/Form": admin("/admin/structure/content/new", (site) => `/admin/structure/content/${site.type}/edit`),
  "Admin/Structure/Index": admin("/admin/structure"),
  "Admin/Terms/Index": admin("/admin/terms"),
  "Admin/Terms/Tree": admin((site) => `/admin/terms/${site.set}`),
  "Admin/TextFormats/Form": admin("/admin/text-formats/basic"),
  "Admin/TextFormats/Index": admin("/admin/text-formats"),
  "Admin/Themes/Index": admin("/admin/themes"),
  "Admin/Themes/Settings": during("themes.spec.ts", 'expectAccessible(page, "Admin/Themes/Settings")'),
  "Auth/Address": admin("/account/address"),
  "Auth/ConfirmAddress": admin("/account/address/confirm?token=none", "/account/address/confirm?token=0190b1c2-3d4e-7f50-8a6b-7c8d9e0f1a2b.0123"),
  "Auth/ForgotPassword": visitor("/forgot-password"),
  "Auth/Login": visitor("/login"),
  "Auth/Register": visitor("/register"),
  "Auth/ResetPassword": visitor("/reset-password?token=none"),
  "Auth/Security": admin("/account/security"),
  "Auth/SignInLink": visitor("/sign-in-link?token=none"),
  "Auth/TwoStep": during("two-step.spec.ts", 'expectAccessible(page, "Auth/TwoStep")'),
  "Auth/TwoStepCodes": during("two-step.spec.ts", 'expectAccessible(page, "Auth/TwoStepCodes")'),
  "Auth/TwoStepSetup": during("two-step.spec.ts", 'expectAccessible(page, "Auth/TwoStepSetup")'),
  "Auth/Verify": visitor("/verify?token=none"),
  Error: visitor("/no-such-page"),
  "Setup/Index": during("setup.spec.ts", "await accessible(page)"),
  "Site/Account": admin("/account"),
  "Site/Card": visitor((site) => `/cards/${site.card}`),
  "Site/Entity": visitor((site) => `/content/${site.item}`),
  "Site/Home": visitor("/"),
  "Site/Listing": visitor((site) => `/listing/${site.listing}`),
  "Site/Plugin": ofPlugins("plugin-public.spec.ts"),
  "Site/Preview": admin((site) => `/admin/content/content/${site.item}/preview`),
  "Site/Search": visitor("/search", "/search?q=harbour", "/search?q=nothing-like-it"),
  "Site/Term": visitor((site) => `/term/${site.term}`),
};

/** Pages no browser check opens yet, and why. An open item of docs/ROADMAP.md: it only gets shorter. */
export const UNCHECKED: Readonly<Record<string, string>> = {
  "Auth/Pass": "shown only where a plugin closes something with a password, and no site of the checks has such a plugin",
  "Site/Closed": "shown only where a plugin closes something with a message, and no site of the checks has such a plugin",
};

/** Files below `src/pages` that are parts of pages. */
export const PARTS = ["Admin/Agents/BudgetFields", "Admin/Approvals/Asker", "Admin/ConfigTranslation/shared", "Admin/Jobs/JobActions"];
