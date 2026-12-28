/** URL builders for the routes in docs/PAGES.md (one place to change them). */

const seg = encodeURIComponent;

/** `/admin/content/{type}` or a path below one entity: `/admin/content/{type}/{id}/{...rest}`. */
export function contentUrl(entityType: string, id?: string, ...rest: string[]): string {
  return ["/admin/content", seg(entityType), ...(id === undefined ? [] : [seg(id)]), ...rest.map(seg)].join("/");
}

export function newContentUrl(entityType: string, subtype: string): string {
  return `/admin/content/${seg(entityType)}/new/${seg(subtype)}`;
}

/** Gives the site the content type "Designed page", as a new site has it. */
export const ADD_DESIGNED_PAGE_URL = "/admin/structure/designed-page";

export function structureUrl(entityType?: string, ...rest: string[]): string {
  return ["/admin/structure", ...(entityType === undefined ? [] : [seg(entityType)]), ...rest.map(seg)].join("/");
}

export function peopleUrl(id?: string, ...rest: string[]): string {
  return ["/admin/people", ...(id === undefined ? [] : [seg(id)]), ...rest.map(seg)].join("/");
}

/** What a package draws or does at its place in the administration. */
export function pluginPartUrl(part: { plugin: string; name: string }, kind: "panels" | "cards" | "columns" | "actions"): string {
  return ["/admin/plugin-parts", seg(part.plugin), kind, seg(part.name)].join("/");
}

/** Sign in at a connection's provider (`POST`), or forget the access (`DELETE`). */
export function pluginConnectionUrl(plugin: string, name: string): string {
  return ["/admin/plugins", seg(plugin), "connections", seg(name)].join("/");
}

/** Accounts for a package's `account` setting: `?q=` searches, `?id=` names one. */
export const PLUGIN_ACCOUNTS_URL = "/admin/plugin-parts/accounts";

export function pluginAdminUrl(
  id?: string,
  action?: "enable" | "disable" | "activate" | "rollback" | "settings" | "text-format" | "approve" | "reject" | "recover",
): string {
  return ["/admin/plugins", ...(id === undefined ? [] : [seg(id)]), ...(action === undefined ? [] : [action])].join("/");
}

export function publicEntityUrl(id: string): string {
  return `/content/${seg(id)}`;
}

export function rolesUrl(name?: string, ...rest: string[]): string {
  return ["/admin/people/roles", ...(name === undefined ? [] : [seg(name)]), ...rest.map(seg)].join("/");
}

/** What plugins do to the whole site, and the private links past what they close. */
export const PLUGIN_SITE_URL = "/admin/plugins/site";
export const PLUGIN_SITE_LINKS_URL = "/admin/plugins/site/links";

export const SETUP_URL = "/setup";
export const SETUP_STATE_URL = "/setup/state";
export const SETUP_TAKE_OVER_URL = "/setup/take-over";

/** Where the answers of one step of the setup go (`POST`). */
export function setupStepUrl(step: string): string {
  return `${SETUP_URL}/${seg(step)}`;
}

export const PLUGIN_KEY_REVOKE_URL = "/admin/plugins/keys/revoke";
export const AUDIT_URL = "/admin/audit";

export function auditUrl(id: string, action?: "undo"): string {
  return action === undefined ? `${AUDIT_URL}/${seg(id)}` : `${AUDIT_URL}/${seg(id)}/${action}`;
}
export const JOBS_URL = "/admin/jobs";
export const JOBS_PURGE_URL = "/admin/jobs/purge";
export const CACHES_URL = "/admin/caches";
export const CACHES_CLEAR_URL = "/admin/caches/clear";

export function jobUrl(id: string, action?: "retry" | "cancel"): string {
  return action === undefined ? `${JOBS_URL}/${seg(id)}` : `${JOBS_URL}/${seg(id)}/${action}`;
}

