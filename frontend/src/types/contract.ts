/**
 * The page contract between the server and the frontend, mirroring `docs/PAGES.md`.
 * Change both sides together. Pages import their prop types from here and nowhere else.
 */
import type { PageStyles } from "./design";
import type { LedgerKeyState, PluginNews } from "./browse";
import type { JsonValue } from "./json";
import type { UiDocument } from "./ui-document";

// ---------------------------------------------------------------------------------------
// Shared props (present on every page)
// ---------------------------------------------------------------------------------------

export type FlashLevel = "success" | "info" | "warning" | "error";

export interface FlashMessage {
  level: FlashLevel;
  message: string;
}

export interface CurrentUser {
  id: string;
  username: string;
  email: string;
}

export interface Auth {
  user: CurrentUser | null;
  roles: string[];
  /** Empty for admins; check `is_admin` first. */
  permissions: string[];
  is_admin: boolean;
  /** Where the pages plugins have for this person are (`Site/Account`), on public pages, if there are any. */
  account?: string;
}

export interface MenuItem {
  label: string;
  href: string;
  icon?: string;
  children?: MenuItem[];
}

/**
 * A group of the administration's menu: `label` is a heading, not a link. `plugins` has the plugins'
 * own pages, and `own` what is the reader's own, which is shown at their name in the top bar.
 */
export interface MenuGroup {
  group: "content" | "plugins" | "structure" | "appearance" | "people" | "languages" | "system" | "own";
  label: string;
  href?: undefined;
  children: MenuItem[];
}

/**
 * Validation errors: the first message per submitted field name (`fields.<name>` for entity
 * fields). `{}` when valid.
 */
export type ValidationErrors = Record<string, string>;

/** A writing direction. */
export type TextDirection = "ltr" | "rtl";

/** One enabled language, as the `language` shared prop lists them. */
export interface LanguageChoice {
  code: string;
  name: string;
  dir: TextDirection;
}

/** The language the page is in (shared prop `language`). */
export interface PageLanguage extends LanguageChoice {
  /** What chose it: the URL prefix, the host, the browser's header, the account's choice, or nothing. */
  source: "url" | "domain" | "header" | "preference" | "default";
  /** The site language's code. */
  default: string;
  enabled: LanguageChoice[];
}

// A type alias (not an interface) so it is assignable to Inertia's `PageProps` index type.
export type SharedProps = {
  /**
   * `account_links` is sent, as `false`, only when the site shows visitors no account links;
   * `time_zone` (an IANA name) once somebody has chosen it: until then each reader has their own;
   * `preview`, its name, on a preview of a site only.
   */
  site: { name: string; account_links?: false; time_zone?: string; preview?: string };
  auth: Auth;
  /** The page's language (absent only on pages rendered before languages existed). */
  language?: PageLanguage;
  errors: ValidationErrors;
  /** Previous form input; only present after a validation failure. */
  old?: Record<string, unknown>;
  /** Admin navigation, already filtered by access; in groups on the pages of the administration. */
  menu: (MenuItem | MenuGroup)[];
  /** The theme of every page but the admin's (absent there): the site's, or this session's preview. */
  theme?: ThemeProp;
};

/**
 * Page-level flash data (Inertia's `page.flash`, not a prop): messages shown once.
 */
export interface PageFlash {
  messages?: FlashMessage[];
}

// ---------------------------------------------------------------------------------------
// Shared shapes
// ---------------------------------------------------------------------------------------

export interface Paginated<T> {
  items: T[];
  total: number;
  limit: number;
  offset: number;
}

/** The twelve built-in field types; plugins may register others. */
export type BuiltinFieldType =
  | "text"
  | "long_text"
  | "formatted_text"
  | "integer"
  | "decimal"
  | "boolean"
  | "datetime"
  | "email"
  | "url"
  | "list"
  | "entity_reference"
  | "file"
  | "image"
  | "composition"
  | "json";

export interface FieldDefinition {
  name: string;
  label: string;
  description: string;
  /** A {@link BuiltinFieldType} or a custom type name. */
  field_type: string;
  required: boolean;
  /** `null` = unlimited; `1` = single value. */
  cardinality: number | null;
  /** e.g. `{ max_length }`, `{ allowed_values }`, `{ target_type, target_subtypes }`. */
  settings: Record<string, unknown>;
  /** Each language has its own value; otherwise one value shared by every language. */
  per_language?: boolean;
}

export interface Subtype {
  entity_type: string;
  name: string;
  label: string;
  description: string;
  fields: FieldDefinition[];
}

export interface EntitySummary {
  id: string;
  entity_type: string;
  subtype: string;
  title: string;
  published: boolean;
  /** Owner username on admin pages; on public pages the author's byline name (a public
   *  account card's display name, when the site shows bylines) or null — never the username. */
  owner: string | null;
  /** The author's public card page (public pages with bylines only). */
  owner_url?: string;
  updated_at: string;
}

export interface Entity extends EntitySummary {
  revision_id: string;
  created_at: string;
  /** Single value, or array when cardinality != 1. */
  fields: Record<string, unknown>;
  /** The language this version is written in (`und`: written before languages existed). */
  language?: string;
}

/** `pending`: a self-registration whose address is not confirmed yet. */
export type UserStatus = "active" | "blocked" | "pending";

export interface UserSummary {
  id: string;
  username: string;
  email: string;
  status: UserStatus;
  roles: string[];
  last_login_at: string | null;
  /** The address of the account's card, if it has one (the people list only). */
  card?: string | null;
}

export interface RoleOption {
  name: string;
  label: string;
}

export interface RoleInfo extends RoleOption {
  is_admin: boolean;
}

/** How every page names a permission (`PermissionName` on the server). */
export interface PermissionName {
  id: string;
  /** In the viewer's language: a catalogue's or an override's wording when there is one. */
  title: string;
  /** As declared (the package manifest's or the framework's English): what was reviewed. */
  declared_title: string;
}

export interface PermissionInfo extends PermissionName {
  description: string;
  restricted: boolean;
  provider: string;
  /** Role name → why this permission can never be granted to that role. */
  unavailable: Record<string, string>;
}

export interface RoleRow {
  name: string;
  label: string;
  position: number;
  is_admin: boolean;
  /** Built in: cannot be deleted, and its administrator flag cannot change. */
  locked: boolean;
  /** Members must sign in with an authenticator app as well as their password. */
  two_step_required: boolean;
}

/**
 * A new authenticator being set up: the secret (RFC 4648 base32, no padding), the
 * `otpauth://totp/…` address an app reads, and that address as a QR code the page draws
 * itself (`modules` are the rows of the symbol, "1" dark).
 */
export interface TwoStepEnrolment {
  secret: string;
  uri: string;
  account: string;
  issuer: string;
  qr: { size: number; modules: string[] };
}

export interface ImportPreview {
  /** SHA-256 of the previewed archive; the apply request must name it. */
  digest: string;
  created: string[];
  updated: string[];
  deleted: string[];
  /** Things worth knowing that do not stop the import, in words. */
  warnings: string[];
}

export interface Revision {
  id: string;
  title: string;
  author: string | null;
  message: string;
  created_at: string;
  current: boolean;
  /** The item's pending version (review stages). */
  pending?: boolean;
  /** The stage the revision was saved in (review stages). */
  stage?: string | null;
  /** Who made it, as the save recorded it (`null` for a revision written before that was
   * recorded). */
  by?: RevisionBy | null;
}

/** How a revision was made: set by the save itself, never from what was submitted. */
export interface RevisionBy {
  kind: "operator" | "account" | "agent" | "unattended" | "system" | "plugin" | "visitor" | "self_service";
  /** The front it came through: `cli`, `api`, `agent` or `admin`. */
  front: string | null;
  /** The tool that made it. */
  tool: string | null;
  /** The API token's id (never its secret); only for readers of the audit log. */
  token: string | null;
  /** The agent's name, when one made it; the revision's author is its owner. */
  agent?: string | null;
}

export type PluginStatus = "installed" | "enabled" | "disabled" | "needs_review";
/** Signature combined with the installed files' integrity: `modified` voids any signature. */
export type PluginTrust = "trusted" | "untrusted_key" | "unsigned" | "modified";
export type PluginIntegrity = "intact" | "modified" | "missing";

export interface PluginRequirement {
  id: string;
  /** Semver requirement, e.g. `^1.2`. */
  requirement: string;
  installed: string | null;
  enabled: boolean;
  /** Installed, enabled and in range. */
  satisfied: boolean;
}

export interface PluginVersion {
  version: string;
  current: boolean;
  /** The rollback target. */
  previous: boolean;
  trust: PluginTrust;
  granted: string[];
  /** The restrictions activating this version would remove from the running one (empty: none). */
  removes: string[];
}

export interface PluginCapability {
  id: string;
  description: string;
  /** Reaches data or systems beyond the plugin's own. */
  sensitive: boolean;
  /** Its group on the consent screen: content and people, the outside, the plugin's own. */
  weight: PluginWeight;
  granted: boolean;
}

export type PluginWeight = "data" | "reach" | "own";

/** A hook as the consent screen shows it. */
export interface PluginHook {
  name: string;
  /** What the plugin sees and can change, or why it is refused. */
  description: string;
  /** Whether its reply counts with the requested capabilities (`false`: read only). */
  influences: boolean;
  /** Why the plugin cannot have this hook; it will not start until resolved. */
  problem: string | null;
}

export interface PluginPermission {
  id: string;
  title: string;
  description: string;
  restricted: boolean;
}

export interface PluginDeclaredRoute {
  method: string;
  /** Under the plugin's mount, e.g. `/plugins/hello/greet`. */
  path: string;
  /** Empty for a public route anyone may call. */
  permission: string;
  audience: "admin" | "public" | "webhook";
}

export type PluginSettingKind = "string" | "integer" | "number" | "boolean" | "secret" | "choice" | "text" | "list" | "colour" | "size" | "position" | "icon" | "rich_text" | "account" | "host" | "look";
export type PluginSettingValue = string | number | boolean | string[] | null;

export interface PluginSetting {
  name: string;
  title: string;
  description: string;
  required: boolean;
  set: boolean;
  /** The declared type of the setting. */
  kind: PluginSettingKind;
  /** What a `choice` chooses from; empty for every other kind. */
  options: string[];
  /** The value the plugin sees (stored, else its default); `null` when it has none. A stored
   * secret is a fixed placeholder that, sent back, keeps it. */
  value: PluginSettingValue;
}

/** `PUT /admin/plugins/{id}/settings`: `null` reverts a setting to its default. Errors are
 * keyed `settings.<name>`. */
export interface SavePluginSettingsPayload {
  settings: Record<string, PluginSettingValue>;
  /** Required (error keyed `password`) for a plugin whose `removal` is not empty: its
   * settings can switch its restrictions off. */
  password?: string;
}

export interface PluginStorage {
  keys: number;
  bytes: number;
  max_keys: number;
  max_bytes: number;
}

export interface PluginRoute {
  path: string;
  label: string;
}

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string;
  status: PluginStatus;
  /** Loaded and handling hooks and requests. */
  active: boolean;
  trust: PluginTrust;
  integrity: PluginIntegrity;
  /** Plugin interface version the component was built against. */
  api_version: string;
  deprecations: string[];
  capabilities: PluginCapability[];
  /** Links into `Admin/Plugins/Page`. */
  routes: PluginRoute[];
  requires: PluginRequirement[];
  /** Enabled plugins depending on this one: they block disabling or uninstalling it. */
  dependents: string[];
  /** Every installed version, lowest first. */
  versions: PluginVersion[];
  /** The manifest's digest, shown for reference. */
  manifest_sha256: string;
  /** Consent is bound to this digest (the whole package and its signer): sent back with the grant. */
  consent_sha256: string;
  hooks: PluginHook[];
  permissions: PluginPermission[];
  declared_routes: PluginDeclaredRoute[];
  /** What it keeps, runs, opens and offers, one sentence each. */
  declarations: string[];
  /** Those of them that are shown without being asked. */
  notable_declarations: string[];
  /** The kinds of records it keeps; `personal`: all but those it says are about nobody. */
  records: { kinds: number; personal: number };
  settings: PluginSetting[];
  /** Fingerprints of the previous and current publisher keys (`null`: unsigned). */
  publisher_change: { previous: string | null; current: string | null } | null;
  /** Components listed by the package's SBOM (`null`: it carries none). */
  sbom_components: number | null;
  /** Stopped by the circuit breaker after repeated faults. */
  suspended: boolean;
  /** Key/value usage against the plugin's quota. */
  storage: PluginStorage | null;
  /** A version staged for review beside this (running) one: it keeps running until the
   * update is approved or discarded. */
  candidate: PluginCandidate | null;
  /** It restricts access, listings, saves or deletions (or declares itself so). */
  security_critical: boolean;
  /** Set while it is meant to be enabled but is held (not running) with its restrictions
   * still denying in its place: why. */
  held: string | null;
  /** What disabling or uninstalling it removes, itemised (empty unless security-critical):
   * the confirmation sends back exactly these as `confirm_restrictions`. */
  removal: string[];
  /** The sentence the disable/uninstall confirmation shows. */
  disable_warning: string | null;
  /** The version `removal` describes: the confirmation is bound to it (another version is refused). */
  removal_version: string;
  /** The consent digest of that version, sent back with the confirmation. */
  removal_consent_sha256: string;
  /** The restrictions enabling this version removes (what its recent versions restricted and
   * it does not): the consent dialog lists them and sends them back as `acknowledge_removed`. */
  removed_restrictions: string[];
  /** Earlier versions it can be recovered to: only while it is held after a publisher key
   * revocation (otherwise empty). */
  recoverable: RecoverableVersion[];
}

/** An installed version a held plugin may be recovered to. */
export interface RecoverableVersion {
  version: string;
  /** The digest recorded at install: the decision names it. */
  contents_sha256: string;
  /** It is the version that is held now. */
  current: boolean;
  /** Its own signer is revoked too. */
  signer_revoked: boolean;
  restrictions: string[];
  /** What recovering it removes: the decision must list exactly these (`accept_removed`). */
  removes: string[];
}

/** A publisher (signing) key the site trusts or has revoked. */
export interface PublisherKey {
  /** 64 lowercase hex digits. */
  key: string;
  fingerprint: string;
  /** The `plugins.trusted_keys` scope (`null`: any id, or not trusted). */
  scope: string | null;
  /** Trusted by the site's settings. */
  trusted: boolean;
  /** It came with Corlith; `plugins.trust_official_publisher = false` leaves it out. */
  official?: boolean;
  /** Why it was revoked (`null`: not revoked). Revocation is permanent. */
  revoked: string | null;
}

/** What a consent dialog shows and binds the grant to: a plugin's own version or a staged update. */
export type PluginConsentSubject = Pick<
  PluginInfo,
  | "id"
  | "name"
  | "description"
  | "author"
  | "version"
  | "trust"
  | "capabilities"
  | "hooks"
  | "permissions"
  | "declared_routes"
  | "declarations"
  | "notable_declarations"
  | "records"
  | "settings"
  | "publisher_change"
  | "sbom_components"
  | "manifest_sha256"
  | "consent_sha256"
  | "security_critical"
  | "removed_restrictions"
