//! The operation table: every route of the API, once.
//!
//! The kernel mounts exactly these (one handler per [`OperationId`], matched exhaustively),
//! and [`crate::openapi::document`] describes exactly these. Adding a route means adding a
//! row here; the kernel's test checks that each row answers and that nothing else does.

use crate::error::Code;

/// Which operation a route is (the kernel's handler table matches on it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum OperationId {
    Index,
    OpenApi,
    Me,
    ListTokens,
    RevokeCurrentToken,
    ListUsers,
    GetUser,
    GetCard,
    ListTypes,
    GetType,
    ListItems,
    CreateItem,
    GetItem,
    UpdateItem,
    DeleteItem,
    ListRevisions,
    GetRevision,
    MoveItem,
    ListTranslations,
    GetTranslation,
    PutTranslation,
    DeleteTranslation,
    GetFile,
    ListMenus,
    GetMenu,
    ResolvePath,
    ListListingItems,
    Search,
}

impl OperationId {
    /// The OpenAPI `operationId`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Index => "index",
            Self::OpenApi => "openapi",
            Self::Me => "me",
            Self::ListTokens => "listTokens",
            Self::RevokeCurrentToken => "revokeCurrentToken",
            Self::ListUsers => "listUsers",
            Self::GetUser => "getUser",
            Self::GetCard => "getCard",
            Self::ListTypes => "listTypes",
            Self::GetType => "getType",
            Self::ListItems => "listItems",
            Self::CreateItem => "createItem",
            Self::GetItem => "getItem",
            Self::UpdateItem => "updateItem",
            Self::DeleteItem => "deleteItem",
            Self::ListRevisions => "listRevisions",
            Self::GetRevision => "getRevision",
            Self::MoveItem => "moveItem",
            Self::ListTranslations => "listTranslations",
            Self::GetTranslation => "getTranslation",
            Self::PutTranslation => "putTranslation",
            Self::DeleteTranslation => "deleteTranslation",
            Self::GetFile => "getFile",
            Self::ListMenus => "listMenus",
            Self::GetMenu => "getMenu",
            Self::ResolvePath => "resolvePath",
            Self::ListListingItems => "listListingItems",
            Self::Search => "search",
        }
    }
}

/// An HTTP method of the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }

    /// The OpenAPI path-item key.
    pub fn lower(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Post => "post",
            Self::Put => "put",
            Self::Patch => "patch",
            Self::Delete => "delete",
        }
    }

    /// Whether the method changes state (cookie-authenticated calls need the CSRF token).
    pub fn is_write(self) -> bool {
        !matches!(self, Self::Get)
    }
}

/// Where a parameter goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum In {
    Path,
    Query,
    Header,
}

impl In {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Query => "query",
            Self::Header => "header",
        }
    }
}

/// One parameter of an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Param {
    pub name: &'static str,
    pub location: In,
    pub required: bool,
    /// JSON schema type: `string` or `integer`.
    pub kind: &'static str,
    /// `uuid` for ids, empty otherwise.
    pub format: &'static str,
    pub description: &'static str,
}

const fn path(name: &'static str, format: &'static str, description: &'static str) -> Param {
    Param {
        name,
        location: In::Path,
        required: true,
        kind: "string",
        format,
        description,
    }
}

const fn query(name: &'static str, kind: &'static str, description: &'static str) -> Param {
    Param {
        name,
        location: In::Query,
        required: false,
        kind,
        format: "",
        description,
    }
}

