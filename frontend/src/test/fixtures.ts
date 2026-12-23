/** Representative contract data for tests. */
import type {
  Subtype,
  Entity,
  EntitySummary,
  EntryFormOffer,
  FieldDefinition,
  LibraryFile,
  InputControl,
  ListingDescription,
  PluginCandidate,
  PluginInfo,
  PluginRow,
  RenderTree,
  TwoStepEnrolment,
  UploadRules,
} from "../types/contract";

export function field(overrides: Partial<FieldDefinition> = {}): FieldDefinition {
  return {
    name: "body",
    label: "Body",
    description: "",
    field_type: "text",
    required: false,
    cardinality: 1,
    settings: {},
    ...overrides,
  };
}

export function subtype(overrides: Partial<Subtype> = {}): Subtype {
  return {
    entity_type: "content",
    name: "article",
    label: "Article",
    description: "News and posts.",
    fields: [
      field({ name: "body", label: "Body", field_type: "long_text" }),
      field({ name: "tags", label: "Tags", field_type: "text", cardinality: null }),
      field({ name: "featured", label: "Featured", field_type: "boolean" }),
      field({ name: "rating", label: "Rating", field_type: "integer", settings: { min: 1, max: 5 } }),
    ],
    ...overrides,
  };
}

export const ENTITY_ID = "0190a000-0000-7000-8000-0000000000aa";

export function summary(overrides: Partial<EntitySummary> = {}): EntitySummary {
  return {
    id: ENTITY_ID,
    entity_type: "content",
    subtype: "article",
    title: "Hello world",
    published: true,
    owner: "admin",
    updated_at: "2026-01-02T03:04:05Z",
    ...overrides,
  };
}

export function entity(overrides: Partial<Entity> = {}): Entity {
  return {
    ...summary(),
    revision_id: "0190a000-0000-7000-8000-0000000000bb",
    created_at: "2026-01-01T00:00:00Z",
    fields: { body: "Some text", tags: ["a", "b"], featured: true, rating: 4 },
    ...overrides,
  };
}

export function plugin(overrides: Partial<PluginInfo> = {}): PluginInfo {
  return {
    id: "hello",
    name: "Hello",
    version: "1.0.0",
    description: "Says hello.",
    author: "Example Author",
    status: "installed",
    active: false,
    trust: "trusted",
    integrity: "intact",
    api_version: "0.3",
    deprecations: [],
    capabilities: [
      { id: "log", description: "Write to the site log.", sensitive: false, weight: "own", granted: false },
      { id: "kv", description: "Store its own data.", sensitive: false, weight: "own", granted: false },
    ],
    routes: [{ path: "/plugins/hello/", label: "Hello page" }],
    requires: [],
    dependents: [],
    versions: [{ version: "1.0.0", current: true, previous: false, trust: "trusted", granted: [], removes: [] }],
    manifest_sha256: "ab".repeat(32),
    consent_sha256: "cd".repeat(32),
    hooks: [{ name: "page.props", description: "Sees the page's shared props.", influences: true, problem: null }],
    permissions: [{ id: "plugin.hello.view", title: "View the hello page", description: "", restricted: false }],
    declared_routes: [{ method: "GET", path: "/plugins/hello/", permission: "plugin.hello.view", audience: "admin" }],
    declarations: [],
    notable_declarations: [],
    records: { kinds: 0, personal: 0 },
    settings: [],
    publisher_change: null,
    sbom_components: null,
    suspended: false,
    storage: { keys: 1, bytes: 12, max_keys: 10000, max_bytes: 8388608 },
    candidate: null,
    security_critical: false,
    held: null,
    removal: [],
    disable_warning: null,
    removal_version: "1.0.0",
    removal_consent_sha256: "cd".repeat(32),
    removed_restrictions: [],
    recoverable: [],
    ...overrides,
  };
}

/** `plugin()` as a line of the list. */
export function pluginRow(overrides: Partial<PluginRow> = {}): PluginRow {
  const { id, name, version, description, status, trust } = plugin();
  return { id, name, version, description, status, trust, home: null, needs: [], ...overrides };
}