>;

/** A version staged for review beside the running one. */
export interface PluginCandidate extends PluginConsentSubject {
  /** Why it needs review, one sentence each. */
  reasons: string[];
  /** RFC 3339 time from which it may activate: it only waits for the site's minimum release age. */
  soak_until: string | null;
  /** Set when this is a version the system rolled back after it failed its probation: why. */
  rolled_back: string | null;
}

export interface PluginDraft {
  summary: string;
  requested_capabilities: { capability: string; reason: string }[];
  /** Crates the draft declares besides the SDK (from the allow-list). */
  dependencies: { name: string; features: string[] }[];
  /** For a customisation: how its capabilities differ from the original's. */
  capability_changes: { kept: string[]; removed: string[]; added: string[] } | null;
  warnings: string[];
  files: { path: string; content: string }[];
}

// ---------------------------------------------------------------------------------------
// Per-page props (page-specific part; every page also receives SharedProps)
// ---------------------------------------------------------------------------------------

/** A part of the administration a package draws or fills (`[[panels]]`, `[[cards]]`,
 * `[[list_columns]]`, `[[list_actions]]`); the page asks for its contents by itself. */
export interface PluginPart {
  plugin: string;
  plugin_name: string;
  name: string;
  title: string;
  /** List actions: what is asked first. */
  confirm?: string;
  /** List actions: also for several items at once. */
  bulk?: boolean;
}

/** What a panel would put into the form, if the person takes it over. */
export interface PanelProposal {
  field: string;
  label: string;
  value: JsonValue;
}

export interface DashboardProps {
  /** The cards of packages this person may see. */
  cards?: PluginPart[];
  stats: { content: number; users: number; plugins: number };
  recent: EntitySummary[];
  /** Configuration the running site found unsafe (for example requests through a proxy it was not told about). */
  warnings: string[];
  /** New versions of the installed plugins, for whoever may administer plugins. */
  plugin_news?: PluginNews | null;
  /** For whoever may see the site's status, when the site makes backups by itself. */
  backups?: ScheduledBackups | null;
  /** The viewer may start one of them now. */
  can_back_up?: boolean;
  /** What became of the newest runs, for whoever may see the site's status. */
  backup_records?: BackupRecord[];
  /** For an administrator, while the site makes backups: their own choice about mail on a failure, and whether it goes to every administrator because all turned it off. */
  backup_mail?: { wanted: boolean; to_all: boolean } | null;
  /** Where to choose the site's time zone, for whoever may, until one is chosen. */
  time_zone_settings?: string | null;
  /** What is left to do on a site set up a short while ago, for its administrators. */
  first_steps?: FirstStep[];
}

/** One run of a scheduled backup. */
export interface BackupRecord {
  state: "running" | "kept" | "failed" | "stopped" | "deleted" | "missing" | "changed";
  started_at: string;
  ended_at: string | null;
  bytes: number | null;
  encrypted: boolean;
  /** A person asked for it; else the schedule made it. */
  asked: boolean;
  place: string;
  /** Why it failed, or what could not be done after it, in the server's words. */
  error: string | null;
}

/** How the backups the site makes by itself stand. */
export interface ScheduledBackups {
  health: "waiting" | "good" | "failed" | "overdue";
  /** The directory (`dir:…`) or the bucket (`bucket:…`) they go to. */
  place: string;
  kept: number;
  /** Whether the next one is encrypted: whoever has the file of one that is not can read it. */
  encrypted: boolean;
  /** How many of those kept are not encrypted. */
  kept_unencrypted: number;
  last_good: string | null;
  failed_at: string | null;
  /** Why the last one failed, in the server's words. */
  error: string | null;
  /** What could not be done after the last good one, in the server's words. */
  note: string | null;
  next: string | null;
  running: boolean;
}

export type FirstStep = "two_step" | "mail" | "content";

export type SetupStepName = "language" | "database" | "site" | "mail" | "start" | "administrator";

export interface SetupLanguage {
  language: string;
}

export interface SetupDatabase {
  kind: string;
  path: string;
  host: string;
  port: string;
  name: string;
  user: string;
  /** A password was given before; it is never sent back. */
  has_password: boolean;
}

export interface SetupSite {
  name: string;
  address: string;
  /** Plain http is accepted. */
  insecure: boolean;
  time_zone: string;
  /** `direct` or `proxy`. */
  reached: string;
  proxy: string;
  /** What is not given by the server's environment already. */
  asks: { name: boolean; address: boolean; proxy: boolean };
}

export interface SetupMail {
  /** `later` or `smtp`. */
  transport: string;
  host: string;
  port: string;
  tls: string;
  username: string;
  from: string;
  has_password: boolean;
}

export interface SetupStart {
  /** `empty` or `example`. */
  start: string;
}

export interface SetupAdministrator {
  username: string;
  email: string;
}

/** `Setup/Index`: one step of `corlith setup`, with its answers so far. */
export type SetupProps = {
  steps: { name: SetupStepName; done: boolean }[];
  /** The site is being set up at this moment. */
  busy: boolean;
  /** The page came over plain http from another machine. */
  exposed: boolean;
  /** A code this browser asked for lets another one take over. */
  take_over: boolean;
} & (
  | { step: "language"; answers: SetupLanguage }
  | { step: "database"; answers: SetupDatabase }
  | { step: "site"; answers: SetupSite }
  | { step: "mail"; answers: SetupMail }
  | { step: "start"; answers: SetupStart }
  | { step: "administrator"; answers: SetupAdministrator }
);

export interface ContentIndexProps {
  /** Columns and actions of packages for this list. */
  columns?: PluginPart[];
  actions?: PluginPart[];
  entity_type: string;
  subtypes: Subtype[];
  items: Paginated<EntitySummary>;
  /** `q` matches titles; `text` searches the indexed text (most relevant first); `stage`: the
   * review stage filter (only when the type has stage sets; empty while `text` is searched). */
  filters: { subtype: string; status: string; q: string; stage?: string; text?: string };
  /** The stages of the stage sets covering the type's content types (empty: none). */
  stages?: { name: string; label: string }[];
}

export interface ContentFormProps {
  /** The panels of packages beside the form (none while a translation is added). */
  panels?: PluginPart[];
  subtype: Subtype;
  entity: Entity | null;
  /** The entry form the item is edited in: what it offers, in order. */
  entry_form: EntryFormOffer;
  /** For fields with a term input: the term set and its terms. */
  terms: FormTerms;
  /** Every text format, each marked with whether the user may write in it. */
  text_formats: TextFormatChoice[];
  /** The item's stable key, and whether the user may give it one (it has none); `null` for a
   *  translation, which has none of its own. (Not `key`: React keeps that name for itself.) */
  item_key?: { value: string | null; may_set: boolean } | null;
  /** The files its file and image fields reference, by id. */
  media: Record<string, FileView>;
  upload: UploadRules;
  /** The item's alias and its content type's pattern (content items only). */
  path?: ContentPathState | null;
  meta?: ContentMetaState | null;
  /** Menus the user may add the item to (only with `menus.administer`). */
  menus?: MenuChoice[] | null;
  menu_link?: ContentMenuLink | null;
  /** The user's own autosaved, unsaved edit of this item (or of a new one), if any. */
  working_copy?: WorkingCopy | null;
  /** When the account's draft of the item was last saved, also one that is not offered. */
  draft_saved_at?: string | null;
  /** What the composer offers each composition field. */
  composition?: Record<string, CompositionRules>;
  /** The item's scheduled changes (existing items only). */
  schedule?: ScheduleState | null;
  /** The user may make links that share a preview of the item. */
  may_share?: boolean;
  /** When the form adds or edits a translation: of which item, into which language. */
  translation?: TranslationFormState | null;
  /** The item's review stage, its moves and history (`null`: the content type has no stages). */
  stages?: ContentStageState | null;
}

// ---------------------------------------------------------------------------------------
// Languages and translations
// ---------------------------------------------------------------------------------------

export interface TranslationFormState {
  mode: "add" | "edit";
  /** Where the form is sent (`POST` to add, `PUT` to edit). */
  action: string;
  language: LanguageChoice;
  original: { id: string; title: string; language: string };
  /** The item's translation overview. */
  overview: string;
  /** The original changed since this translation was last saved. */
  outdated: boolean;
}

export interface TranslationRow {
  id: string;
  title: string;
  published: boolean;
  source_language: string | null;
  outdated: boolean;
  can_edit: boolean;
  can_delete: boolean;
  updated_at: string;
}

export interface TranslationLanguageRow {
  code: string;
  name: string;
  enabled: boolean;
  /** The original is written in this language. */
  original: boolean;
  translation: TranslationRow | null;
  can_add: boolean;
}

export interface ContentTranslationsProps {
  entity_type: string;
  item: { id: string; title: string; subtype: string; language: string };
  languages: TranslationLanguageRow[];
}

export interface ConfiguredLanguage {
  code: string;
  name: string;
  direction: TextDirection;
  enabled: boolean;
  /** Absent: the code (none for the site language); `""`: no prefix. */
  prefix?: string;
  domain?: string;
}

export interface LanguageSettings {
  default: string;
  languages: ConfiguredLanguage[];
  resolution: { url_prefix: boolean; domain: boolean; accept_language: boolean };
  fallback?: Record<string, string[]>;
}

export interface LanguagesProps {
  settings: LanguageSettings;
}

/** One message of the interface on `Admin/Interface/Index`. */
export interface InterfaceMessageRow {
  id: string;
  /** `public`, `admin` or `server`. */
  scope: string;
  /** The English wording (Fluent pattern syntax), invisible characters revealed. */
  english: string;
  /** The language's own wording from the catalogues, or null (English is used). */
  translation: string | null;
  /** The site's override in this language, or null. */
  override: string | null;
  /** The override with its invisible characters written out (`⟨U+200F⟩`), or null. */
  override_revealed: string | null;
}

/** `Admin/Interface/Index`: search the interface's messages and override them. */
export interface InterfaceProps {
  /** The language shown (not `language`: that is the shared prop of the request's own). */
  interface_language: string;
  languages: { code: string; name: string; dir: TextDirection }[];
  q: string;
  overridden_only: boolean;
  rows: InterfaceMessageRow[];
  total: number;
  limit: number;
  offset: number;
}

/** A language configuration may be translated into (or is written in). */
export interface ConfigTranslationLanguage {
  code: string;
  name: string;
  dir: TextDirection;
}

/** A configuration document with translatable text. */
export interface ConfigTranslationDocument {
  name: string;
  /** The first segment of its name (`subtype`, `menu`, `listing`, …). */
  family: string;
  title: string;
  /** How many translatable texts it has, and how many are translated. */
  texts: number;
  translated: number;
}

/** `Admin/ConfigTranslation/Index`. */
export interface ConfigTranslationIndexProps {
  /** The language translated into (`language` is the shared prop of the page's own language). */
  target: ConfigTranslationLanguage;
  languages: ConfigTranslationLanguage[];
  source: ConfigTranslationLanguage;
  documents: ConfigTranslationDocument[];
}

/** One translatable text of a document: the original and its translation. */
export interface ConfigTranslationRow {
  key: string;
  kind: "line" | "lines" | "formatted";
  max_chars: number;
  original: string;
  /** A formatted text's format (its translation goes through it). */
  format: string | null;
  translation: string;
}

/** `Admin/ConfigTranslation/Edit`. */
export interface ConfigTranslationEditProps {
  document: string;
  family: string;
  title: string;
  /** The language translated into. */
  target: ConfigTranslationLanguage;
  languages: ConfigTranslationLanguage[];
  source: ConfigTranslationLanguage;
  rows: ConfigTranslationRow[];
}

/** An `hreflang` alternate of a public page. */
export interface LanguageAlternate {
  hreflang: string;
  href: string;
}

/** One entry of the public language switcher. */
export interface LanguageLink extends LanguageChoice {
  href: string;
  current: boolean;
  /** The page has its own version in this language (else it falls back). */
  available: boolean;
}

// ---------------------------------------------------------------------------------------
// Compositions, working copies, preview and scheduling
// ---------------------------------------------------------------------------------------

/** One part of a stored composition (the value of a `composition` field). */
export type Part =
  | { kind: "paragraph"; id: string; text: Run[] }
  | { kind: "heading"; id: string; level: number; text: Run[] }
  | { kind: "list"; id: string; ordered: boolean; items: Run[][] }
  | { kind: "quote"; id: string; text: Run[]; citation?: string }
  | { kind: "code"; id: string; text: string; language?: string }
  | { kind: "separator"; id: string }
  | { kind: "image"; id: string; file: string; alt: string; caption?: Run[] }
  | { kind: "file"; id: string; file: string; description?: string }
  | { kind: "embed"; id: string; entity_type: string; item: string }
  | { kind: "table"; id: string; header: boolean; rows: Run[][][] }
  | { kind: "columns"; id: string; columns: { parts: Part[] }[] }
  | { kind: "group"; id: string; label?: string; parts: Part[] }
  | { kind: "piece"; id: string; plugin: string; name: string; settings?: Record<string, PieceSetting> };

export type PartKindName = Part["kind"];

/** A composition: `{ parts }`. */
export interface CompositionValue {
  parts: Part[];
}

/** A part kind a composition field offers. */
export interface OfferedKind {
  name: PartKindName;
  label: string;
  container: boolean;
  inline: boolean;
  /** The field's settings for the kind (`null`: the defaults). */
  settings: Record<string, unknown> | null;
}

/** What the composer offers one composition field (`composition[field]`). */
export interface CompositionRules {
  kinds: OfferedKind[];
  /** The text format whose marks and links apply. */
  format: string;
  /** Whether the user may write in that format. */
  permitted: boolean;
  marks: { strong: boolean; emphasis: boolean; code: boolean };
  links: { schemes: string[]; relative: boolean };
  max_parts: number;
  max_depth: number;
  /** The value can be designed on the page itself (`Admin/Design/Edit`). */
  design?: boolean;
}

/** The user's own autosaved edit. */
export interface WorkingCopy {
  id: string;
  entity_type: string;
  subtype: string;
  entity_id: string | null;
  base_revision: string | null;
  entry_form: string;
  draft: { title: string; published: boolean; fields: Record<string, JsonValue> };
  updated_at: string;
  /** The item has a newer revision than the one the edit started from. */
  conflict: boolean;
}

/** The answer to an autosave. */
export interface WorkingCopySaved {
  id: string;
  saved_at: string;
  conflict: boolean;
}

/** One pending scheduled change of an item: UTC and the site's wall-clock time. */
export interface ScheduledTime {
  at: string;
  local: string;
  /** Set on the item as it is now. A publish set on an earlier version publishes only if every
   * change since was the scheduler's own and the item was not unpublished meanwhile. */
  current: boolean;
}

/** `schedule` of `Admin/Content/Form`. */
export interface ScheduleState {
  /** The user may schedule (`publishing.schedule`). */
  allowed: boolean;
  /** The site's time zone the times are shown and entered in. */
  time_zone: string;
  publish: ScheduledTime | null;
  unpublish: ScheduledTime | null;
  /** The item's revision the form shows: sent back, a schedule binds to what its author saw. */
  revision_id: string;
}