const TYPE: Param = path("type", "", "The content type's key.");
const LANGUAGE_PATH: Param = path(
    "language",
    "",
    "A configured language's code (a translation's language).",
);
const ITEM: Param = path("id", "uuid", "The item's id.");
const LIMIT: Param = query("limit", "integer", "Items per page, 1 to 100 (default 20).");
const CURSOR: Param = query(
    "cursor",
    "string",
    "The `next_cursor` of the previous page, with the same other parameters.",
);
const SELECT: Param = query(
    "select",
    "string",
    "Comma-separated members to return: title, published, owner, created_at, updated_at \
     and field names. id, type, revision, editable, language, languages and translation \
     always come.",
);
const EXPAND: Param = query(
    "expand",
    "string",
    "Up to 3 comma-separated reference fields whose items to return beside the result, in \
     `expanded` (only items the caller may view; one level deep).",
);
const IF_MATCH: Param = Param {
    name: "If-Match",
    location: In::Header,
    required: true,
    kind: "string",
    format: "",
    description: "The item's current ETag (its revision). A stale one answers 412.",
};
const IF_MATCH_OPTIONAL: Param = Param {
    required: false,
    description: "The item's current ETag; when given, a stale one answers 412.",
    ..IF_MATCH
};
const IDEMPOTENCY_KEY: Param = Param {
    name: "Idempotency-Key",
    location: In::Header,
    required: false,
    kind: "string",
    format: "",
    description: "1 to 64 characters (letters, digits, `-`, `_`, `.`, `:`). The same key with \
                  the same body within 24 hours answers with the first result instead of \
                  creating again; with another body it answers 422.",
};

/// The parameters every operation takes (documented on each).
pub const COMMON_PARAMS: [Param; 2] = [
    query(
        crate::LANGUAGE_PARAM,
        "string",
        "The language to answer in: a configured, enabled language's code (anything else \
         answers 400 `invalid_query`). Without it, the URL's language prefix decides, then \
         `Accept-Language`, then the site language. Items are shown in their version for this \
         language as the caller may view it (else the language's fallbacks, else the item's \
         original), and messages are written in it; error codes never change.",
    ),
    Param {
        name: "Accept-Language",
        location: In::Header,
        required: false,
        kind: "string",
        format: "",
        description: "Used when `language` is not given: at most 512 bytes and 16 ranges, \
                      quality values honoured, enabled languages only. A response it decided \
                      says `Vary: Accept-Language`. `Content-Language` names the languages \
                      of what a response shows (an item shown in a fallback or as written \
                      names that language), else the request's language.",
    },
];

/// One operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operation {
    pub id: OperationId,
    pub method: Method,
    /// Path template (`{name}` captures, as the router and OpenAPI both write them).
    pub path: &'static str,
    pub summary: &'static str,
    pub description: &'static str,
    /// Whether it needs a signed-in caller (a token or a session); others answer anonymous
    /// visitors with what they may see.
    pub needs_account: bool,
    pub params: &'static [Param],
    /// Schema name of the JSON body, if it takes one.
    pub request: Option<&'static str>,
    /// Success status and the schema name of its body (`None`: no body).
    pub success: (u16, Option<&'static str>),
    /// Errors particular to this operation (every operation may also answer
    /// [`COMMON_ERRORS`]).
    pub errors: &'static [Code],
}

/// Errors any operation may answer.
pub const COMMON_ERRORS: [Code; 5] = [
    Code::Unauthenticated,
    Code::ApiDisabled,
    Code::RateLimited,
    Code::InvalidQuery,
    Code::Internal,
];

/// Errors of every operation that takes a body.
const WRITE_ERRORS: [Code; 5] = [
    Code::InvalidBody,
    Code::PayloadTooLarge,
    Code::UnsupportedMediaType,
    Code::CsrfFailed,
    Code::ValidationFailed,
];