/** A staged update of `plugin()`, asking for one more capability. */
export function pluginCandidate(overrides: Partial<PluginCandidate> = {}): PluginCandidate {
  const base = plugin();
  return {
    id: base.id,
    name: base.name,
    description: base.description,
    author: base.author,
    version: "1.1.0",
    trust: "trusted",
    capabilities: [
      ...base.capabilities.map((capability) => ({ ...capability, granted: true })),
      { id: "config:read", description: "Read its settings.", sensitive: false, weight: "own", granted: false },
    ],
    hooks: base.hooks,
    permissions: base.permissions,
    declared_routes: base.declared_routes,
    declarations: base.declarations,
    notable_declarations: base.notable_declarations,
    records: base.records,
    settings: [],
    publisher_change: null,
    sbom_components: null,
    manifest_sha256: "ef".repeat(32),
    consent_sha256: "01".repeat(32),
    reasons: ["capability `config:read` is not granted now"],
    security_critical: false,
    removed_restrictions: [],
    soak_until: null,
    rolled_back: null,
    ...overrides,
  };
}

export const FILE_ID = "0190a000-0000-7000-8000-0000000000f1";

/** A stored image, unless overridden. */
export function fileView(overrides: Partial<LibraryFile> = {}): LibraryFile {
  return {
    id: FILE_ID,
    filename: "photo.png",
    mime: "image/png",
    size: 2048,
    width: 640,
    height: 480,
    visibility: "public",
    image: true,
    url: `/files/${FILE_ID}`,
    renditions: {},
    created_at: "2026-01-02T03:04:05Z",
    ...overrides,
  };
}

export function uploadRules(overrides: Partial<UploadRules> = {}): UploadRules {
  return {
    allowed: true,
    max_bytes: 1048576,
    types: ["image/png", "image/jpeg", "application/pdf"],
    extensions: ["png", "jpg", "pdf"],
    url: "/admin/media",
    ...overrides,
  };
}

/** A render tree of `entity()` in `full`: its body as text and its rating, unless overridden. */
export function renderTree(overrides: Partial<RenderTree> = {}): RenderTree {
  return {
    entity_type: "content",
    subtype: "article",
    id: ENTITY_ID,
    presentation: "full",
    items: [
      { kind: "field", key: "field:body", field: "body", label: "Body", label_position: "top", multiple: false, values: [{ kind: "text", text: "Some text", multiline: true }] },
      { kind: "field", key: "field:rating", field: "rating", label: "Rating", label_position: "beside", multiple: false, values: [{ kind: "text", text: "4" }] },
    ],
    ...overrides,
  };
}
const CONTROLS: Record<string, InputControl> = {
  text: "text_line",
  email: "text_line",
  url: "text_line",
  long_text: "text_area",
  formatted_text: "formatted_editor",
  integer: "number",
  decimal: "number",
  boolean: "checkbox",
  datetime: "date_time",
  list: "select",
  entity_reference: "reference_search",
  file: "upload",
  image: "upload",
};

/** The `default` entry form of `subtype`: every field with its type's default input. */
export function entryForm(of: Subtype = subtype(), overrides: Partial<EntryFormOffer> = {}): EntryFormOffer {
  return {
    name: "default",
    label: "Default",
    components: of.fields.map((definition) => {
      const control: InputControl = Object.hasOwn(CONTROLS, definition.field_type) ? (CONTROLS[definition.field_type] ?? "json") : "json";
      return {
        field: definition.name,
        input: control,
        control,
        settings: {},
        required: definition.required,
        label: definition.label,
        help: definition.description,
        placeholder: "",
        section: null,
      };
    }),
    sections: [],
    choices: [{ name: "default" }],
    ...overrides,
  };
}
/** A listing as its page and pieces describe it: a page, summaries, no visitor choices. */
export function listingDescription(overrides: Partial<ListingDescription> = {}): ListingDescription {
  return {
    name: "news",
    title: "News",
    description: "",
    entity_type: "content",
    show: { style: "presentation", presentation: "summary" },
    empty_text: "",
    paging: "pages",
    visitor_filters: [],
    visitor_sorts: [],
    path: "/news",
    feed: null,
    ...overrides,
  };
}
/** A new authenticator being set up (`TwoStepEnrolment`), with a tiny symbol. */
export function enrolment(overrides: Partial<TwoStepEnrolment> = {}): TwoStepEnrolment {
  return {
    secret: "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP",
    uri: "otpauth://totp/Corlith:admin?secret=JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP&issuer=Corlith",
    account: "admin",
    issuer: "Corlith",
    qr: { size: 3, modules: ["101", "010", "111"] },
    ...overrides,
  };
}