/** One row of `Admin/Content/Scheduled`. */
export interface ScheduledChange {
  id: string;
  item: string;
  entity_type: string;
  title: string;
  action: "publish" | "unpublish";
  run_at: string;
  local: string;
  scheduled_by: string | null;
  edit_url: string;
}

export interface ScheduledProps {
  items: ScheduledChange[];
  /** The zone the times are shown in: UTC until one is chosen. */
  time_zone: string;
  can_administer: boolean;
  /** Where the site's zone is set, for whoever may open the site settings. */
  settings_url: string | null;
  /** The longest a link that shares a preview may last, and the longest that can be chosen. */
  preview_links: { max_days: number; limit: number };
}

/** A link that shares a preview of an item: never its address. */
export interface ShareLink {
  id: string;
  /** `null`: the account is gone. */
  made_by: string | null;
  /** Made with an API token: an agent's, or the account's own. */
  by_token: boolean;
  made_at: string;
  until: string;
  first_opened_at: string | null;
}

/** `Admin/Content/ShareLinks`: the links that share a preview of one item. */
export interface ShareLinksProps {
  item: { title: string; edit_url: string };
  /** Where a link is made (`POST`) and all are withdrawn (`DELETE`); one is below it by its id. */
  url: string;
  links: ShareLink[];
  /** The newest version is not public: there is something to share. */
  shareable: boolean;
  lifetime: { default_days: number; max_days: number };
  /** The link just made, in this one response. */
  created: { address: string; until: string } | null;
}

/** `Site/Preview`: an unsaved working copy shown as the public page would show it. */
export interface SitePreviewProps extends SiteEntityProps {
  preview: { presentation: string; presentations: { name: string }[]; edit_url: string };
}

export interface ContentRevisionsProps {
  entity: EntitySummary;
  revisions: Revision[];
}

// ---------------------------------------------------------------------------------------
// Review stages
// ---------------------------------------------------------------------------------------

/** A stage as the admin shows it: items whose current version is in a live stage are published. */
export interface StageView {
  name: string;
  label: string;
  live: boolean;
}

/** One stage of a stage set as stored. */
export type StageDefinition = StageView;

/** One allowed move of a stage set: from any of `from` to `to`. */
export interface StageMoveDefinition {
  name: string;
  label: string;
  from: string[];
  to: string;
  /** The own-work rule: whoever changed the version since it was last live may not make it. */
  not_by_author: boolean;
  note_required: boolean;
}

/** A stage set (`stage_set.<name>`). */
export interface StageSet {
  name: string;
  label: string;
  description: string;
  stages: StageDefinition[];
  /** Where new items and new versions of published items begin (a stage that is not live). */
  start: string;
  moves: StageMoveDefinition[];
  /** The content types (subtypes of `content`) whose items pass through these stages. */
  subtypes: string[];
  /** The move a publish schedule makes. */
  scheduled_publish?: string | null;
  /** The move an unpublish schedule makes. */
  scheduled_unpublish?: string | null;
}

/** A move the user may make on an item now. */
export interface MoveView {
  name: string;
  label: string;
  to: StageView;
  /** `latest`: the pending version, else the current one; `live`: the published version. */
  version: "latest" | "live";
  note_required: boolean;
  /** The own-work rule applies and the user changed the version: someone else must make it. */
  own_work: boolean;
}

/** One entry of an item's stage history. */
export interface StageHistoryEntry {
  revision_id: string;
  at: string;
  author_id: string | null;
  author: string | null;
  from: StageView | null;
  to: StageView;
  kind: "move" | "save" | "created";
  note: string;
  pending: boolean;
  current: boolean;
}

/** The `stages` prop of `Admin/Content/Form` (`null`: the content type has no stages). */
export interface ContentStageState {
  set: string;
  set_label: string;
  /** The current version's stage (a new item: the starting stage). */
  stage: StageView;
  /** A newer version waiting while the published one stays public. */
  pending: { revision_id: string; stage: StageView } | null;
  latest_revision_id: string | null;
  moves: MoveView[];
  /** Newest first. */
  history: StageHistoryEntry[];
}

export interface StagesIndexProps {
  sets: StageSet[];
  max_sets: number;
}

export interface StageContentType {
  name: string;
  label: string;
  /** The stage set covering the content type now. */
  set: string | null;
}

export interface StagesFormProps {
  set: StageSet | null;
  content_types: StageContentType[];
  limits: { max_stages: number; max_moves: number; max_label: number };
}

/** One item of the review queue. */
export interface QueueItem {
  id: string;
  subtype: string;
  title: string;
  language: string;
  translation_of: string | null;
  set: string;
  stage: StageView;
  /** The waiting version is a pending one (the item is published meanwhile). */
  pending: boolean;
  updated_at: string;
  moves: MoveView[];
  edit_url: string;
}

export interface StagesQueueProps {
  items: QueueItem[];
}

/** One referencing entity on `Admin/Content/References`. */
export interface ReferrerView {
  id: string;
  entity_type: string;
  subtype: string;
  title: string;
  /** The referencing field. */
  field: string;
  /** Edit page, when the user may edit it. */
  edit_url: string | null;
}

export interface ContentReferencesProps {
  entity: EntitySummary;
  referrers: ReferrerView[];
  /** Referrers the user may not view (only counted). */
  hidden: number;
}

/** One result of `GET /admin/references` (the reference picker). */
export interface ReferenceCandidate {
  id: string;
  title: string;
  subtype: string;
  published: boolean;
}

export interface StructureIndexProps {
  entity_types: { name: string; label: string; subtypes: Subtype[] }[];
}

export interface FieldTypeOption {
  name: string;
  label: string;
}

export interface StructureFormProps {
  entity_type: string;
  subtype: Subtype | null;
  field_types: FieldTypeOption[];
}

export interface PeopleIndexProps {
  users: Paginated<UserSummary>;
  filters: { q: string };
  /** Public sign-up is open, so a pending sign-up's link can be sent again. */
  registration_open: boolean;
}

/** One recorded change of authority (`Admin/Audit/Index`). */
export interface AuditEntry {
  id: string;
  at: string;
  /** `admin`, `cli`, `import`, `system`, `self-service`, `plugin`, `api`, `agent` or `unattended`. */
  source: string;
  /** `user`, `operator`, `system`, `plugin`, `token` or `anonymous`. */
  actor_kind: string;
  actor_id: string | null;
  actor_name: string;
  /** E.g. `user.update`, `role.grants`, `config.import`. */
  action: string;
  target_kind: string;
  target: string;
  /** Before/after summary of the change (`null` when `redacted`). */
  summary: unknown;
  /** The target and summary are hidden from this reader (they may name addresses it may not read). */
  redacted: boolean;
  /** Position in the hash chain (`null`: written before the chain existed). */
  seq: number | null;
  /** Client address of a request-path change, when known. */
  ip: string | null;
  /** Digest of the session of a request-path change (never the session id). */
  session: string | null;
}

/** One record, and what undoing it would change (`Admin/Audit/Show`). */
export interface AuditShowProps {
  record: AuditEntry;
  undo: {
    /** This kind of change can be undone from its record. */
    possible: boolean;
    /** Nothing is in the way. */
    ready: boolean;
    /** Why it cannot be undone, or what is in the way (localised). */
    problem: string | null;
    now: unknown;
    then: unknown;
    /** The languages whose translations come back with what was deleted, by code. */
    translations: string[];
    /** What does not come back with it, and why (localised). */
    left: string[];
  };
}

/** The verification of the audit log's hash chain (`Admin/Audit/Index`). */
export interface AuditChain {
  intact: boolean;
  problem: string | null;
  records: number;
  unchained: number;
  head_seq: number | null;
  head_hash: string | null;
}

export interface AuditIndexProps {
  entries: Paginated<AuditEntry>;
  filters: { action: string; source: string; q: string };
  /** Action families offered as a filter (`user.`, `role.`, `config.`, `plugin.`, `subtype.`, `job.`, `cache.`). */
  actions: string[];
  sources: string[];
  chain: AuditChain;
}

/** A role a plugin gave an account until a moment. */
export interface LentRole {
  user_id: string;
  role: string;
  /** `plugin:<id>`. */
  given_by: string;
  ends_at: string;
}

/** What plugins keep about one person. */
export interface PersonalData {
  records: { plugin: string; collection: string; id: string; value: unknown }[];
  messages: { plugin: string; id: string; state: JobState; subject: string; text: string | null }[];
  jobs: { plugin: string; id: string; state: JobState; name: string; payload: unknown }[];
  /** Sent by the person (`held`: in no library yet), or made for them alone. */
  files: { plugin: string; id: string; name: string; bytes: number; place: "held" | "library" }[];
  /** Private files they may download. */
  grants: { plugin: string; id: string; file: string; downloads: number; until: string }[];
  /** That they sent a form within the day. */
  submissions: { plugin: string; id: string; sent_at: string }[];
  /** Of key/value stores; `key` where the host found it because the plugin did not answer. */
  values: { plugin: string; key: string | null; value: unknown }[];
  /** Addresses that wait to be confirmed for their account, or theirs that an account asked for. */
  addresses: { address: string; expires_at: string }[];
  /** Their entry in the list of addresses that get no mail, which an erasure keeps. */
  no_mail: { reason: "bounce" | "complaint" | "manual"; since: string } | null;
  /** Their address as one the site's mail may be from. */
  sender: MailSender | null;
  unreached: PersonalUnreached[];
  /** Their conversation with the site assistant, if one is kept. */
  site_assistant?: unknown;
}

/** Where a plugin may keep more than was found or erased. */
export interface PersonalUnreached {
  plugin: string;
  why: "cannot_say" | "not_running" | "failed" | "unfinished" | "more_left" | "values_name_them" | "mail_names_them" | "records_name_them";
  /** With `records_name_them`. */
  collection: string | null;
}

/** An erasure that left something, or cannot say. */
export interface PersonalErased {
  records: number;
  messages: number;
  jobs: number;
  files: number;
  grants: number;
  submissions: number;
  values: number;
  addresses: number;
  /** Messages and jobs that were running: erase again to delete them. */
  running: number;
  no_mail_kept: boolean;
  /** What plugins had to leave and what to do about it, in their own words: plain text. */
  left: { plugin: string; text: string }[];
  unreached: PersonalUnreached[];
  /** The site's mail could be from the address, and no more can. */
  sender: boolean;
}

export interface PersonalDataProps {
  /** The address looked for; empty before. */
  email: string;
  /** `null` before an address was looked for. */
  found: PersonalData | null;
  /** `null` unless the answer to an erasure that is not complete. */
  erased: PersonalErased | null;
}

export interface PeopleFormProps {
  user: (Pick<UserSummary, "id" | "username" | "email" | "status" | "roles"> & { two_step_enrolled: boolean; two_step_required: boolean; lent_roles: LentRole[] }) | null;
  roles: RoleOption[];
  /** The visitor may remove another account's authenticator (`user.two_step.reset`, or an administrator). */
  can_reset_two_step: boolean;
  /** The visitor has an authenticator: a code of it is asked for with the password. */
  second_step: boolean;
  /** A new enrolment code for the account, in the one response that issued it. */
  enrolment_code: string | null;
}

export interface PermissionsProps {
  roles: RoleInfo[];
  permissions: PermissionInfo[];
  /** Role name → granted permission ids. */
  grants: Record<string, string[]>;
  /** Roles to which newly granting a restricted permission needs confirmation. */
  confirm_restricted_roles: string[];
}

export interface RolesIndexProps {
  roles: RoleRow[];
  /** Whether the visitor may change administrator flags (administrators only). */
  can_set_admin: boolean;
}

export interface RoleFormProps {
  role: RoleRow | null;
  can_set_admin: boolean;
}

/** An account of the site at another service (`[[connections]]`); its tokens are never shown. */
export interface PluginConnection {
  name: string;
  title: string;
  state: "none" | "connected" | "ended";
  hosts: string[];
  /** What to register with the provider as the redirect address. */
  answers_at: string;
}

/** Why a plugin waits for somebody. `text`: the server's sentence (`held`), a version
 * (`update`) or the title of a setting (`setting`). */
export interface PluginNeed {
  kind: "held" | "review" | "update" | "setting" | "suspended" | "modified" | "not_running";
  text: string | null;
}

/** A plugin in the list: what one line shows. Everything else is `Admin/Plugins/Show`. */
export interface PluginRow {
  id: string;
  name: string;
  version: string;
  description: string;
  status: PluginStatus;
  trust: PluginTrust;
  /** Its own first page, while it runs. */
  home: PluginRoute | null;
  /** Empty for a plugin that needs nothing. Those that need something come first. */
  needs: PluginNeed[];
  /** The address of its emblem, where it has one. */
  picture?: string | null;
}

/** `GET /admin/plugins/{id}`; `?review` opens the question before enabling, or its update's. */
export interface PluginShowProps {
  plugin: PluginInfo;
  connections?: PluginConnection[];
  text_formats?: TextFormatChoice[];
  /** The format of what it writes itself (`null`: the default); absent when it writes none. */
  chosen_format?: string | null;
}

export interface PluginsIndexProps {
  plugins: PluginRow[];
  /** The plugins whose files are not what was installed: told after the page, for it takes
   * reading them all. */
  modified?: string[];
  allow_unsigned: boolean;
  /** Largest package the upload accepts, in bytes. */
  max_upload_bytes: number;
  /** Every trusted key and every revoked one, revoked ones marked. */
  publisher_keys: PublisherKey[];
  /** Whether the publisher ledger is authenticated by `plugins.ledger_key` (kept outside the database); `false` is shown as a warning. */
  ledger_authenticated: boolean;
  /** A configured ledger key was not adopted at start (entries beyond the exported head) and waits for `corlith plugin ledger-adopt`; plugins are held meanwhile. */
  ledger_adoption_pending: boolean;
  /** New versions of the installed plugins. */
  plugin_news?: PluginNews | null;
  /** The ledger's key is lost (`missing`), or has to be set by hand (`unset`). */
  ledger_key?: LedgerKeyState;
  /** There is a catalogue to browse. */
  browse?: boolean;
  /** The ledger was tampered with, or the key it is signed with is gone: what is wrong. */
  ledger_problem?: string | null;
}

export interface PluginPageProps {
  plugin: { id: string; name: string };
  document: UiDocument;
}

export interface ConfigProps {
  /** The site settings (not `site`: that shared prop belongs to the kernel). */
  site_settings: { name: string; slogan?: string; front_page_subtype: string; visitor_account_links: boolean; icon?: string; home_page: string };
  /** The public images the icon is chosen from. */
  images: { id: string; filename: string }[];
  /** The id of the item the home page names now, if it names one. */
  home_item: string | null;
  /** The listings that can be the home page. */
  home_listings: { name: string; label: string }[];
  /** The site's time zone (`null` until one is chosen); absent for whoever may not set it. */
  time_zone?: { chosen: string | null } | null;
  export_available: boolean;
  /** Set after an archive was uploaded for preview. */
  import_preview: ImportPreview | null;
  /** Largest configuration archive the import accepts, in bytes. */
  max_archive_bytes: number;
}