export function jobQueueUrl(queue: string, action: "pause" | "resume"): string {
  return `${JOBS_URL}/queues/${seg(queue)}/${action}`;
}
export const CONFIG_URL = "/admin/config";
export const CONFIG_EXPORT_URL = "/admin/config/export";
export const CONFIG_IMPORT_PREVIEW_URL = "/admin/config/import/preview";
export const CONFIG_IMPORT_URL = "/admin/config/import";

export const REGISTER_URL = "/register";

/** `path`, keeping a local `to` so sign-in can return there. */
export function withTo(path: string, to: string | null | undefined): string {
  return to ? `${path}?to=${encodeURIComponent(to)}` : path;
}
export const VERIFY_URL = "/verify";
export const FORGOT_PASSWORD_URL = "/forgot-password";
export const RESET_PASSWORD_URL = "/reset-password";
export const LOGIN_URL = "/login";
export const SIGN_IN_LINK_URL = "/sign-in-link";
export const ACCOUNT_URL = "/account";
export const ACCOUNT_ADDRESS_URL = "/account/address";
export const ACCOUNT_ADDRESS_UPDATES_URL = "/account/address/updates";
export const ACCOUNT_ADDRESS_LINK_URL = "/account/address/link";
export const ACCOUNT_ADDRESS_CONFIRM_URL = "/account/address/confirm";
export const TWO_STEP_URL = "/login/two-step";
export const TWO_STEP_CANCEL_URL = "/login/two-step/cancel";
export const TWO_STEP_SETUP_URL = "/login/two-step/setup";
export const ACCOUNT_SECURITY_URL = "/admin/account/security";
/** The same page on the site, for every account. */
export const OWN_SECURITY_URL = "/account/security";
/** Where one's own sign-in security is shown: in the administration, or on the site. */
export type SecurityPlace = "admin" | "site";
/** Where the forms of the sign-in security page post to, each at the place it is shown. */
export function securityUrl(place: SecurityPlace, form: "two-step" | "two-step/confirm" | "two-step/cancel" | "recovery-codes" | "sessions" | "preview-links"): string {
  return `${place === "admin" ? ACCOUNT_SECURITY_URL : OWN_SECURITY_URL}/${form}`;
}
/** Confirm it is you before a privileged change (`{ password, otp }`). */
export const STEP_UP_URL = "/admin/account/step-up";
export const PERSONAL_EXPORT_URL = "/admin/people/personal-data/export";
export const PERSONAL_ERASE_URL = "/admin/people/personal-data/erase";
export const MAIL_URL = "/admin/mail";
export const MAIL_SUPPRESS_URL = "/admin/mail/suppress";
export const MAIL_UNSUPPRESS_URL = "/admin/mail/unsuppress";
export const MAIL_SENDERS_URL = "/admin/mail/senders";
export const MAIL_SENDER_REMOVE_URL = "/admin/mail/senders/remove";

export function resendVerificationUrl(id: string): string {
  return `/admin/people/${seg(id)}/resend-verification`;
}

export const TEXT_PREVIEW_URL = "/admin/text/preview";
export const TEXT_FORMATS_URL = "/admin/text-formats";

export function textFormatUrl(name: string, ...rest: string[]): string {
  return [TEXT_FORMATS_URL, seg(name), ...rest.map(seg)].join("/");
}

export const PATHS_URL = "/admin/paths";
export const PATHS_PATTERNS_URL = "/admin/paths/patterns";
export const PATHS_PLUGINS_URL = "/admin/paths/plugins";
export const PATHS_SETTINGS_URL = "/admin/paths/settings";
export const PATHS_REGENERATE_URL = "/admin/paths/regenerate";

export function pathAliasUrl(id: string): string {
  return `${PATHS_URL}/${seg(id)}`;
}

/** The patterns of `subtype` of `entityType` (a content type, or a term set of `term`). */
export function pathPatternUrl(entityType: string, subtype: string): string {
  return `${PATHS_PATTERNS_URL}/${seg(entityType)}/${seg(subtype)}`;
}