/// Every operation of the API.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        id: OperationId::Index,
        method: Method::Get,
        path: "/api/v1",
        summary: "What this API is",
        description: "The API's name and version and where its description is.",
        needs_account: false,
        params: &[],
        request: None,
        success: (200, Some("Index")),
        errors: &[],
    },
    Operation {
        id: OperationId::OpenApi,
        method: Method::Get,
        path: "/api/v1/openapi.json",
        summary: "This description",
        description: "The OpenAPI 3.1 description of every operation, generated from the same \
                      table the routes are built from.",
        needs_account: false,
        params: &[],
        request: None,
        success: (200, None),
        errors: &[],
    },
    Operation {
        id: OperationId::Me,
        method: Method::Get,
        path: "/api/v1/me",
        summary: "Who is calling",
        description: "The caller's account, the permissions this request holds (for a token: \
                      the owner's, narrowed to the token's scope) and the credential used.",
        needs_account: true,
        params: &[],
        request: None,
        success: (200, Some("Me")),
        errors: &[],
    },
    Operation {
        id: OperationId::ListTokens,
        method: Method::Get,
        path: "/api/v1/tokens",
        summary: "The caller's API tokens",
        description: "The caller's own tokens, newest first (never their secrets). Tokens are \
                      made in the admin interface or with `corlith api token create`, never \
                      through the API.",
        needs_account: true,
        params: &[LIMIT, CURSOR],
        request: None,
        success: (200, Some("TokenPage")),
        errors: &[Code::InvalidCursor],
    },
    Operation {
        id: OperationId::RevokeCurrentToken,
        method: Method::Delete,
        path: "/api/v1/tokens/current",
        summary: "Revoke the token of this request",
        description: "Revokes the token the request is made with (audited). Only for token \
                      requests.",
        needs_account: true,
        params: &[],
        request: None,
        success: (204, None),
        errors: &[Code::Forbidden],
    },
    Operation {
        id: OperationId::ListUsers,
        method: Method::Get,
        path: "/api/v1/users",
        summary: "User accounts",
        description: "Accounts by username, for holders of `user.view`.",
        needs_account: true,
        params: &[
            LIMIT,
            CURSOR,
            query("q", "string", "Part of the username or address."),
        ],
        request: None,
        success: (200, Some("UserPage")),
        errors: &[Code::Forbidden, Code::InvalidCursor],
    },
    Operation {
        id: OperationId::GetUser,
        method: Method::Get,
        path: "/api/v1/users/{id}",
        summary: "One user account",
        description: "Any account for holders of `user.view`; otherwise only the caller's own \
                      (any other id is not found).",
        needs_account: true,
        params: &[path("id", "uuid", "The account's id.")],
        request: None,
        success: (200, Some("User")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::ListTypes,
        method: Method::Get,
        path: "/api/v1/types",
        summary: "Content types",
        description: "The content types the caller may read or write items of, with their \
                      fields.",
        needs_account: false,
        params: &[],
        request: None,
        success: (200, Some("ContentTypeList")),
        errors: &[],
    },
    Operation {
        id: OperationId::GetType,
        method: Method::Get,
        path: "/api/v1/types/{type}",
        summary: "One content type",
        description: "A content type and its fields (not found unless the caller may read or \
                      write its items).",
        needs_account: false,
        params: &[TYPE],
        request: None,
        success: (200, Some("ContentType")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::ListItems,
        method: Method::Get,
        path: "/api/v1/types/{type}/items",
        summary: "Items of a content type",
        description: "One page of the items the caller may view, restricted in the database \
                      (the total counts exactly those). Conditions are \
                      `where.<field>.<operator>=<value>`; see the guide for the operators each \
                      field type takes.",
        needs_account: false,
        params: &[
            TYPE,
            LIMIT,
            CURSOR,
            query(
                "order",
                "string",
                "Up to 2 comma-separated `key:asc` / `key:desc`: title, created_at, updated_at \
                 or a sortable field (default created_at:desc).",
            ),
            SELECT,
            EXPAND,
            query(
                "where.<field>.<operator>",
                "string",
                "A condition, up to 8: title.contains, published.eq, owner.eq=me, and per \
                 field type eq, ne, in, contains, gt, gte, lt, lte, is_null, is_not_null.",
            ),
        ],
        request: None,
        success: (200, Some("ItemPage")),
        errors: &[Code::NotFound, Code::InvalidCursor],
    },
    Operation {
        id: OperationId::CreateItem,
        method: Method::Post,
        path: "/api/v1/types/{type}/items",
        summary: "Create an item",
        description: "Creates an item owned by the caller, through the same checks and hooks \
                      as the admin's content form. Answers 201 with the item, `Location` and \
                      `ETag`.",
        needs_account: true,
        params: &[TYPE, IDEMPOTENCY_KEY],
        request: Some("NewItem"),
        success: (201, Some("ItemResult")),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::IdempotencyInProgress,
            Code::IdempotencyMismatch,
            Code::InvalidBody,
            Code::PayloadTooLarge,
            Code::UnsupportedMediaType,
            Code::CsrfFailed,
            Code::ValidationFailed,
        ],
    },
    Operation {
        id: OperationId::GetItem,
        method: Method::Get,
        path: "/api/v1/types/{type}/items/{id}",
        summary: "One item",
        description: "The item, if the caller may view it (otherwise not found, the same answer \
                      as for an id that does not exist). Sends its `ETag`.",
        needs_account: false,
        params: &[TYPE, ITEM, SELECT, EXPAND],
        request: None,
        success: (200, Some("ItemResult")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::UpdateItem,
        method: Method::Patch,
        path: "/api/v1/types/{type}/items/{id}",
        summary: "Change an item",
        description: "Changes the members given (a field set to null is emptied), as the \
                      admin's content form does. Needs `If-Match`.",
        needs_account: true,
        params: &[TYPE, ITEM, IF_MATCH],
        request: Some("ItemChanges"),
        success: (200, Some("ItemResult")),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::PreconditionFailed,
            Code::PreconditionRequired,
            Code::InvalidBody,
            Code::PayloadTooLarge,
            Code::UnsupportedMediaType,
            Code::CsrfFailed,
            Code::ValidationFailed,
        ],
    },
    Operation {
        id: OperationId::DeleteItem,
        method: Method::Delete,
        path: "/api/v1/types/{type}/items/{id}",
        summary: "Delete an item",
        description: "Deletes the item (and what its references' `cascade` setting removes, \
                      each checked). Refused with 409 while something references it with \
                      `restrict`.",
        needs_account: true,
        params: &[TYPE, ITEM, IF_MATCH_OPTIONAL],
        request: None,
        success: (204, None),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::PreconditionFailed,
            Code::CsrfFailed,
        ],
    },
    Operation {
        id: OperationId::ListRevisions,
        method: Method::Get,
        path: "/api/v1/types/{type}/items/{id}/revisions",
        summary: "An item's revisions",
        description: "The item's history, newest first, for callers who may edit the item (as \
                      in the admin).",
        needs_account: true,
        params: &[TYPE, ITEM],
        request: None,
        success: (200, Some("RevisionList")),
        errors: &[Code::Forbidden, Code::NotFound],
    },
    Operation {
        id: OperationId::GetRevision,
        method: Method::Get,
        path: "/api/v1/types/{type}/items/{id}/revisions/{revision}",
        summary: "One revision with its values",
        description: "A revision of the item, for callers who may edit the item.",
        needs_account: true,
        params: &[TYPE, ITEM, path("revision", "uuid", "The revision's id.")],
        request: None,
        success: (200, Some("Revision")),
        errors: &[Code::Forbidden, Code::NotFound],
    },
    Operation {
        id: OperationId::MoveItem,
        method: Method::Post,
        path: "/api/v1/types/{type}/items/{id}/moves",
        summary: "Move an item to another review stage",
        description: "Makes one of the item's moves (listed in its `stage.moves`) on its latest \
                      version or, with `version: live`, on its published one, under the same \
                      checks as the admin: the move's permission, the stage it starts from, \
                      its note and the own-work rule. Needs `If-Match` naming the version's \
                      revision (`stage.latest_revision_id`, or `revision` for the live one).",
        needs_account: true,
        params: &[TYPE, ITEM, IF_MATCH],
        request: Some("MoveRequest"),
        success: (200, Some("ItemResult")),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::PreconditionFailed,
            Code::PreconditionRequired,
            Code::InvalidBody,
            Code::PayloadTooLarge,
            Code::UnsupportedMediaType,
            Code::CsrfFailed,
            Code::ValidationFailed,
        ],
    },
    Operation {
        id: OperationId::ListTranslations,
        method: Method::Get,
        path: "/api/v1/types/{type}/items/{id}/translations",
        summary: "An item's translations",
        description: "The item's language versions the caller may view: each translation's \
                      language, published state, whether it is outdated (the item's \
                      translated text changed since it was last saved) and the language it \
                      was translated from. Not found unless the caller may view the item.",
        needs_account: false,
        params: &[TYPE, ITEM],
        request: None,
        success: (200, Some("TranslationList")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::GetTranslation,
        method: Method::Get,
        path: "/api/v1/types/{type}/items/{id}/translations/{language}",
        summary: "One translation",
        description: "The item's translation into `language` with its own values (its title, \
                      published state and per-language fields the caller may see), if the \
                      caller may view it and the item (otherwise not found, alike). Sends \
                      its `ETag`.",
        needs_account: false,
        params: &[TYPE, ITEM, LANGUAGE_PATH],
        request: None,
        success: (200, Some("TranslationResult")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::PutTranslation,
        method: Method::Put,
        path: "/api/v1/types/{type}/items/{id}/translations/{language}",
        summary: "Add or change a translation",
        description: "Adds the item's translation into `language` (201; `title` is required; \
                      an `Idempotency-Key` makes a retry safe) or changes it (200; needs \
                      `If-Match` naming its revision), through the same checks as the admin's \
                      translation form: the subtype's `translate_own` or `translate_any` with \
                      `language.<code>.translate`, or edit rights on the item; per-language \
                      fields only (a shared field is 422); text formats and files as the \
                      author; review stages as for the item (a staged translation's `If-Match` \
                      names its `stage.latest_revision_id`). A translation the caller may not \
                      view is answered as an empty slot: whoever may not add one into \
                      `language` gets the same 403 whether one is there or not, and whoever \
                      may add one learns only that the language is taken (422 on \
                      `language`); a \
                      `source_language` the caller may not view is no source (422).",
        needs_account: true,
        params: &[
            TYPE,
            ITEM,
            LANGUAGE_PATH,
            IF_MATCH_OPTIONAL,
            IDEMPOTENCY_KEY,
        ],
        request: Some("TranslationChanges"),
        success: (200, Some("TranslationResult")),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::PreconditionFailed,
            Code::PreconditionRequired,
            Code::IdempotencyInProgress,
            Code::IdempotencyMismatch,
        ],
    },
    Operation {
        id: OperationId::DeleteTranslation,
        method: Method::Delete,
        path: "/api/v1/types/{type}/items/{id}/translations/{language}",
        summary: "Delete a translation",
        description: "Deletes the item's translation into `language` (the item and its other \
                      translations stay), for callers who may delete it. A translation the \
                      caller may not view is not found, exactly as one that does not exist. A \
                      published translation of a staged item is deleted without a move, as \
                      an item is.",
        needs_account: true,
        params: &[TYPE, ITEM, LANGUAGE_PATH, IF_MATCH_OPTIONAL],
        request: None,
        success: (204, None),
        errors: &[
            Code::Forbidden,
            Code::NotFound,
            Code::PreconditionFailed,
            Code::CsrfFailed,
        ],
    },
    Operation {
        id: OperationId::GetCard,
        method: Method::Get,
        path: "/api/v1/cards/{id}",
        summary: "An account card",
        description: "An account card as the caller may see it: the fields of the audiences \
                      the caller reaches (one's own card, people administrators, or a card \
                      the site made public), in the request's language where the card has a \
                      translation (its per-language fields; the same audiences in every \
                      language). Anything else is not found, alike.",
        needs_account: false,
        params: &[path("id", "uuid", "The card's id (not the account's).")],
        request: None,
        success: (200, Some("Card")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::GetFile,
        method: Method::Get,
        path: "/api/v1/files/{id}",
        summary: "A file's metadata",
        description: "Metadata of a file the caller may see (public files; private ones as \
                      the file route decides). The bytes are at its `url`.",
        needs_account: false,
        params: &[path("id", "uuid", "The file's id.")],
        request: None,
        success: (200, Some("File")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::ListMenus,
        method: Method::Get,
        path: "/api/v1/menus",
        summary: "Menus",
        description: "Every menu as the caller sees it (links to items the caller may not view \
                      are left out).",
        needs_account: false,
        params: &[],
        request: None,
        success: (200, Some("Menus")),
        errors: &[],
    },
    Operation {
        id: OperationId::GetMenu,
        method: Method::Get,
        path: "/api/v1/menus/{name}",
        summary: "One menu",
        description: "One menu's links as the caller sees them.",
        needs_account: false,
        params: &[path("name", "", "The menu's key.")],
        request: None,
        success: (200, Some("Menu")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::ResolvePath,
        method: Method::Get,
        path: "/api/v1/paths/resolve",
        summary: "What a site path shows",
        description: "The item (a content item or a term) an alias shows, or where a \
                      redirect goes, as a visit of the caller in the request's language would \
                      find it: the language's own aliases first (a translation's, only for \
                      callers who may view that translation), then the site-wide ones. An item \
                      the caller may not view is not found.",
        needs_account: false,
        params: &[Param {
            required: true,
            ..query("path", "string", "A path on this site, starting with `/`.")
        }],
        request: None,
        success: (200, Some("PathResolution")),
        errors: &[Code::NotFound],
    },
    Operation {
        id: OperationId::ListListingItems,
        method: Method::Get,
        path: "/api/v1/listings/{name}/items",
        summary: "A listing's results",
        description: "One page of a listing's results as the caller may see them: every item \
                      passes the same view decision as reading it directly, with the caller's \
                      field access. Only listings that offer the web API (otherwise not \
                      found). The query takes the listing's own visitor filters by key, `sort` \
                      (one of its sort orders), `param` (its address parameter's value) and \
                      `cursor`; anything else is refused.",
        needs_account: false,
        params: &[
            path("name", "", "The listing's key."),
            CURSOR,
            query(
                "sort",
                "string",
                "One of the listing's visitor sort orders, by key.",
            ),
            query(
                "param",
                "string",
                "The value of the listing's address parameter (a term or account id).",
            ),
            query(
                "<filter key>",
                "string",
                "A visitor filter the listing declares, by its key.",
            ),
        ],
        request: None,
        success: (200, Some("ListingPage")),
        errors: &[Code::NotFound, Code::InvalidCursor],
    },
    Operation {
        id: OperationId::Search,
        method: Method::Get,
        path: "/api/v1/search",
        summary: "Search the site",
        description: "Items whose text holds every word of `q` (each as the start of a word), as \
                      the caller may see them, in the request's language: every result passes \
                      the same view decision as reading the item directly, and its title, \
                      snippet, order and the total come only from text the caller may see. `q` \
                      is read up to 200 characters and 8 words of three or more letters or \
                      digits; searches are limited per client and per account like the search \
                      page.",
        needs_account: false,
        params: &[
            query("q", "string", "What to search for."),
            query(
                "type",
                "string",
                "Only items of this entity type (`content` or `term`).",
            ),
            CURSOR,
        ],
        request: None,
        success: (200, Some("SearchPage")),
        errors: &[Code::InvalidCursor],
    },
];

/// The operation `id`.
pub fn operation(id: OperationId) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|operation| operation.id == id)
}

/// Errors `operation` may answer: its own, the common ones and those of a body.
pub fn errors_of(operation: &Operation) -> Vec<Code> {
    let mut codes: Vec<Code> = COMMON_ERRORS.to_vec();
    if operation.request.is_some() {
        codes.extend(WRITE_ERRORS);
    }
    if operation.method.is_write() {
        codes.push(Code::CsrfFailed);
    }
    for code in operation.errors {
        if !codes.contains(code) {
            codes.push(*code);
        }
    }
    codes.sort_by_key(|code| code.status());
    codes.dedup();
    codes
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_operation_once_and_every_route_distinct() {
        let ids: BTreeSet<OperationId> = OPERATIONS.iter().map(|op| op.id).collect();
        assert_eq!(ids.len(), OPERATIONS.len(), "an id is used twice");
        let names: BTreeSet<&str> = OPERATIONS.iter().map(|op| op.id.name()).collect();
        assert_eq!(names.len(), OPERATIONS.len());
        let routes: BTreeSet<(Method, &str)> =
            OPERATIONS.iter().map(|op| (op.method, op.path)).collect();
        assert_eq!(routes.len(), OPERATIONS.len(), "a route is declared twice");
        for op in OPERATIONS {
            assert!(op.path.starts_with(crate::BASE), "{}", op.path);
            assert_eq!(operation(op.id), Some(op));
            // Every path capture is a documented path parameter, and the reverse.
            let captures: BTreeSet<&str> = op
                .path
                .split('/')
                .filter_map(|s| s.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
                .collect();
            let documented: BTreeSet<&str> = op
                .params
                .iter()
                .filter(|p| p.location == In::Path)
                .map(|p| p.name)
                .collect();
            assert_eq!(captures, documented, "{}", op.path);
            // Writes take a body or none, never on GET.
            assert!(op.request.is_none() || op.method.is_write());
            assert!(!errors_of(op).is_empty());
        }
    }
}