export interface AssistantProps {
  configured: boolean;
  draft: PluginDraft | null;
}

/**
 * `/` (`Site/Home`): the list of published items, or what the site chose in its place, which
 * is one item (as its own page shows it, without the line under the title) or a listing.
 */
export type SiteHomeProps = SiteHomeListProps | SiteEntityProps | SiteListingProps;

export interface SiteHomeListProps {
  /** Each item's fields are only those the visitor may see and its tree shows. */
  items: Paginated<Entity>;
  /** Item id → the address to link it with (its alias, else `/content/<id>`), also for the items the trees link to. */
  urls: Record<string, string>;
  /** Item id → its tree in the `summary` presentation. */
  displays: Record<string, RenderTree>;
  /** Rendered formatted text of the trees, by `markup` node key. */
  markup: Record<string, SafeHtml>;
  /** The files the trees show, by id. */
  media: Record<string, FileView>;
  layout?: Layout;
}

export interface SiteEntityProps {
  subtype: Subtype;
  /** Its fields are only those the visitor may see and its tree shows. */
  entity: Entity;
  /** The files its file and image fields show, by id. */
  media: Record<string, FileView>;
  /** The item in its `full` presentation. */
  display: RenderTree;
  /** Whether its type, author and date stand under the title (the presentation's choice; shown when absent). */
  byline?: boolean;
  /** Rendered formatted text of the tree, by `markup` node key. */
  markup: Record<string, SafeHtml>;
  /** Item id → address, for the items the tree links to. */
  urls: Record<string, string>;
  layout?: Layout;
  /** Shown through a link that somebody shared: the item is not public. */
  shared_preview?: { until: string };
}

export interface ErrorProps {
  status: number;
  message: string;
  /** Only on the refusal of a request for its token, which the client sends once more. */
  code?: "csrf";
}

// ---------------------------------------------------------------------------------------
// Form payloads (request bodies the pages send)
// ---------------------------------------------------------------------------------------

export interface LoginPayload {
  identifier: string;
  password: string;
  to: string | null;
}

/** `POST /login/two-step` and `/login/two-step/setup`. */
export interface TwoStepPayload {
  /** A six-digit authenticator code, a recovery code (sign-in) or an enrolment code (setup). */
  otp: string;
}

/**
 * A request that asks for the account's current password again (step-up) and, when the account
 * has an authenticator, a current code of it or a recovery code. A confirmation of a new
 * authenticator (`/admin/account/security/two-step/confirm`) sends the new app's code.
 */
export interface PasswordPayload {
  password: string;
  otp?: string;
}

/** `Auth/TwoStep`: nothing but the form. */
export type TwoStepProps = Record<string, never>;

/**
 * `Auth/TwoStepSetup`: the role requires two-step sign-in and the account has none yet. First
 * an enrolment code (`stage: "proof"`: mailed to the account's address when `mailed`, otherwise
 * issued by an administrator), then the authenticator (`stage: "setup"`), whose secret is in
 * `enrolment` in the one response to the proof only.
 */
export interface TwoStepSetupProps {
  stage: "proof" | "setup";
  mailed: boolean;
  enrolment: TwoStepEnrolment | null;
}

/** `Auth/TwoStepCodes`: the answer to a completed setup. */
export interface TwoStepCodesProps {
  recovery_codes: string[];
  continue_url: string;
}

/** `Admin/Account/Security` and `Auth/Security`: one page in two places. */
export interface AccountSecurityProps {
  two_step: {
    enrolled: boolean;
    enrolled_at: string | null;
    recovery_codes_left: number;
    /** One of the account's roles requires two-step sign-in (it can be replaced, not removed). */
    required: boolean;
    /** This browser started setting up a new authenticator that may still be confirmed. */
    setup_in_progress: boolean;
  };
  /** The new authenticator's secret, in the one response that started its setup. */
  enrolment: TwoStepEnrolment | null;
  /** New recovery codes, in the one response that made them. */
  recovery_codes: string[] | null;
  address: AddressSummary;
  sessions: {
    /** This browser's. `signed_in_at` is `null` for a session from before it was kept. */
    here: { signed_in_at: string | null };
    /** The others, by the key each is stored under, which signs nobody in. */
    others: { key: string; signed_in_at: string | null; expires_at: string }[];
    /** Whether those are all; if not, end them all instead of one by one. */
    complete: boolean;
  };
  preview_links: {
    /** The account's own live links that share a preview, newest first. */
    links: OwnPreviewLink[];
    /** Whether those are all. */
    complete: boolean;
  };
}

/** A link of one's own that shares a preview of an item: never its address. */
export interface OwnPreviewLink extends Omit<ShareLink, "made_by"> {
  /** The item's title; `null` when the account may not view the item any more. */
  title: string | null;
}

/** `POST …/security/sessions`: `session` is the key of one, or `all` for every other one. */
export interface EndSessionsPayload extends PasswordPayload {
  session: string;
}

/** `Site/Closed`: what a visitor sees of a page a plugin closed without a page of its own for them. */
export interface SiteClosedProps {
  message: string | null;
  /** The closed item, where the visitor could see it if it were open. */
  summary: { title: string; text: string } | null;
  /** Where the password is asked for (`Auth/Pass`). */
  pass: string | null;
  sign_in: string | null;
}

/** `Auth/Pass`: the password of what a plugin closed. */
export interface PassProps {
  action: string;
  /** Where the visitor goes on. */
  to: string;
}

/** A rule of a plugin that closes part of the site. */
export interface ClosedPart {
  plugin: string;
  name: string;
  scope: { path: string | null; subtype: string | null; item: string | null; from: string | null; until: string | null };
  /** What the rule leaves open of it. */
  except: { path: string | null; subtype: string | null; item: string | null }[];
  roles: string[];
  /** Roles that do not pass, whatever else would let them. */
  kept_out: string[];
  password: boolean;
  /** Of `roles` and `kept_out`, those the site does not have. */
  unknown_roles: string[];
  /** Days somebody stays let in after the password, 0 until the browser closes; null without a password. */
  stay: number | null;
  /** Others are told there is nothing. */
  not_found: boolean;
  private_link: boolean;
}

/** `Admin/Plugins/Site`. */
export interface PluginSiteProps {
  closed: ClosedPart[];
  /** Plugins that closed something and do not run, and why: it stays closed until somebody decides. */
  held: { plugin: string; reason: string }[];
  links: { plugin: string; path: string; target: string; status: number }[];
  /** A new private link, in the one response that made it. */
  link: string | null;
}

/** Which account links the login page offers (`Auth/Login`). */
export interface LoginProps {
  accounts: { registration: boolean; password_reset: boolean };
  /** The page of this site to go on to. */
  to: string | null;
}

/** `POST /register`: the address only (the rest is chosen on the link's page). */
export interface RegisterPayload {
  email: string;
  /** The page of this site to go on to after sign-in, kept in this browser's session: no mail has it. */
  to?: string | null;
}

export interface ForgotPasswordPayload {
  email: string;
}

/** The page a mailed link leads to (`Auth/Verify`, `Auth/ResetPassword`, `Auth/SignInLink`): the token from the URL, '' when it has none. */
export interface TokenPageProps {
  token: string;
}

/** `Auth/Address`: the signed-in account's own address. */
export interface AddressPageProps {
  email: string;
  confirmed: boolean;
  /** A new address (or this one) whose link was sent and not used yet. */
  waiting: { address: string; expires_at: string } | null;
  /** The account has an authenticator: a code of it is asked for with the password. */
  second_step: boolean;
  /** Whether the account wants product and security update emails, and since when if that is known. */
  updates: { wanted: boolean; since: string | null };
}

/** `POST /account/address/updates`. */
export interface UpdatesPayload {
  updates_opt_in: boolean;
}

/** `POST /account/address`. */
export interface AddressPayload {
  email: string;
  password: string;
  otp?: string;
}

/** `Auth/ConfirmAddress`: the page the link that confirms an address leads to. */
export interface ConfirmAddressProps extends TokenPageProps {
  /** Whether somebody is signed in here: only the account that asked can use the link. */
  signed_in: boolean;
}

/** `POST /account/address/confirm`. */
export interface ConfirmAddressPayload {
  token: string;
}

/** The way to `Auth/Address`, `null` on a site that sends no mail. */
export type AddressSummary = { href: string; email: string; confirmed: boolean } | null;

/** `POST /sign-in-link`. */
export interface SignInLinkPayload {
  token: string;
}

export interface TokenPayload {
  token: string;
  /** `POST /verify` only: the username the link's holder chooses. */
  username?: string;
  password: string;
  password_confirmation: string;
  /** `POST /verify` only: ask for product and security update emails. Off unless the box is ticked. */
  updates_opt_in?: boolean;
}

/** A suppressed address (`Admin/Mail/Index`). */
export interface MailSuppression {
  address: string;
  reason: "bounce" | "complaint" | "manual";
  created_at: string;
}

/** An address packages may send from beside the site's own, once its reader confirmed it. */
export interface MailSender {
  address: string;
  added_at: string;
  confirmed_at: string | null;
}

export interface MailSenderPayload {
  sender: string;
}

export interface MailIndexProps {
  transport: {
    kind: "smtp" | "log" | "custom";
    /** Mail really leaves the site (false: it is only logged). */
    configured: boolean;
    host: string | null;
    port: number | null;
    tls: "start_tls" | "implicit" | "none" | null;
    from: string;
  };
  accounts: { registration: boolean; password_reset: boolean };
  queue: { queue: string; pending: number; running: number; dead: number };
  senders: MailSender[];
  suppressions: MailSuppression[];
  paging: { offset: number; page_size: number; more: boolean };
}

export interface MailAddressPayload {
  email: string;
}

export interface ContentPayload {
  title: string;
  published: boolean;
  fields: Record<string, unknown>;
  /** The item's first stable key; empty for none. */
  key?: string;
  revision_id?: string;
  path?: { alias: string; manual: boolean };
  meta?: { title: string; description: string; noindex: boolean };
  /** `null` removes the item's menu link; absent: unchanged. */
  menu?: { menu: string; parent: string | null; title: string } | null;
  /** The entry form the values were entered in (`default` when absent). */
  entry_form?: string;
  /** A translation's edit keeps it marked as outdated. */
  keep_outdated?: boolean;
  /** The language a new translation was translated from (the original's when absent). */
  source?: string;
  /** A move to make with the save (review stages), and its note. */
  move?: string;
  note?: string;
}

export interface UserPayload {
  username: string;
  email: string;
  status: UserStatus;
  roles: string[];
  password?: string;
}

export interface PermissionsPayload {
  grants: Record<string, string[]>;
  /** Confirms newly granting restricted permissions to every signed-in user. */
  confirm_restricted?: boolean;
}

export interface RolePayload {
  /** Only when creating. */
  name?: string;
  label: string;
  position: number;
  is_admin: boolean;
  /** Not for `anonymous`. */
  two_step_required?: boolean;
}

export interface EnablePluginPayload {
  capabilities: string[];
  /** `PluginInfo.consent_sha256` of what was reviewed. */
  consent_sha256: string;
  /** The administrator's current password (step-up: granting capabilities is an authority change). */
  password: string;
  /** `PluginInfo.removed_restrictions`, each acknowledged (exactly the list shown). */
  acknowledge_removed: string[];
}

/** `POST /admin/plugins/{id}/approve`: make the staged update the running version. */
export interface ApprovePluginPayload {
  version: string;
  capabilities: string[];
  /** `PluginCandidate.consent_sha256` of what was reviewed. */
  consent_sha256: string;
  /** The administrator's current password (step-up). */
  password: string;
  /** `PluginCandidate.removed_restrictions`, each acknowledged (exactly the list shown). */
  acknowledge_removed: string[];
}

export interface ActivatePluginPayload {
  version: string;
}

/** `POST /admin/plugins/{id}/disable` and `DELETE /admin/plugins/{id}`: for a
 * security-critical plugin exactly its `removal` items (as a set), bound to its
 * `removal_version` and `removal_consent_sha256` (another version is refused on `plugin`),
 * else `[]`. Errors are keyed `confirm_restrictions` and `confirm_version`. */
export interface RemovePluginPayload {
  confirm_restrictions: string[];
  confirm_version?: string;
  confirm_consent_sha256?: string;
  /** The administrator's current password: required (error keyed `password`) when
   * `removal` is not empty; removing a restriction needs full authority and the step-up. */
  password?: string;
}

/** `POST /admin/plugins/{id}/recover` (administrators only): run a listed earlier version of a
 * held plugin despite its revoked signer. Errors are keyed `version`, `plugin` (a digest or
 * restriction list that is not the one shown), `reason` and `password`. */
export interface RecoverPluginPayload {
  version: string;
  /** `RecoverableVersion.contents_sha256`. */
  contents_sha256: string;
  /** Exactly the version's `removes`, each acknowledged. */
  accept_removed: string[];
  reason: string;
  /** The acting administrator's current password. */
  password: string;
}

/** `POST /admin/plugins/keys/revoke` (administrators only). Errors are keyed `key`,
 * `reason` and `password`. */
export interface RevokeKeyPayload {
  key: string;
  reason: string;
  /** The acting administrator's current password. */
  password: string;
}

export interface ConfigPayload {
  name: string;
  slogan: string;
  front_page_subtype: string;
  visitor_account_links: boolean;
  /** The icon in the browser tab: a public image, or none. */
  icon: string | null;
  /** What `/` shows: `item:<id>`, `key:<type>/<key>`, `listing:<name>`, or empty for the list. */
  home_page: string;
}

export interface AssistantPayload {
  instructions: string;
  plugin_id: string;
}

/**
 * One line of `POST /admin/assistant/stream` (newline-delimited JSON): progress events
 * while the model works, then exactly one `draft` or `error`.
 */
export type AssistantEvent =
  | { type: "round"; round: number }
  | { type: "text"; text: string }
  | { type: "tool"; name: string }
  | { type: "rejected"; round: number; problems: number }
  | { type: "draft"; draft: PluginDraft }
  | { type: "error"; code: string; message: string; fields: Record<string, string[]> };

export interface SiteAssistantFact {
  name: string;
  value: string;
}

/** A value of a step that its person can change, into another of the same kind. */
export interface SiteAssistantEdit {
  /** What the change names it by. */
  place: string;
  /** Its name in `input`. */
  name: string;
  value: string | number | boolean;
}

/** A step of a plan as the site describes it, from the tool and its input alone. */
export interface SiteAssistantStep {
  tool: string;
  sentence: string;
  /** Every value of the call. */
  input: SiteAssistantFact[];
  /** Those of them that can be changed. */
  edits: SiteAssistantEdit[];
  /** What it destroys, if it does: the person confirms such a step by itself. */
  destroys: string | null;
  /** What the site knows of the item it is about. */
  about: SiteAssistantFact[];
  /**
   * `again`: it was checked, and is checked once more at its turn, since an earlier step changes what
   * it stands on. `later`: it can be checked only once an earlier step was carried out.
   */
  check: "ready" | "again" | "later" | "refused";
  /** What its dry run said, or why it is refused. */
  lines: string[];
  progress: "waiting" | "running" | "done" | "failed" | "not_run" | "unknown";
  /** What it did, or why it failed. */
  result: string[];
}