export const REDIRECTS_URL = "/admin/redirects";
export const REDIRECTS_PRUNE_URL = "/admin/redirects/prune";

export function redirectUrl(id: string): string {
  return `${REDIRECTS_URL}/${seg(id)}`;
}

export const MENUS_URL = "/admin/menus";

export function menuUrl(name: string): string {
  return `${MENUS_URL}/${seg(name)}`;
}

export const MEDIA_URL = "/admin/media";
export const MEDIA_FILMS_URL = "/admin/media/films";
export const RENDITIONS_URL = "/admin/media/renditions";
export const NEW_RENDITION_URL = "/admin/media/new-rendition";

export function renditionUrl(name: string): string {
  return `${RENDITIONS_URL}/${seg(name)}`;
}

export function mediaUrl(id: string): string {
  return `${MEDIA_URL}/${seg(id)}`;
}

/** Where a file is erased whatever names it. */
export function mediaPurgeUrl(id: string): string {
  return `${mediaUrl(id)}/purge`;
}

/** A content type's presentations and entry forms. */
export function displayUrl(entityType: string, subtype: string): string {
  return structureUrl(entityType, subtype, "display");
}

export function presentationUrl(entityType: string, subtype: string, name: string): string {
  return structureUrl(entityType, subtype, "presentations", name);
}

export function entryFormUrl(entityType: string, subtype: string, name: string): string {
  return structureUrl(entityType, subtype, "entry-forms", name);
}

export const TERMS_URL = "/admin/terms";

export function termSetUrl(set: string): string {
  return `${TERMS_URL}/${seg(set)}`;
}

export function publicTermUrl(id: string): string {
  return `/term/${seg(id)}`;
}
export const API_TOKENS_URL = "/admin/account/tokens";

export function apiTokenUrl(id: string): string {
  return `${API_TOKENS_URL}/${seg(id)}`;
}

export const AGENTS_URL = "/admin/agents";
export const AGENTS_PAUSE_ALL_URL = "/admin/agents/pause-all";
export const AGENTS_RESUME_ALL_URL = "/admin/agents/resume-all";

export function agentUrl(id: string, action?: "pause" | "resume" | "tokens"): string {
  return action === undefined ? `${AGENTS_URL}/${seg(id)}` : `${AGENTS_URL}/${seg(id)}/${action}`;
}

export function agentTokenUrl(id: string, token: string): string {
  return `${agentUrl(id, "tokens")}/${seg(token)}`;
}

export const SITE_ASSISTANT_ASK_URL = "/admin/site-assistant/ask";
export const SITE_ASSISTANT_REMOVE_URL = "/admin/site-assistant/remove";
export const SITE_ASSISTANT_MOVE_URL = "/admin/site-assistant/move";
export const SITE_ASSISTANT_EDIT_URL = "/admin/site-assistant/edit";
export const SITE_ASSISTANT_RUN_URL = "/admin/site-assistant/run";
export const SITE_ASSISTANT_CLEAR_URL = "/admin/site-assistant/clear";
export const APPROVALS_URL = "/admin/approvals";
export const APPROVALS_ENABLE_URL = "/admin/approvals/enable";
export const APPROVALS_DISABLE_URL = "/admin/approvals/disable";
export const APPROVALS_NOTICES_URL = "/admin/approvals/notices";
export const BACKUP_NOW_URL = "/admin/backups/now";
export const BACKUP_NOTICES_URL = "/admin/backups/notices";

export function approvalUrl(id: string, action?: "approve" | "refuse"): string {
  return action === undefined ? `${APPROVALS_URL}/${seg(id)}` : `${APPROVALS_URL}/${seg(id)}/${action}`;
}

/** What a working copy, a preview or a schedule belongs to: an item, or a new item of a content type. */
export type EditSubject = { entityType: string; id: string } | { entityType: string; subtype: string };