/** The viewer's own conversation with the site assistant. */
export interface SiteConversation {
  state: "ready" | "thinking" | "running" | "stopping";
  /** `model`: the language model's own words, never the site's. */
  said: { who: "person" | "model"; text: string }[];
  /** Why the last answer is not whole. */
  note: string | null;
  steps: SiteAssistantStep[];
  /** The digest of the plan shown: sent back to carry out exactly that. `null`: it cannot be. */
  digest: string | null;
  /** The same digest for removing, moving or changing a step, there also when a step is refused. */
  plan: string | null;
  ended: "done" | "failed" | "stopped" | "unknown" | null;
  messages_left: number;
  expires_at: string | null;
  /** What of the site the language model may not be sent. */
  withheld: ("configuration" | "published_content" | "unpublished_content" | "personal_data")[];
}

/** `Admin/SiteAssistant`. */
export interface SiteAssistantProps {
  /** `null`: the assistant is not available on this site. */
  conversation: SiteConversation | null;
  max_message: number;
}

/** One line of `POST /admin/site-assistant/ask`; the last is `done` or `error`. */
export type SiteAssistantEvent =
  | { type: "asking"; round: number }
  | { type: "reading"; tool: string }
  | { type: "drafted"; tool: string; accepted: boolean }
  | { type: "done" }
  | { type: "error"; message: string; fields: Record<string, string[]> };

/** A preview of the site, as `corlith preview` keeps it. */
export interface SitePreview {
  id: string;
  name: string;
  address: string;
  state: "ready" | "unfinished" | "over";
  created_at: string;
  expires_at: string;
  /** Personal data was left in it. */
  personal_data: boolean;
  web_api: boolean;
  /** What `corlith preview diff` last found; `null`: nothing since it was made or brought over. */
  comparison: PreviewComparison | null;
}

export interface PreviewComparison {
  at: string;
  counts: Record<PreviewSide, number>;
  /** The first of them. */
  changes: PreviewChange[];
}

export type PreviewSide = "preview" | "live" | "both" | "same";

export interface PreviewChange {
  /** As `corlith preview promote --only` takes it. */
  name: string;
  side: PreviewSide;
  how: "created" | "changed" | "deleted";
  parts: string[];
  /** It holds something in place of personal data, so it is not brought over. */
  stand_in: boolean;
}

/** `Admin/Previews`. */
export interface PreviewsProps {
  /** `null`: this site is a preview itself. */
  previews: SitePreview[] | null;
}

export type JobState = "pending" | "running" | "succeeded" | "dead" | "cancelled";

export interface JobCount {
  queue: string;
  state: JobState;
  count: number;
}

/** A job as administrators see it: never its payload, only its own redacted summary. */
export interface JobRow {
  id: string;
  queue: string;
  job_type: string;
  state: JobState;
  priority: number;
  attempts: number;
  max_attempts: number;
  run_at: string;
  created_at: string;
  updated_at: string;
  started_at: string | null;
  finished_at: string | null;
  lease_expires_at: string | null;
  locked_by: string | null;
  producer: string;
  /** Redacted and bounded. */
  last_error: string | null;
  cancel_requested: boolean;
  summary: unknown;
  /** Its payload holds secrets or says who somebody is. */
  sensitive: boolean;
  /** The payload was erased when the job finished (a sensitive job): it cannot be retried. */
  payload_erased: boolean;
  payload_bytes: number;
}

export interface ScheduleRow {
  /** `<producer>/<name>`, e.g. `module:kernel/kernel.jobs_prune`. */
  name: string;
  /** The timing as stored, e.g. `every:3600000000us`. */
  spec: string;
  /** `null` until a scheduler has seen the schedule. */
  next_at: string | null;
  last_fired_at: string | null;
  /** This server has it registered; a plugin's: the plugin runs and may have jobs. */
  registered: boolean;
  /** The plugin whose schedule it is; `null` for the site's own. */
  package: string | null;
}

/** Whether a queue is paused, and what waits while it is. */
export interface QueuePause {
  queue: string;
  paused_at: string | null;
  /** The types of job that wait; none: the queue cannot be paused. */
  waits: string[];
}

export interface JobsIndexProps {
  counts: JobCount[];
  queues: string[];
  pauses: QueuePause[];
  states: JobState[];
  jobs: Paginated<JobRow>;
  filters: { state: string; queue: string; type: string };
  schedules: ScheduleRow[];
  /** What this server process has done since it started. */
  metrics: { succeeded: number; retried: number; dead: number; recovered: number; schedules_fired: number };
}

/** An attempt that failed. */
export interface JobAttempt {
  /** From 1, and from 1 again when somebody has the job tried again. */
  attempt: number;
  outcome: "failed" | "timed_out" | "panicked" | "lost";
  /** Redacted and bounded. */
  error: string;
  worker: string | null;
  started_at: string;
  ended_at: string;
}

/** `Admin/Jobs/Show`. */
export interface JobShowProps {
  job: JobRow;
  /** Oldest first. */
  attempts: JobAttempt[];
  queue_paused: boolean;
  can_retry: boolean;
  can_cancel: boolean;
}

export interface CachesIndexProps {
  cache: {
    backend: "none" | "memory" | "database" | "chain";
    pages_enabled: boolean;
    page_ttl_secs: number;
    page_http_max_age_secs: number;
    /** Invalidations that failed and are retried (`null`: everything is waiting for one). */
    pending_invalidations: number | null;
  };
  /** What the page cache has done in this server process. */
  pages: { hits: number; misses: number; bypassed: number };
}

// ---------------------------------------------------------------------------------------
// Formatted text
// ---------------------------------------------------------------------------------------

/**
 * Markup the server's text formats produced: sanitised, and safe **only as the content of
 * an element**. It is an object, never a string, so it cannot be passed where a string goes
 * (an attribute, a title, a meta tag); the one component that renders it is
 * `components/FormattedText`.
 */
export interface SafeHtml {
  readonly safe_html: string;
}

/** The stored value of a `formatted_text` field: what the author wrote, and its format. */
export interface FormattedTextValue {
  value: string;
  format: string;
}

/** A format as the content form offers it. */
export interface TextFormatChoice {
  name: string;
  label: string;
  /** The user may write in it (others are shown for a stored value, never offered). */
  permitted: boolean;
}

/** `POST /admin/text/preview { format, value }` answers this. */
export interface TextPreview {
  html: SafeHtml;
}

/** One filter of a format (`{ filter: "markdown", raw_html, tables, strikethrough }`, …). */
export interface TextFilterConfig {
  filter: string;
  [option: string]: unknown;
}

export interface TextPolicy {
  /** Element → the attributes it keeps. */
  elements: Record<string, string[]>;
  global_attributes: string[];
  url_schemes: string[];
  classes: Record<string, string[]>;
  links: { nofollow: boolean; allow_target_blank: boolean; allow_relative: boolean };
  heading_ids: boolean;
  id_prefix: string;
  /** Hosts whose HTTPS images are kept (besides the site's own), and the largest size. */
  images: { hosts: string[]; max_dimension: number };
}

export interface TextLimits {
  max_input_bytes: number;
  max_output_bytes: number;
  max_depth: number;
  max_elements: number;
}

/** A text format as stored (`text.format.<name>`). */
export interface TextFormatConfig {
  name: string;
  label: string;
  version: number;
  filters: TextFilterConfig[];
  policy: TextPolicy;
  limits: TextLimits;
  trusted_only: boolean;
}

export interface TextFormatRow {
  name: string;
  label: string;
  version: number;
  /** Its permission is restricted: it keeps more than basic HTML. */
  restricted: boolean;
  trusted_only: boolean;
  filters: TextFilterConfig[];
  elements: number;
  /** Roles that may use it (administrator roles always may). */
  roles: string[];
}

export interface TextFormatsIndexProps {
  formats: TextFormatRow[];
}

export interface TextFormatRole {
  name: string;
  label: string;
  is_admin: boolean;
  granted: boolean;
  /** Why it can never be granted to this role (`null`: it can). */
  unavailable: string | null;
}

export interface TextFormatsFormProps {
  format: TextFormatConfig;
  restricted: boolean;
  /** The permission whose grant lets a role use the format. */
  permission: PermissionName;
  roles: TextFormatRole[];
  /** What a format may be configured with. */
  universe: {
    elements: { name: string; attributes: string[] }[];
    global_attributes: string[];
    url_schemes: string[];
    filters: string[];
    /** `text.image_hosts`: the only hosts a format may take images from. */
    image_hosts: string[];
    max_image_dimension: number;
    limits_ceiling: TextLimits;
  };
  /** The user may make a format keep more (administrators only). */
  can_loosen: boolean;
  confirm_restricted_roles: string[];
}

// ---------------------------------------------------------------------------------------
// Paths, menus and page metadata
// ---------------------------------------------------------------------------------------

/** One link of a navigation menu on a public page. */
export interface NavLink {
  id: string;
  /** Text, never markup. */
  title: string;
  href: string;
  /** The content item it links to, if any. */
  item?: string | null;
  /** The term it links to, if any. */
  term?: string | null;
  /** http(s), mailto or tel elsewhere. */
  external: boolean;
  /** The page shown. */
  active: boolean;
  /** The page shown, or a link below this one. */
  in_trail: boolean;
  children: NavLink[];
}

export interface Breadcrumb {
  title: string;
  /** `null` for the page itself (the last crumb). */
  href: string | null;
}

export interface PageMetadata {
  title: string;
  /** Plain text; empty: no tag. */
  description: string;
  noindex: boolean;
  /** Set by a plugin, as are the fields below (`page:head`). */
  nofollow?: boolean;
  /** Further limits for search engines. */
  robots?: ("noarchive" | "nosnippet" | "noimageindex" | "notranslate")[];
  /** What a link to the page looks like where it is shared. */
  social_card?: { card: "summary" | "summary_large_image"; image?: string; creator?: string };
  /** The pages before and after it in a series. */
  previous?: string;
  next?: string;
  og: { title: string; description: string; type: "website" | "article"; url: string; site_name: string; image?: string };
  /** Tokens that prove to a search engine whose site this is. */
  verification?: { name: string; content: string }[];
  /** Structured data (JSON): the server writes it into the document's head, no component does. */
  json_ld?: string[];
}

/** What a plugin's piece says: lines (interface 0.2) or a document. */
export interface PluginPieceContent {
  plugin: string;
  items?: { text: string; href: string | null }[];
  document?: UiDocument;
  /** The plugin is told what visitors do with the piece. */
  counted?: { piece: string; placement: string };
}

/** Public-page layout data (absent on the `Error` page). */
export interface Layout {
  /** Absolute, built from the configured base URL. */
  canonical_url: string;
  /** `hreflang` alternates (empty with one language). */
  alternates?: LanguageAlternate[];
  /** The language switcher (empty with one language). */
  languages?: LanguageLink[];
  menus: Record<string, NavLink[]>;
  breadcrumbs: Breadcrumb[];
  /** The site's button back to the top, for pages whose own design does not say (`PageStyles.to_top`). */
  to_top?: string;
  meta: PageMetadata;
  /** The pieces placed in each zone for this page and visitor; a zone not named shows its default. */
  zones?: Partial<Record<ZoneName, Piece[]>>;
  /** Plugins' pieces inside the page's content, by the key of their part. */
  parts?: Record<string, PluginPieceContent>;
}

/** `Site/Plugin`: a plugin's page in the site's theme. */
export interface SitePluginProps {
  plugin: { id: string; name: string };
  document: UiDocument;
  layout: Layout;
}

export interface ContentPathState {
  alias: string;
  manual: boolean;
  /** The content type's alias pattern; empty when it has none. */
  pattern: string;
}

export interface ContentMetaState {
  title: string;
  description: string;
  noindex: boolean;
}

export interface MenuChoice {
  name: string;
  label: string;
  /** Parents to choose from, in tree order. */
  links: { id: string; title: string; depth: number }[];
}

export interface ContentMenuLink {
  menu: string;
  id: string;
  parent: string | null;
  title: string;
}

export interface AliasRow {
  id: string;
  path: string;
  entity_type: string;
  entity_id: string;
  /** The language of the translation this is the address of; `null`: the item's own. */
  language: LanguageRef | null;
  /** `null`: the item (or translation) no longer exists, or the user may not view it. */
  title: string | null;
  manual: boolean;
  updated_at: string;
  edit_url: string | null;
}

/** An address naming more than one item, from before writes refused it. */
export interface CollisionRow {
  path: string;
  held: {
    /** `null`: a redirect made by hand. */
    entity_type: string | null;
    language: LanguageRef | null;
    /** `null`: a redirect, or an item the user may not view. */
    title: string | null;
    edit_url: string | null;
  }[];
}

/** The entity types with public pages, aliases and patterns. */
export type RoutedType = "content" | "term";

export interface RegenerateStatus {
  state: "queued" | "running" | "done" | "failed";
  /** Absent in progress recorded before term sets had patterns. */
  entity_type?: RoutedType | null;
  subtype: string | null;
  total: number;
  done: number;
  changed: number;
  started_at: string | null;
  finished_at: string | null;
  error: string | null;
}

export interface PathsAliasesProps {
  aliases: Paginated<AliasRow>;
  filters: { q: string };
  /** Content types, then term sets. */
  subtypes: { entity_type: RoutedType; name: string; label: string; has_pattern: boolean }[];
  regenerate: RegenerateStatus | null;
  collisions: CollisionRow[];
  /** The user holds `redirects.administer`. */
  can_redirect: boolean;
}

export interface PathPatternRow {
  /** `content` (a content type) or `term` (a term set). */
  entity_type: RoutedType;
  name: string;
  label: string;
  alias: string;
  title: string;
  description: string;
}

export interface PathsPatternsProps {
  subtypes: PathPatternRow[];
  tokens: { name: string; description: string }[];
}

export interface PathsSettingsProps {
  settings: {
    transliterate: boolean;
    case: "redirect" | "not_found";
    sitemap: boolean;
    robots: string;
    redirects_per_item: number;
  };
  default_robots: string;
  sitemap_url: string;
  robots_url: string;
}

export interface RedirectRow {
  id: string;
  source: string;
  /** Shown: a path, a URL or an item's path. */
  target: string;
  target_kind: "path" | "url" | "item";
  status: number;
  automatic: boolean;
  hits: number;
  last_used_at: string | null;
  created_at: string;
}

export interface RedirectsIndexProps {
  redirects: Paginated<RedirectRow>;
  filters: { q: string };
  statuses: number[];
  /** The user holds the restricted `redirects.external`. */
  can_external: boolean;
}

export interface RedirectPayload {
  source: string;
  target: string;
  status: number;
}

export interface MenuSummary {
  name: string;
  label: string;
  links: number;
  built_in: boolean;
}

export interface MenusIndexProps {
  menus: MenuSummary[];
}

export type MenuLinkTarget =
  | { kind: "item"; id: string }
  | { kind: "term"; id: string }
  | { kind: "path"; path: string }
  | { kind: "url"; url: string };

export interface MenuLinkInput {
  /** `[a-z0-9_-]{1,32}`, unique in the menu. */
  id: string;
  /** May be empty for an item or term link (its title is shown). */
  title: string;
  target: MenuLinkTarget;
  position: number;
  enabled: boolean;
  children: MenuLinkInput[];
}

/** `Admin/Menus/Form`: the menu with its whole link tree. */
export interface MenusFormProps {
  /** Not `menu`: that is the shared admin navigation. */
  menu_definition: { name: string; label: string; links: MenuLinkInput[] };
  limits: { max_depth: number; max_links: number };
  /** The content items and terms the menu links to that the editor may view, for their labels:
   *  by id (unique across both), or by `<entity type>/key:<type>/<key>` where the link names a
   *  stable key. */
  items: Record<string, { entity_type: RoutedType; title: string; path: string; published: boolean }>;
}

// ---------------------------------------------------------------------------------------
// Files and media
// ---------------------------------------------------------------------------------------

export interface FileView {
  id: string;
  /** A sanitised display name, never a path; a neutral one where an account card shows the file. */
  filename: string;
  /** The sniffed type: the only one ever served. */
  mime: string;
  size: number;
  width: number | null;
  height: number | null;
  visibility: "public" | "private";
  /** A raster image (shown inline; image fields take only these). */
  image: boolean;
  /** `/files/<id>`: checked on every request. */
  url: string;
  /** URLs of the site's image renditions: signed (a private file's expire after an hour), or checked on every request for a private file an account card shows. */
  renditions: Record<string, string>;
  /** Width and height in each rendition, where the file's own size is known. */
  rendition_sizes?: Record<string, [number, number]>;
  /** When it was uploaded; `null` where an account card shows the file. */
  created_at: string | null;
}

/** A file as the media library shows it. */
export type LibraryFile = FileView & { created_at: string };

export interface UploadRules {
  /** An upload to `url` would be taken from this user. */
  allowed: boolean;
  max_bytes: number;
  types: string[];
  /** Extensions of the accepted types (the `accept` list). */
  extensions: string[];
  /** Where to upload: `/admin/media`, or the address of one's own account card's files. */
  url: string;
  /** The visibility uploads of this form ask for (a card form's: `private`); the default is public. */
  visibility?: "public" | "private";
}

/** The value of a `file` field. */
export interface FileValue {
  file_id: string;
  description?: string;
}

/** The value of an `image` field. */
export interface ImageValue {
  file_id: string;
  alt?: string;
  title?: string;
}

export type MediaRow = LibraryFile & { owner: string | null; usage: number };

/** An outside service whose films may play on the site's pages. */
export interface FilmService {
  id: string;
  name: string;
  /** What a visitor's browser contacts after the press. */
  host: string;
  allowed: boolean;
}

export interface MediaIndexProps {
  /** `null`: the user does not administer media. */
  films: FilmService[] | null;
  files: Paginated<MediaRow>;
  upload: UploadRules;
  /** The user administers media: every file is listed, not only their own. */
  all_files: boolean;
  /** The site makes no smaller copies of pictures; the lines of the settings file that would. */
  suggested_renditions: string | null;
}

/** One step of an image rendition. */
export type RenditionStep =
  | { op: "scale"; width: number | null; height: number | null; upscale: boolean }
  | { op: "resize" | "scale_and_crop"; width: number; height: number }
  | { op: "crop"; width: number; height: number; anchor: "center" | "top_left" | "top" | "bottom" };

export type RasterFormat = "jpeg" | "png" | "gif" | "webp";

export interface ImageRendition {
  name: string;
  label: string;
  operations: RenditionStep[];
  /** `null`: the picture's own format. */
  format: RasterFormat | null;
  quality: number;
}

/** A library picture as a saved rendition shows it. */
export interface RenditionSample {
  url: string;
  width: number;
  height: number;
}

export interface RenditionUse {
  entity_type: string;
  subtype: string;
  name: string;
  field: string;
  /** Its page, for a user who may change it. */
  url: string | null;
}

/** `Admin/Media/Renditions`: the site's image renditions. */
export interface MediaRenditionsProps {
  renditions: (ImageRendition & { used: RenditionUse[]; sample: RenditionSample | null })[];
  /** The picture the samples are made of; `null` when the library has no public one. */
  sample_file: string | null;
  /** The server's settings file decides them: nothing can be changed here. */
  fixed: boolean;
  can_add: boolean;
}

/** `Admin/Media/Rendition`: the form of one rendition. */
export interface MediaRenditionProps {
  /** `null`: a new one. */
  rendition: ImageRendition | null;
  sample: RenditionSample | null;
  sample_file: string | null;
  fixed: boolean;
  formats: RasterFormat[];
  max_side: number;
  max_operations: number;
  max_label: number;
}

/**
 * One place that names a file, as the user may see it: `hidden` is a place they may not see
 * (only whether it keeps the file in use is told).
 */
export interface MediaUsage {
  kind: "field" | "text" | "revision" | "working_copy" | "configuration" | "key_value" | "redirect" | "hidden";
  /** Whether it stops the file being deleted (it uses the file live). */
  live: boolean;
  /** Present only when the user may view the item. */
  entity: { id: string; title: string; entity_type: string } | null;
  /** The field's label (`field`). */
  field: string | null;
  /** A configuration document's name or a redirect's source (to administrators of files). */
  name: string | null;
}

export interface MediaShowProps {
  file: LibraryFile;
  owner: string | null;
  status: "temporary" | "permanent";
  sha256: string;
  usage: MediaUsage[];
  /** How many more places name the file than `usage` lists (it lists at most 100). */
  usage_more: number;
  /** Nothing uses the file live: it may be deleted. */
  can_delete: boolean;
  /** The user may erase the file whatever names it (`media.purge`, after a step-up). */
  can_purge: boolean;
  /**
   * How long, in minutes, copies of a public file cached elsewhere (a browser, a CDN) may still
   * be shown after it is erased or deleted (`media.serve.public_max_age`, rounded up).
   */
  cache_minutes: number;
  /**
   * Other files the user may manage with exactly the same content (to `media.purge` holders
   * only; empty otherwise): erasing this one leaves them.
   */
  same_content: { id: string; filename: string; owner: string | null }[];
}

// ---------------------------------------------------------------------------------------
// Presentations, entry forms and render trees (the display layer)
// ---------------------------------------------------------------------------------------

/** Where a field's label goes. */
export type LabelPlacement = "top" | "beside" | "none" | "screen_reader";

/** How an extension stressed an item (a fixed set, never a class or a style). */
export type Emphasis = "normal" | "strong" | "muted";

export type TimeStyle = "date" | "date_time" | "relative";

/**
 * One presented value. The frontend has one component per kind; nothing here is markup.
 * `markup` names rendered formatted text the server sends beside the tree (`markup[key]`).
 */
export type RenderNode =
  | { kind: "text"; text: string; multiline?: boolean }
  | { kind: "time"; datetime: string; style: TimeStyle }
  | { kind: "link"; href: string; text: string }
  | { kind: "email"; address: string }
  | { kind: "item"; entity_type: string; id: string; title: string; link: boolean }
  | { kind: "markup"; key: string; field: string; index: number; summary?: number }
  | { kind: "image"; file: string; rendition?: string; alt: string; title?: string }
  | { kind: "file"; file: string }
  | { kind: "code"; text: string }
  /** `styles` when a design is shown; what the page does with them is in `page_styles`. */
  | { kind: "composition"; parts: ShownPart[]; styles?: PageStyles };

/** A stress mark on a run (a fixed set: never a class or a style). */
export type Mark = "strong" | "emphasis" | "code";

/**
 * A span of inline text: plain text (rendered escaped), marks, and optionally a link the
 * server checked (an `http(s)` URL, `mailto:` or a path of this site).
 */
export interface Run {
  text: string;
  marks?: Mark[];
  link?: string;
}

/** One part of a composition as presented: one component per kind, no markup. */
export type ShownPart =
  | { part: "paragraph"; runs: Run[] }
  | { part: "heading"; level: number; runs: Run[]; anchor?: string }
  | { part: "list"; ordered: boolean; items: Run[][] }
  | { part: "quote"; runs: Run[]; citation?: string }
  | { part: "code"; text: string; language?: string }
  | { part: "separator" }
  | { part: "media"; node: Extract<RenderNode, { kind: "image" } | { kind: "file" }>; caption?: Run[] }
  | { part: "embed"; node: Extract<RenderNode, { kind: "item" }> }
  | { part: "columns"; columns: ShownPart[][] }
  | { part: "group"; label?: string; parts: ShownPart[] }
  | { part: "table"; header: boolean; rows: Run[][][] }
  /** A plugin's piece; what it says is `layout.parts[key]`. */
  | { part: "piece"; key: string };

export interface RenderField {
  kind: "field";
  key: string;
  field: string;
  label: string;
  label_position: LabelPlacement;
  multiple: boolean;
  values: RenderNode[];
  note?: string;
  emphasis?: Emphasis;
}

export interface RenderSection {
  kind: "section";
  key: string;
  label: string;
  items: RenderField[];
  note?: string;
  emphasis?: Emphasis;
}

/** An item as one presentation shows it to the viewer (only fields they may see). */
export interface RenderTree {
  entity_type: string;
  subtype: string;
  id: string;
  presentation: string;
  items: (RenderField | RenderSection)[];
}

/** What a page needs beside its trees. */
export interface RenderContext {
  /** Rendered formatted text by `markup` node key (sanitised by the server). */
  markup: Record<string, SafeHtml>;
  /** Item id → address, for `item` nodes that link. */
  urls: Record<string, string>;
  /** The files the trees show, by id. */
  media: Record<string, FileView>;
}

export interface DisplaySection {
  name: string;
  label: string;
}

export interface PresentationComponent {
  field: string;
  presenter: string;
  settings: Record<string, unknown>;
  label: LabelPlacement;
  section?: string | null;
}

export interface EntryFormComponentDefinition {
  field: string;
  input: string;
  settings: Record<string, unknown>;
  /** Required by this form (a field the definition requires always is). */
  required: boolean;
  help: string;
  section?: string | null;
}

/** The frontend's fixed set of controls an input renders with. */
export type InputControl =
  | "text_line"
  | "text_area"
  | "formatted_editor"
  | "number"
  | "checkbox"
  | "date_time"
  | "select"
  | "radios"
  | "reference_search"
  | "term_select"
  | "term_autocomplete"
  | "upload"
  | "json"
  | "composer";

export interface DisplayChoice {
  name: string;
  label: string;
  control?: InputControl;
  /** Its settings; `null` when it says nothing about them, and they are written as JSON. */
  settings: DisplaySetting[] | null;
}

/** One setting of a presenter or an input, in the language of the page. */
export type DisplaySetting = { name: string; label: string; help: string } & (
  | { kind: "integer"; min: number; max: number; default: number | null }
  | { kind: "text"; max: number; default: string }
  | { kind: "choice"; choices: { value: string; label: string }[]; default: string }
  | { kind: "boolean"; default: boolean }
  | { kind: "image_rendition" }
);

export interface DisplayDocumentRef {
  name: string;
  /** Stored (changed from the built-in default, or a custom one). */
  customised: boolean;
}

/** `Admin/Display/Index`: a content type's presentations and entry forms. */
export interface DisplayIndexProps {
  subtype: Subtype;
  presentations: DisplayDocumentRef[];
  entry_forms: DisplayDocumentRef[];
  max_documents: number;
}

/** `Admin/Display/Presentation`: one presentation with every field placed. */
export interface DisplayPresentationProps {
  subtype: Subtype;
  document: { name: string; label: string; components: PresentationComponent[]; hidden: string[]; sections: DisplaySection[]; byline: boolean };
  customised: boolean;
  /** `full` and `summary` always exist: they are reset, never deleted. */
  built_in: boolean;
  /** Field name → the presenters that can show it. */
  presenters: Record<string, DisplayChoice[]>;
  image_renditions: string[];
}

/** `Admin/Display/EntryForm`: one entry form with every field placed. */
export interface DisplayEntryFormProps {
  subtype: Subtype;
  document: { name: string; label: string; components: EntryFormComponentDefinition[]; hidden: string[]; sections: DisplaySection[] };
  customised: boolean;
  built_in: boolean;
  /** Field name → the inputs that can edit it. */
  inputs: Record<string, DisplayChoice[]>;
  image_renditions: string[];
}

export interface PresentationPayload {
  label: string;
  components: PresentationComponent[];
  hidden: string[];
  sections: DisplaySection[];
  /** Shown when absent. */
  byline?: boolean;
}

export interface EntryFormPayload {
  label: string;
  components: EntryFormComponentDefinition[];
  hidden: string[];
  sections: DisplaySection[];
}

/** One component of the entry form a content form is shown in. */
export interface OfferedComponent {
  field: string;
  input: string;
  control: InputControl | null;
  settings: Record<string, unknown>;
  /** Required by the field definition or by the form. */
  required: boolean;
  label: string;
  help: string;
  placeholder: string;
  section: string | null;
}

/** `entry_form` of `Admin/Content/Form`: what the form offers, in order. */
export interface EntryFormOffer {
  name: string;
  label: string;
  components: OfferedComponent[];
  sections: DisplaySection[];
  /** The content type's entry forms, to switch to. */
  choices: { name: string }[];
}

/** `Admin/Content/Show`: an item as a presentation shows it to the user. */
export interface ContentShowProps extends RenderContext {
  entity: EntitySummary;
  subtype: Subtype;
  presentation: string;
  presentations: { name: string }[];
  display: RenderTree;
  /** The user may edit the item. */
  editable: boolean;
}

// ---------------------------------------------------------------------------------------
// Term sets and terms
// ---------------------------------------------------------------------------------------

export interface TermNode {
  id: string;
  title: string;
  published: boolean;
  position: number;
  children: TermNode[];
}

export interface TermSetSummary {
  name: string;
  label: string;
  description: string;
  /** Has the `parent` and `position` fields (otherwise a flat list). */
  hierarchical: boolean;
  /** The user may add terms to it. */
  can_create: boolean;
}

/** `Admin/Terms/Index`. */
export interface TermsIndexProps {
  term_sets: TermSetSummary[];
  /** The user may add term sets (`structure.administer`). */
  can_administer: boolean;
}

/** `Admin/Terms/Tree`: the terms of a set the user may view, to rearrange. */
export interface TermsTreeProps {
  term_set: Subtype;
  tree: TermNode[];
  hierarchical: boolean;
  max_depth: number;
  can_create: boolean;
  can_edit: boolean;
}

export interface TermTreePayload {
  tree: { id: string; parent: string | null; position: number }[];
}

/** `terms` of `Admin/Content/Form`: per field with a term input, what it picks from. */
export type FormTerms = Record<string, { set: string | null; tree: TermNode[]; can_create: boolean }>;