function subjectBase(subject: EditSubject): string {
  return "id" in subject ? contentUrl(subject.entityType, subject.id) : newContentUrl(subject.entityType, subject.subtype);
}

/** The user's working copy (autosave): `POST` to save, `…/discard` to delete. */
export function workingCopyUrl(subject: EditSubject, discard = false): string {
  return `${subjectBase(subject)}/working-copy${discard ? "/discard" : ""}`;
}

/** The live preview of the user's working copy, in `presentation`. */
export function previewUrl(subject: EditSubject, presentation?: string): string {
  const base = `${subjectBase(subject)}/preview`;
  return presentation === undefined ? base : `${base}?presentation=${seg(presentation)}`;
}

/** An item's publish-at and unpublish-at (`PUT`). */
export function scheduleUrl(entityType: string, id: string): string {
  return contentUrl(entityType, id, "schedule");
}

export const SCHEDULED_URL = "/admin/scheduled";
export const SCHEDULED_SETTINGS_URL = "/admin/scheduled/settings";
/** The longest a link that shares a preview may last (`PUT`). */
export const PREVIEW_LINKS_SETTINGS_URL = "/admin/scheduled/preview-links";

export const LANGUAGES_URL = "/admin/languages";
/** The interface's wording: search messages and override them per language. */
export const INTERFACE_URL = "/admin/interface";
/** Configuration translation: the documents with translatable text, and one document side by side. */
export const CONFIG_TRANSLATION_URL = "/admin/config-translation";

/** The translation of configuration document `document` (or the list of documents) into `language`. */
export function configTranslationUrl(document?: string, language?: string): string {
  const params = new URLSearchParams();
  if (language !== undefined && language !== "") {
    params.set("language", language);
  }
  if (document !== undefined && document !== "") {
    params.set("document", document);
  }
  const search = params.toString();
  return search === "" ? CONFIG_TRANSLATION_URL : `${CONFIG_TRANSLATION_URL}?${search}`;
}
export const ACCOUNT_LANGUAGE_URL = "/admin/account/language";

/** An item's translation overview: `/admin/content/{type}/{id}/translations`. */
export function translationsUrl(entityType: string, id: string): string {
  return contentUrl(entityType, id, "translations");
}

/** The form adding a translation of an item into `language`. */
export function newTranslationUrl(entityType: string, id: string, language: string): string {
  return contentUrl(entityType, id, "translations", language, "new");
}

/** `/admin/themes`, `/admin/themes/site`, `/admin/themes/preview` or a path below one theme. */
export function themeAdminUrl(id?: string, ...rest: string[]): string {
  return ["/admin/themes", ...(id === undefined ? [] : [seg(id)]), ...rest.map(seg)].join("/");
}

/** `/admin/placements` or a path below it. */
export function placementsUrl(...rest: string[]): string {
  return ["/admin/placements", ...rest.map(seg)].join("/");
}

export const LISTINGS_URL = "/admin/listings";
export const NEW_LISTING_URL = "/admin/listings/new";
export const LISTING_PREVIEW_URL = "/admin/listings/preview";

export function listingUrl(name: string): string {
  return `${LISTINGS_URL}/${seg(name)}`;
}

export const STAGES_URL = "/admin/stages";
export const NEW_STAGE_SET_URL = "/admin/stages/new";
export const REVIEW_URL = "/admin/review";

export function stageSetUrl(name: string): string {
  return `${STAGES_URL}/${seg(name)}`;
}

/** Where a move of an item is made without editing it. */
export function movesUrl(entityType: string, id: string): string {
  return contentUrl(entityType, id, "moves");
}

export const IMPORTS_URL = "/admin/imports";

export function importUrl(id: string): string {
  return `${IMPORTS_URL}/${encodeURIComponent(id)}`;
}

export function importRollbackUrl(id: string): string {
  return `${importUrl(id)}/rollback`;
}