/** `Site/Term`: a term, the terms below it and the content that references it. */
export interface SiteTermProps extends RenderContext {
  term_set: Subtype;
  term: Entity;
  display: RenderTree;
  children: TermNode[];
  items: Paginated<Entity>;
  /** Item id → its tree in the `summary` presentation. */
  displays: Record<string, RenderTree>;
  layout?: Layout;
}
// ---------------------------------------------------------------------------------------
// Listings (docs/PAGES.md, "Listings")
// ---------------------------------------------------------------------------------------

/** How a visitor filter is entered. */
export type VisitorFilterInput = "text" | "number" | "date" | "boolean" | "choice" | "id";

/** A listing as its page and pieces show it (`listings::describe` on the server). */
export interface ListingDescription {
  name: string;
  title: string;
  description: string;
  entity_type: string;
  show: { style: "presentation"; presentation: string } | { style: "fields"; layout: "table" | "list"; fields: { name: string; label: string }[] };
  /** Groups of the items, shown until the visitor chooses one; without: always the items. */
  groups?: {
    label: string;
    layout: "table" | "list";
    totals: { of: ListingFigure; label: string | null; date: boolean }[];
    /** How a group leads to its items: after the listing's `path`, or as a visitor filter. */
    link: { kind: "address" } | { kind: "filter"; key: string } | null;
    path: string | null;
  } | null;
  empty_text: string;
  paging: "none" | "pages";
  visitor_filters: { key: string; label: string; input: VisitorFilterInput; multiple: boolean; choices: { value: string; label: string }[] }[];
  visitor_sorts: { key: string; label: string }[];
  /** The page's address in the page's language, `null` without a page. */
  path: string | null;
  /** The feed's address, `null` without one. */
  feed: string | null;
}

export type ListingFigure = "count" | "sum" | "average" | "minimum" | "maximum";

export interface ListingGroup {
  /** The shared value or the title of the shared item; `null` for the items without one. */
  name: JsonValue;
  /** What leads to its items; `null` where nothing does. */
  value: string | null;
  /** One for each of the description's `totals`. */
  totals: JsonValue[];
}

export interface ListingGroups {
  items: ListingGroup[];
  more: boolean;
  /** No true figure can be given while access rules decide item by item: every one is `null`. */
  withheld: boolean;
}

/** One page of a listing's results. */
export interface ListingResultsPage {
  /** In place of the items (then none), until the visitor chooses a group. */
  groups?: ListingGroups | null;
  items: Entity[];
  /** `null` while access hooks decide (no total is given then). */
  total: number | null;
  /** From 1. */
  page: number;
  page_size: number;
  pages: number | null;
  more: boolean;
  /**
   * While access hooks decide (no total), the next page's sealed continuation, sent back as
   * `after`: later pages are reached one after the other, never by number.
   */
  next?: string | null;
}

export type ListingParameter = { kind: "term"; id: string; title: string } | { kind: "author"; id: string };

/** `Site/Listing`: one page of a listing's results, as the visitor may see them. */
export interface SiteListingProps extends RenderContext {
  listing: ListingDescription;
  parameter: ListingParameter | null;
  chosen: { filters: Record<string, string>; sort: string | null };
  results: ListingResultsPage;
  /** Item id → its render tree. */
  displays: Record<string, RenderTree>;
  layout?: Layout;
}

/** A listing's first results in a zone. */
export interface ListingPiece {
  kind: "listing";
  id: string;
  title: string | null;
  listing: ListingDescription;
  /** In place of the items. */
  groups?: ListingGroups | null;
  items: { id: string; title: string; subtype: string; language?: string }[];
  displays: Record<string, RenderTree>;
  markup: Record<string, SafeHtml>;
  media: Record<string, FileView>;
  urls: Record<string, string>;
  more: boolean;
}

/** A condition operator of a listing's criteria. */
export type ListingOp = "eq" | "ne" | "in" | "contains" | "gt" | "gte" | "lt" | "lte" | "is_null" | "is_not_null" | "within_days" | "upcoming";
/** What a condition is about. */
export type ListingOn = "title" | "published" | "author" | "created" | "updated" | "language" | "field";
export type ListingMatch = "all" | "any";

/** One condition of a listing's criteria. */
export interface ListingCondition {
  kind: "condition";
  /** A reference field: the condition is on an item it names. */
  through?: string;
  on: ListingOn;
  field?: string;
  op: ListingOp;
  value?: JsonValue;
  quantifier?: "any" | "all" | "none";
}

export type ListingCriterion = ListingCondition | { kind: "group"; match: ListingMatch; items: ListingCriterion[] };

export interface ListingSort {
  /** A reference field: by the first item it names. */
  through?: string;
  by: "created" | "updated" | "title" | "field";
  field?: string;
  descending: boolean;
}

export interface ListingVisitorFilter {
  key: string;
  label: string;
  /** A reference field: the filter is on an item it names. */
  through?: string;
  on: ListingOn;
  field?: string;
  op: ListingOp;
  choices: { value: string; label: string }[];
}

/** A field of the item, or of the items a reference field names (without `field`: their title). */
export type ListingShownField = string | { through: string; field?: string };

export interface ListingTotal {
  of: ListingFigure;
  field?: string;
}

export interface ListingGroupsDefinition {
  field: string;
  layout: "table" | "list";
  totals: ListingTotal[];
  order: "name" | "count";
  descending: boolean;
  limit: number;
}

/** A listing definition (the stored `listing.<name>` document). */
export interface ListingDefinition {
  name: string;
  label: string;
  description: string;
  entity_type: string;
  subtypes: string[];
  criteria: { match: ListingMatch; items: ListingCriterion[] };
  sort: ListingSort[];
  page_size: number;
  paging: "none" | "pages";
  visitor_filters: ListingVisitorFilter[];
  visitor_sorts: { key: string; label: string; sort: ListingSort[] }[];
  parameter?: { kind: "term"; field: string; required: boolean } | { kind: "author"; required: boolean };
  show: { style: "presentation"; presentation?: string } | { style: "fields"; fields: ListingShownField[]; layout: "table" | "list" };
  groups?: ListingGroupsDefinition;
  empty_text: string;
  page?: { path: string; title: string; description: string; noindex: boolean; feed: "none" | "atom" | "rss"; breadcrumbs?: boolean };
  api: boolean;
}

export type ListingFieldKind = "text" | "integer" | "number" | "boolean" | "datetime" | "reference" | "opaque";

export interface ListingFieldOption {
  name: string;
  label: string;
  field_type: string;
  kind: ListingFieldKind;
  operators: ListingOp[];
  sortable: boolean;
  terms: boolean;
  /** Whether the items can be grouped by it. */
  groupable: boolean;
  multiple: boolean;
  /** Where a reference leads that a listing may look through (no subtypes: every one). */
  target: { entity_type: string; subtypes: string[] } | null;
}

export interface ListingOptions {
  entity_types: { name: string; label: string; subtypes: { name: string; label: string; fields: ListingFieldOption[]; presentations: string[] }[] }[];
  languages: { code: string; name: string }[];
  properties: { name: Exclude<ListingOn, "field">; operators: ListingOp[] }[];
  limits: {
    max_subtypes: number;
    max_criteria: number;
    max_depth: number;
    max_sorts: number;
    max_page_size: number;
    max_visitor_filters: number;
    max_visitor_sorts: number;
    max_shown_fields: number;
    max_within_days: number;
    max_followed: number;
    max_totals: number;
    max_groups: number;
  };
}

/** One row of `Admin/Listings/Index`. */
export interface ListingRow {
  name: string;
  label: string;
  entity_type: string;
  subtypes: string[];
  path: string | null;
  feed: "none" | "atom" | "rss";
  api: boolean;
}

export interface ListingsIndexProps {
  listings: ListingRow[];
  max_listings: number;
}

export interface ListingFormProps {
  listing: ListingDefinition | null;
  options: ListingOptions;
}

/** The answer of `POST /admin/listings/preview`. */
export interface ListingPreview {
  problems: Record<string, string>;
  unavailable: string | null;
  results: {
    items: { id: string; title: string; subtype: string; published: boolean; language: string; created_at: string; href: string | null }[];
    total: number | null;
    more: boolean;
    checked: boolean;
    /** Not every item its references may name was looked at. */
    partial: boolean;
    groups: ListingGroups | null;
  } | null;
  groups: NonNullable<ListingDescription["groups"]> | null;
}
/** One API token of `Admin/Account/Tokens` (never its secret). */
export interface ApiTokenRow {
  id: string;
  /** `crlt_<12 hex digits>`: names the token without revealing it. */
  prefix: string;
  name: string;
  owner: { id: string; username: string | null };
  /** `null`: everything the account may do; otherwise only these permissions. */
  scopes: string[] | null;
  created_at: string;
  expires_at: string;
  last_used_at: string | null;
  revoked_at: string | null;
  /** The agent it was made for; `null` for the account's own. */
  agent: string | null;
  state: "active" | "expired" | "revoked";
}

/** `Admin/Account/Tokens`: the signed-in account's own API tokens. */
export interface ApiTokensProps {
  tokens: ApiTokenRow[];
  /** The permissions the account holds: what a scope may name. */
  scopes: PermissionName[];
  /** The account holds `api.tokens.own`. */
  can_create: boolean;
  /** `[api] enabled`: whether the site answers the API at all. */
  api_enabled: boolean;
  lifetime: { default_days: number; max_days: number };
  /** The token just made: its text, shown this once. */
  created: { token: string; record: ApiTokenRow } | null;
  /** The account has an authenticator: making a token also needs a code of it. */
  second_step: boolean;
}

/** What an agent may use (`Admin/Agents`); days are counted in UTC. */
export interface AgentBudgets {
  calls_per_minute: number;
  changes_per_day: number;
  tokens_per_day: number;
}

/** One agent of the site: an identity for a program, with an account that answers for it. */
export interface AgentRow {
  id: string;
  name: string;
  owner: string | null;
  state: "active" | "paused" | "deleted";
  budgets: AgentBudgets;
  created_at: string;
}

/** A class of site data, as the data policy for models tells them apart. */
export type DataClass = "published_content" | "unpublished_content" | "personal_data" | "configuration" | "package_source";

export interface DataClassRow {
  class: DataClass;
  allowed: boolean;
}

/** An assistant that asks a model provider. */
export type ModelUser = "site_assistant" | "plugin_assistant";

/** What one named model provider may be sent. */
export interface NamedPolicy {
  provider: string;
  /** Without its key it cannot be asked. */
  configured: boolean;
  setting: string;
  used_by: ModelUser[];
  classes: DataClassRow[];
}

/** `Admin/Agents/Index`. */
export interface AgentsIndexProps {
  agents: AgentRow[];
  /** Every agent is paused, whatever its own state. */
  all_paused: boolean;
  /** `[api] enabled`: without it no agent can work. */
  api_enabled: boolean;
  budgets: { default: AgentBudgets; max: AgentBudgets };
  /** What the settings let the provider of `[ai]` itself receive (to read only); `provider` is `null` without one. */
  policy: {
    provider: string | null;
    self_hosted: boolean;
    setting: string;
    used_by: ModelUser[];
    classes: DataClassRow[];
  };
  /** The providers of `[ai.providers]`, each with its own list (to read only). */
  named_policies: NamedPolicy[];
}

/** `Admin/Agents/Show`. */
export interface AgentShowProps {
  agent: AgentRow;
  all_paused: boolean;
  api_enabled: boolean;
  /** Used in the window that runs: this minute, and today (UTC). */
  used: { calls: number; changes: number; tokens: number };
  max: AgentBudgets;
  tokens: ApiTokenRow[];
  /** The permissions the viewer holds; the server refuses one the agent's owner lacks. */
  scopes: PermissionName[];
  lifetime: { default_days: number; max_days: number };
  /** The token just made: its text, shown this once. */
  created: { token: string; record: ApiTokenRow } | null;
  second_step: boolean;
}

/** Where an API token's request for a person stands. */
export type ApprovalState = "waiting" | "approved" | "done" | "failed" | "unknown" | "refused" | "expired" | "ended";

export interface ApprovalRow {
  id: string;
  /** The tool asked for, e.g. `content.delete`. */
  tool: string;
  state: ApprovalState;
  /** The account whose token asks (`null`: deleted). */
  account: string | null;
  /** The agent that asks, if the token is an agent's. */
  agent: string | null;
  created_at: string;
  expires_at: string;
  ended_at: string | null;
  decided_by: string | null;
}

/** `Admin/Approvals/Index`. */
export interface ApprovalsIndexProps {
  requests: ApprovalRow[];
  /** Those that ended are listed too. */
  all: boolean;
  /** API tokens may ask at all. */
  enabled: boolean;
  can_enable: boolean;
  /** The tools that may be asked for. */
  tools: string[];
  /** One's own account is mailed about new requests. */
  mail_me: boolean;
}

/** What the site itself says a request is about and would do, as the viewer may see it. */
export interface ApprovalDescription {
  /** The id of what it is about. */
  target: string;
  facts: { name: string; value: string }[];
  /** What else is deleted. */
  removes: string[];
  /** What else is changed. */
  changes: string[];
  /** What of that the viewer may not see, by number and kind: they cannot approve it then. */
  unseen: string[];
  touches: number;
}

/** `Admin/Approvals/Show`: everything but `request` is empty unless `readable`. */
export interface ApprovalShowProps {
  request: ApprovalRow;
  /** The viewer could make the call, so what is asked is shown. */
  readable: boolean;
  /** The call as the asker sent it. */
  input: unknown;
  /** The asker's words. */
  reason: string;
  /** The site's words, while the request waits. */
  about: ApprovalDescription | null;
  /** Why the site has none: the call would be refused as things are now. */
  refused_now: string | null;
  /** Something changed since it was asked: `about` and `plan` are as it stands now. */
  changed: boolean;
  /** The digest of what is shown: sent back to approve exactly that. None while the call would be refused. */
  plan: string | null;
  note: string | null;
}

/** An empty budget: the default for a new agent, unchanged for one that exists. */
export type AgentBudgetsPayload = { [K in keyof AgentBudgets]: number | null };

export type AgentPayload = AgentBudgetsPayload & {
  name: string;
  /** A username; empty for one's own account. */
  owner: string;
};

export interface AgentTokenPayload {
  name: string;
  expires_in_days: number | null;
  scopes: string[];
  password: string;
  otp?: string;
}

export interface ApiTokenPayload {
  name: string;
  /** `null`: the default lifetime. */
  expires_in_days: number | null;
  /** `null`: everything the account may do. */
  scopes: string[] | null;
  password: string;
  otp?: string;
}

// ---------------------------------------------------------------------------------------
// Themes, zones and pieces (docs/PAGES.md, "Themes, zones and pieces")
// ---------------------------------------------------------------------------------------

/** An area of a public page pieces can be placed into (the page's content is always there). */
export type ZoneName =
  | "announcement"
  | "header"
  | "navigation"
  | "feature"
  | "before_content"
  | "after_content"
  | "sidebar_start"
  | "sidebar_end"
  | "footer";

/** How a page's main area is laid out. */
export type Arrangement = "single" | "sidebar_start" | "sidebar_end" | "two_sidebars";

/** The kinds of public page a theme arranges. */
export type PageKind = "home" | "item" | "term" | "listing" | "search" | "error" | "account";

export interface ThemeLogo {
  url: string;
  width: number | null;
  height: number | null;
}

/** One placed piece as a page shows it: a fixed set of kinds, never markup. */
/** A custom content piece: a `block` item in the version the viewer sees in the page's language. */
export interface ContentPiece {
  kind: "content";
  id: string;
  title: string | null;
  item: { id: string; title: string; language?: string };
  display: RenderTree;
  markup: Record<string, SafeHtml>;
  media: Record<string, FileView>;
  urls: Record<string, string>;
}

export type Piece =
  | { kind: "branding"; id: string; title: string | null; show_logo: boolean }
  | { kind: "menu"; id: string; title: string | null; menu: string; links: NavLink[] }
  | { kind: "text"; id: string; title: string | null; text: string }
  | ContentPiece
  | { kind: "terms"; id: string; title: string | null; terms: { id: string; title: string; href: string }[] }
  | ListingPiece
  | SearchPiece
  | ({ kind: "plugin"; id: string; title: string | null } & PluginPieceContent);

/** The site search form in a zone: it sends visitors to the search page (`action`). */
export interface SearchPiece {
  kind: "search";
  id: string;
  title: string | null;
  action: string;
}

/** The `theme` shared prop. */
/** Something the site's script counts on the page for a plugin that declared it. */
export interface PageMeasure {
  plugin: string;
  name: string;
  what: "clicks" | "downloads" | "outside_links" | "submissions" | "scroll_depth" | "time_on_page";
  /** For `clicks`: a path of this site, or a host. */
  pattern?: string;
}

export interface ThemeProp {
  /** Absent where nothing is counted, and for whoever may open the administration. */
  measures?: PageMeasure[];
  /** `null`: the built-in look (no theme, or one that cannot be used). */
  id: string | null;
  version: string | null;
  /** A per-session preview: only this session sees it. */
  preview: boolean;
  /** The theme's own stylesheets, loaded on every themed page including account pages. */
  stylesheets: string[];
  /** The token stylesheet (colours and fonts of the settings). */
  tokens: string | null;
  /**
   * The colours-only token stylesheet kept for older clients. Account pages now link
   * `tokens` and `stylesheets` like the rest of the site.
   */
  account_tokens?: string | null;
  /** Classes of the theme's options, on the page root. */
  classes: string[];
  zones: ZoneName[];
  arrangements: Record<PageKind, Arrangement>;
  logo: ThemeLogo | null;
  /** Pieces placed in each zone for this page and visitor; a zone not named shows its default. */
  pieces?: Partial<Record<ZoneName, Piece[]>>;
}

/** One installed theme on `Admin/Themes/Index`. */
export interface ThemeRow {
  package: PluginInfo;
  used: boolean;
  previewing: boolean;
  usable: boolean;
  problems: string[];
  zones: ZoneName[];
  arrangements: Record<PageKind, Arrangement>;
  stylesheets: string[];
  fonts: string[];
  options: string[];
}

export interface ThemesIndexProps {
  themes: ThemeRow[];
  site_theme: string | null;
  previewing: string | null;
  can_manage_packages: boolean;
  allow_unsigned: boolean;
  max_upload_bytes: number;
}

export interface ThemeTokenSetting {
  name: string;
  kind: "colour" | "font";
  default: string;
  value: string;
  /** A colour's value in the dark set before the site's own. */
  dark_default?: string;
}

export interface ThemeOptionSetting {
  name: string;
  title: string;
  description: string;
  kind: "choice" | "boolean";
  choices: string[];
  default: string | boolean;
  value: string | boolean;
}

export interface ThemeSettingsProps {
  package: { id: string; version: string };
  tokens: ThemeTokenSetting[];
  /** The site's own dark colours, by token name. */
  dark: Record<string, string>;
  /** Whether the theme brings a dark colour set of its own. */
  dark_declared: boolean;
  fonts: string[];
  options: ThemeOptionSetting[];
  pairs: { foreground: string; background: string; ratio: number }[];
  minimum_contrast: number;
  logo: string | null;
  images: { id: string; filename: string; url: string; width: number | null; height: number | null }[];
}

export interface ThemeSettingsPayload {
  tokens: Record<string, string>;
  /** The dark colour set; empty for none (beyond the theme's own). */
  dark: Record<string, string>;
  options: Record<string, string | boolean>;
  logo: string | null;
}

/** What a placement shows (`Admin/Placements/Index`; the stored `theme.placements` document). */
export type PieceSpec =
  | { kind: "branding"; show_logo: boolean }
  | { kind: "menu"; menu: string }
  | { kind: "text"; text: string }
  | { kind: "content"; item: string }
  | { kind: "terms"; set: string; limit: number }
  | { kind: "listing"; listing: string; limit: number }
  | { kind: "search" }
  | { kind: "plugin"; plugin: string; name: string; settings?: Record<string, PieceSetting> };

export type PieceKind = PieceSpec["kind"];

/** When a placement is shown: every list that is not empty must match. */
export interface PlacementConditions {
  /** `/about` or `/blog/*`. */
  paths: string[];
  /** Every page but those `paths` match. */
  exclude_paths: boolean;
  page_kinds: PageKind[];
  subtypes: string[];
  roles: string[];
  languages: string[];
}

export interface PlacementInput {
  id: string;
  zone: ZoneName;
  title: string;
  piece: PieceSpec;
  enabled: boolean;
  conditions: PlacementConditions;
}

export interface NamedChoice {
  name: string;
  label: string;
}

export interface PlacementsIndexProps {
  placements: PlacementInput[];
  zones: { name: ZoneName; label: string; in_theme: boolean }[];
  site_theme: string | null;
  menus: NamedChoice[];
  term_sets: NamedChoice[];
  content_types: NamedChoice[];
  /** `id`: what a piece says to name the block, its id or (for one placed so) its stable key. */
  blocks: { id: string; title: string; published: boolean }[];
  roles: NamedChoice[];
  /** The site's languages (`name`: the code), for the language condition. */
  languages: NamedChoice[];
  plugin_pieces: PluginPieceChoice[];
  /** The listings a listing piece may show. */
  listings: NamedChoice[];
  page_kinds: PageKind[];
  limits: { max_placements: number; max_conditions: number; max_listing_items: number };
}

export interface PlacementsPayload {
  placements: PlacementInput[];
}

// -- Search -----------------------------------------------------------------------------------

/** A piece of shown text: `mark` when it holds a searched word. Always text, never markup. */
export interface SearchSegment {
  text: string;
  mark?: boolean;
}

/** One search result, as the searcher may see it. */
export interface SearchResult {
  /** The item. */
  id: string;
  entity_type: string;
  subtype: string;
  language: string;
  title: SearchSegment[];
  snippet: SearchSegment[];
  /** The item's address for this visitor. */
  href?: string;
}

/** `Site/Search`: one page of search results. */
export interface SiteSearchProps {
  layout?: Layout;
  search: {
    /** What the visitor typed (bounded), echoed as text. */
    query: string;
    /** Where the form sends its `GET` (the page's language prefix included). */
    action: string;
    /** Seconds to wait before searching again, when the visitor searched too often. */
    throttled: number | null;
  };
  found: {
    items: SearchResult[];
    terms: string[];
    total: number;
    /** From 1. */
    page: number;
    page_size: number;
    pages: number;
    more: boolean;
  };
}

/** The search settings (`search.settings`). */
export interface SearchSettingsDocument {
  /** `<entity type>.<subtype>` → fields indexed beside the title. */
  fields: Record<string, string[]>;
  /** `<entity type>.<subtype>` not searched. */
  excluded: string[];
  page_size: number;
}

export interface SearchRebuildStatus {
  state: "queued" | "running" | "done" | "failed";
  total: number;
  done: number;
  started_at: string | null;
  finished_at: string | null;
  error: string | null;
}

export interface SearchStatus {
  index: string;
  documents: number;
  rebuild: SearchRebuildStatus | null;
}

/** `Admin/Search/Index`. */
export interface AdminSearchProps {
  settings: SearchSettingsDocument;
  options: {
    subtypes: {
      key: string;
      entity_type: string;
      subtype: string;
      label: string;
      fields: { name: string; label: string; field_type: string }[];
      /** Field access or load handlers exist: only titles are matched. */
      title_only: boolean;
    }[];
    limits: { max_fields: number; max_page_size: number };
  };
  status: SearchStatus;
}

// -- Operational events -----------------------------------------------------------------------

export type EventSeverity = "info" | "warning" | "error";

/** One stored operational event: every string is untrusted text, already redacted. */
export interface StoredEvent {
  id: string;
  at: string;
  severity: EventSeverity;
  source: string;
  code: string;
  message: string;
  detail: Record<string, string>;
}

/** `Admin/Events/Index`. */
export interface EventsIndexProps {
  events: Paginated<StoredEvent>;
  filters: { severity: string; source: string; since: string; q: string };
  severities: string[];
  sources: string[];
  ranges: string[];
  audit_url: string;
}

/** `Admin/Events/Show`. */
export interface EventShowProps {
  event: StoredEvent;
  audit_url: string;
}

// ---------------------------------------------------------------------------------------
// Imports (docs/PAGES.md, "Imports")
// ---------------------------------------------------------------------------------------

export type ImportState =
  "running" | "rolling_back" | "interrupted" | "stopped" | "limited" | "completed" | "rolled_back" | "partly_rolled_back";

/** What a run counted of one kind of thing. */
export interface ImportCount {
  found: number;
  new: number;
  updated: number;
  unchanged: number;
  used: number;
  kept: number;
  not_imported: number;
}

/** A run of an import. Its names come from another site's file: untrusted text. */
export interface ImportRun {
  id: string;
  state: ImportState;
  /** It works now: it can be neither rolled back nor begun beside. */
  works: boolean;
  source: string;
  site: string;
  file: string;
  started_at: string;
  updated_at: string;
  counts: Record<string, ImportCount>;
}

/** What a run said of one thing, or (`foreign_id` empty) of the whole file. */
export interface ImportMessage {
  id: string;
  level: string;
  kind: string;
  foreign_id: string;
  title: string;
  message: string;
}

/** `Admin/Imports/Index`. */
export interface ImportsIndexProps {
  runs: ImportRun[];
}

/** `Admin/Imports/Show`. */
export interface ImportShowProps {
  run: ImportRun;
  messages: ImportMessage[];
  filters: { level: string };
  levels: string[];
  /** Whether this is the first page of messages. */
  first: boolean;
  /** What `after` takes for the next page, when there is one. */
  next: string | null;
}

// ---------------------------------------------------------------------------------------
// Account cards (docs/PAGES.md, "Account cards")
// ---------------------------------------------------------------------------------------

/** Whose account cards are public. */
export type CardPages = "hidden" | "authors" | "chosen";
/** Who sees a card field: the account and people administrators, also people viewers, or everyone the card is public to. */
export type CardAudience = "own" | "administrators" | "public";

/** `Admin/People/Card`: one account's card form. */
export interface CardFormProps {
  /** The account the card belongs to (its sign-in details are the person form's). */
  account: { id: string; username: string };
  /** Whether it is the signed-in account's own card. */
  own: boolean;
  /** Where the form is saved (`PUT`; with `?language=` for a translation, which is also removed there with `DELETE`). */
  action: string;
  /** The form's address in the card's own language. */
  base: string;
  /** The language edited when it is not the card's own: the card's translation there (its display name and per-language fields). */
  translation: CardTranslation | null;
  /** The language switcher of a saved card on a site with several languages (empty otherwise). */
  languages: CardLanguage[];
  subtype: Subtype;
  /** The card as stored (or its translation, or the start of a new one), or null before its first save. */
  entity: Entity | null;
  entry_form: EntryFormOffer;
  terms: FormTerms;
  text_formats: TextFormatChoice[];
  media: Record<string, FileView>;
  upload: UploadRules;
  /** How many earlier versions of a card are kept (shown on no page). */
  kept_versions: number;
  card_settings: {
    pages: CardPages;
    bylines: boolean;
    audiences: Record<string, CardAudience>;
    /** What a save of one's own card agrees to make public (sent back as `agreed`). */
    terms: CardTerms;
    /** Whether the settings show more than the account agreed to when it last saved its card. */
    consent_behind: boolean;
  };
  /** Whether the signed-in account may turn its own card on (`cards.publish_own`). */
  can_publish: boolean;
  /** The card's public page, when it is public. */
  public_url: string | null;
}

/** The language a card form edits a translation in. */
export interface CardTranslation {
  code: string;
  name: string;
  dir: "ltr" | "rtl";
  /** Whether the translation is stored (else the form starts it from the card's values). */
  saved: boolean;
}

/** One language of the card form's switcher. */
export interface CardLanguage {
  code: string;
  name: string;
  dir: "ltr" | "rtl";
  /** The card's own language. */
  original: boolean;
  /** The card has its values in it (its own language, or a stored translation). */
  translated: boolean;
  /** The language the form edits now. */
  current: boolean;
}

/** What an account agrees to make public of its card: the pages mode and each field's audience (a field not named: `own`). */
export interface CardTerms {
  pages: CardPages;
  fields: Record<string, CardAudience>;
}

/** `Admin/People/CardSettings`. */
export interface CardSettingsProps {
  pages: CardPages;
  bylines: boolean;
  fields: { name: string; label: string; audience: CardAudience }[];
}

/** `Site/Account`: a signed-in person's own area. */
export interface SiteAccountProps {
  /** The pages of plugins this person may open. */
  pages: { title: string; href: string }[];
  address: AddressSummary;
  layout?: Layout;
}

/** `Site/Card`: a public account card. */
export interface SiteCardProps extends RenderContext {
  card: { id: string; title: string; fields: Record<string, unknown> };
  display: RenderTree;
  layout?: Layout;
}

/** The value of one setting of a plugin's piece. */
export type PieceSetting = string | number | boolean | string[];

/** How a piece's setting is declared (`ConfigField` of the manifest). */
export interface PieceSettingField {
  type: "string" | "integer" | "number" | "boolean" | "secret" | "choice" | "text" | "list" | "look";
  title: string;
  description: string;
  required?: boolean;
  default?: PieceSetting | null;
  options?: string[];
}

/** A piece an enabled plugin offers: declared (`[[pieces]]`), or one it names itself (`name` null). */
export interface PluginPieceChoice {
  plugin: string;
  plugin_name: string;
  name: string | null;
  title: string;
  description: string;
  settings: Record<string, PieceSettingField>;
}

export interface PluginAddresses {
  id: string;
  name: string;
  pages: {
    /** The path of the route, which names the page when its address is saved. */
    route: string;
    /** Where it is reached whatever is chosen. */
    own: string;
    /** Empty when the plugin proposes none. */
    proposed: string;
    /** Chosen, else proposed; empty: at its own address only. */
    address: string;
    /** `false` with an address: another page has it. */
    in_use: boolean;
  }[];
}

/** `Admin/Paths/Plugins`; `PUT /admin/paths/plugins/{id}` with `{ addresses }` by route. */
export interface PathsPluginsProps {
  plugins: PluginAddresses[];
}

/** The language of an address in a language's slot. */
export interface LanguageRef {
  code: string;
  name: string;
  dir: "ltr" | "rtl";
}
