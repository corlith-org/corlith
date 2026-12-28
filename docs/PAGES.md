# Page contract

The server renders a page by naming a React component and passing props. This file is the
contract between `corlith-admin` (which produces the props) and `frontend/` (which renders
them). Change both sides together.

Conventions: JSON keys are `snake_case`; ids are UUID strings; timestamps are RFC 3339
strings; forms submit with the Inertia client (JSON body) and receive validation errors in
the shared `errors` prop keyed by the same field names they sent. `DELETE`/`PUT` are real
HTTP methods. Every mutating request carries the `X-XSRF-TOKEN` header (the client does
this automatically from the `XSRF-TOKEN` cookie). That cookie comes with every page except the
public pages that hold no form that posts (`Site/*` and a plugin's page without such a form),
which set no cookie for a visitor who has no session: a form added to one of those needs its
handler to stop saying `Inertia::without_forms` (ARCHITECTURE "Cookies").

## Shared props (present on every page)

```ts
interface SharedProps {
  site: { name: string; account_links?: false; icon?: string };  // `false`, sent only when the site shows
                                         // visitors no "Log in" link (`visitor_account_links`); `icon`: the address of the
                                         // icon in the browser tab, when one is set
                                         // `preview?: string`: its name, on a preview of a site
  auth: {
    user: { id: string; username: string; email: string } | null;
    roles: string[];
    permissions: string[];   // empty for admins; check is_admin first
    is_admin: boolean;
  };
  errors: Record<string, string>;        // first message per field; {} when valid
  old?: Record<string, unknown>;         // previous form input; only after a validation failure
  menu: MenuItem[];                      // admin navigation, already filtered by access; in groups on pages of the administration
  language: {                            // the page's language (`RequestLanguage`)
    code: string; name: string; dir: "ltr" | "rtl";
    source: "url" | "domain" | "header" | "preference" | "default";
    default: string;                     // the site language's code
    enabled: { code: string; name: string; dir: "ltr" | "rtl" }[];
  };
  theme?: ThemeProp;                     // every page but the admin's: see "Themes, zones and pieces"
}
interface MenuItem { label: string; href?: string; icon?: string; group?: MenuGroup; children?: MenuItem[] }  // with group and without href: the heading of a group, on pages of the administration only
type MenuGroup = "content" | "plugins" | "structure" | "appearance" | "people" | "languages" | "system" | "own"  // plugins: their main pages this person may open; own: shown at the person's name in the top bar
```

The HTML root carries the page's language: `<html lang="…">`, with `dir="rtl"` for a
right-to-left language (`corlith_http::DocumentLanguage`); the client keeps both in step on
client-side visits (`lib/language.ts`).

Flash messages are not a prop. They arrive on the page object itself (Inertia's page-level
`flash`) as `page.flash.messages: { level: "success" | "info" | "warning" | "error";
message: string }[]` and are shown once.

A failed CSRF check renders the `Error` page with status 403 and code `csrf`. The client sends
such a request once more, with the token the refusal set, before it shows that page. A sign-out
(`POST /logout`) whose session another request ended first is answered in the same way, and is
sent up to twice more. The app's own streamed requests and uploads are sent once more likewise.

When `app.base_url` is https or this machine, every page rendered for a signed-in account sets
`encryptHistory`, whatever its component (`Site/*`, `Error` and `Auth/*` included), and so does
every `Admin/*` page, whoever is shown it (`Admin/Plugins/Page` can be shown to a visitor); a
partial answer does like the whole page. The pages the tables below name set it at any address
(ARCHITECTURE "Two-step sign-in", "In the browser"). Every such page, and every page rendered for a
signed-in account at any address, is sent with a `Cache-Control` that includes `no-store`, as a
document and as a page object, partial answers and the `Error` page included.

A document that was not rendered on the server (every page of the administration, every page for a
signed-in account, and any page when the render service is off or fails) has an empty
`<div id="app">`, and before it a `<noscript>` text in the page's language: `app-no-script` of the
public catalogue. Where that language's catalogue does not have it the text is English, in an element
with `lang="en" dir="ltr"`.

## Shared shapes

```ts
interface Paginated<T> { items: T[]; total: number; limit: number; offset: number }
interface FieldDefinition {
  name: string; label: string; description: string;
  field_type: string;            // text | long_text | formatted_text | integer | decimal
                                 // | boolean | datetime | email | url | list
                                 // | entity_reference | json | file | image | <custom>
  required: boolean;
  cardinality: number | null;    // null = unlimited; 1 = single value
  per_language: boolean;         // each translation has its own value (else shared)
  settings: Record<string, unknown>;   // e.g. { max_length }, { allowed_values: string[] },
                                       // { target_type, target_subtypes,
                                       //   on_delete: "restrict" | "set_null" | "cascade" },
                                       // { allowed_formats?: string[] } (formatted_text)
}
interface Subtype {
  entity_type: string; name: string; label: string; description: string;
  fields: FieldDefinition[];
}
interface EntitySummary {
  id: string; entity_type: string; subtype: string; title: string;
  published: boolean; owner: string | null;   // owner username
  updated_at: string;
}
interface Entity extends EntitySummary {
  revision_id: string; created_at: string;
  fields: Record<string, unknown>;   // single value, or array when cardinality != 1
  language: string;                  // the language this version is in (`und`: before languages)
}
// A `formatted_text` value: what the author wrote and its format's key. Sent and
// stored as is; never rendered markup.
interface FormattedTextValue { value: string; format: string }
// Markup the server's text formats rendered and sanitised. Safe ONLY as the content of an
// element: the frontend renders it with `components/FormattedText` (the one place it inserts
// markup; a lint rule and a test keep it the only one), never in an attribute, a title, a
// meta tag or a script. It is an object so that it cannot be passed where a string goes.
interface SafeHtml { safe_html: string }
interface TextFormatChoice { name: string; label: string; permitted: boolean }
```

## Pages

| Component | Route | Props | Actions |
|---|---|---|---|
| `Auth/Login` | `GET /login?to=` | `{ accounts: { registration: boolean; password_reset: boolean }, to: string \| null }` (`to` is a page of this site to go on to, at most 2000 bytes, `null` for anything else; which links the page offers: "Create an account" to `/register` only while sign-up is open, "Forgot your password?" to `/forgot-password` only while password reset is on) | `POST /login { identifier, password, to? }` (`to` is checked again and followed once the sign-in is complete, second step included; every failure is `errors.identifier`: one uniform message for unknown account / wrong password / blocked, or "Too many attempts. Try again in N minutes." when throttled — the same for known and unknown identifiers); a correct password signs in at once only for an account without two-step sign-in; an account with an authenticator gets a 302 to `/login/two-step`, one whose role requires two-step sign-in and has none a 302 to `/login/two-step/setup` — in both cases nobody is signed in yet (see "Two-step sign-in"); `POST /logout` |
| `Auth/Register` | `GET /register` (only while `accounts.registration = "open"`; otherwise this and every route below answer exactly like an unknown URL, 404) | `{ to: string \| null }` (as `Auth/Login`) | `POST /register { email, to? }` — the address, and the page of this site to go on to once the person has signed in, which stays in this browser's session and is in no mail; any other field is ignored. The username, the password and whether update emails are wanted are chosen from the mailed link, so nobody can plant any of them on someone else's address, and whether a username is free can never depend on another address (seventh review X1, eighty-third review BX3). Shape errors (`email`, including an address in a compatibility form such as full-width letters) are reported; everything else is **identical** whether or not the address has an account: a 302 to `/login` (with the same `to`) with the flash "If that address can be used, we have sent a message to it. Open the link in it to confirm the address and choose your username and password." — and the same database writes (one queued request, nothing else; what differs is only the message the address's owner receives). A client over its mail budget gets the same flash plus " You have made many requests: wait about N minute(s) before asking again." and nothing is written. Served only through `corlith_mail::AccountRequests`; the client the budgets count is the proxy-aware address |
| `Auth/Verify` | `GET /verify?token=` (registration open only) | `{ token: string }` — the token of the link when it looks like one (`<uuid>.<64 hex>`), else `""`; the page removes the query from the address bar. Sent with `Cache-Control: no-store` and `Referrer-Policy: no-referrer` | `POST /verify { token, username, password, password_confirmation, updates_opt_in }` (the token travels in the body, never the URL; the page asks for the username first). `updates_opt_in`: whether the link's holder wants product and security update emails, `false` when omitted or left unticked; the time of a yes is stored with it. Nothing sends those emails yet. Success: 302 to `/login` with the flash "Your address is confirmed and your password is set. You can log in." — **nobody is logged in**; the account carries the chosen username. Errors, shown on the same page (a 302 back to `/verify?token=…` with the token only if it is token-shaped; the page sends no `Referer`, so there is no "back"): `password_confirmation` ("does not match the password", the token is not used up), `token` (one message, "is invalid or has expired", for a token that is unknown, malformed, wrong, expired or already used — checked before anything else, so only a link's holder learns about usernames; the page then shows "The link is invalid or has expired" with a link to ask for a new one; also "has been tried too many times; wait a while and try again" past the redemption budgets, per client and per link, and "is being used by another request; try again in a moment" while another request redeems the same link — for these two the page keeps the form and shows the reason), `username` (shape, or "is already taken"; the token is not used up), `password` (the auth crate's policy, the token is not used up). Audited as `user.verify_email` by the token holder, without the token |
| `Auth/Pass` | `GET /login/pass/{plugin}/{rule}?to=` (404 unless that rule has a password set) | `{ action: string, to: string }`: `to` is a path of this site | `POST` to the same address `{ password, to }`: 303 to `to` with the cookie `corlith-pass` (or `corlith-pass-browser`, which ends with the browser, where the rule says so), or an error on `password`; ten tries a minute per client, 60 per network, 600 per rule |
| `Auth/ForgotPassword` | `GET /forgot-password` (only with a mail transport and `accounts.password_reset`, default on; else 404 like an unknown URL) | `{}` | `POST /forgot-password { email }` (an email address, not a username: finding the account of a username on the request path would make the work depend on whether it exists). A malformed address is `errors.email`; otherwise the answer and the writes are identical for every address: a 302 to `/login` with the flash "If an account uses that address, we have sent a message to it with a link to choose a new password." (plus the wait hint when over the client's budget). Only an active account with a confirmed address receives a link |
| `Auth/ResetPassword` | `GET /reset-password?token=` (same condition) | `{ token: string }` (as `Auth/Verify`; `no-store`, `no-referrer`) | `POST /reset-password { token, password, password_confirmation }` — as `Auth/Verify` (no username), with the flash "Your password was changed. Log in with the new password." Success ends **every** session of the account (its credential epoch moves on), voids its other links, is audited as `user.password_reset`, and mails the owner a "your password was changed" notice; nobody is logged in |
| `Setup/Index` | `GET /setup?step=` (only while `corlith setup` runs, and only for the browser that gave its code: ARCHITECTURE "Setting up a new site"; never on a site) | `SetupProps` in `types/contract.ts`: `{ step, steps: { name, done }[], answers, busy, exposed, take_over }` — `answers`: those of this step so far, never a password, only `has_password`; `busy`: the site is being made (`GET /setup/state` answers `{ busy }`); `exposed`: the page came over plain http from another machine; `take_over`: a code this browser asked for lets another one take over | `POST /setup/{step}` with the step's answers, 302 to the next step; errors are keyed `<step>.<answer>`, or `form`. `POST /setup/administrator { username, email, password }` makes the site and answers with a full visit to `/admin`, signed in, or to `/login` of the site's address when the browser is at another one. `POST /setup/take-over` writes a code for another browser on the server and answers a 302 back to the step. The page that asks for the code is plain HTML and no Inertia page |
| `Auth/Address` | `GET /account/address` (signed in, on a site that sends mail, else like an unknown URL; `no-store`, `no-referrer`, `encryptHistory`) | `{ email: string, confirmed: boolean, waiting: { address: string; expires_at: string } \| null, second_step: boolean, updates: { wanted: boolean; since: string \| null } }` — `updates`: whether the account wants product and security update emails, and since when (`null` also for a choice an earlier version stored without its time); `waiting`: the address a link was asked for and not used, the same whether or not another account has it; `second_step`: the account has an authenticator | `POST /account/address { email, password, otp? }`: asks to change the address. 302 back with one flash for every address; errors `email` (shape, or "is your address already"), `password`, `otp`. `POST /account/address/link`: sends the link to the address in use, without a password; error `address` when it is confirmed. `POST /account/address/updates { updates_opt_in }`: asks for update emails or withdraws that, without a password; error `updates_opt_in` when they are asked for while the address is not confirmed. Nothing is sent on the request path. Audited as `user.address_link`, without the address |
| `Auth/Security` | `GET /account/security` (signed in; no permission; never an agent or an API token; `no-store`, `no-referrer`, `encryptHistory`; the posted addresses answer a `GET` with a 302 here) | The props of `Admin/Account/Security`: the same page, for everybody with an account | The same forms and answers, under `/account/security/…` |
| `Auth/ConfirmAddress` | `GET /account/address/confirm?token=` (on a site that sends mail; `no-store`, `no-referrer`) | `{ token: string, signed_in: boolean }` (`token` as `Auth/Verify`). Opening the page changes nothing; without a session it says to sign in and open the link again | `POST /account/address/confirm { token }`, signed in as the account that asked: 302 to `/account/address`. With another address than before the other sessions, the API tokens and the links of the account end. Error, shown on the same page: `token` ("is invalid or has expired" for every link that cannot be used, also another account's and one whose address was taken since; "has been tried too many times; …"). Audited as `user.address` |
| `Auth/SignInLink` | `GET /sign-in-link?token=` (on every site: only the operator makes such links, `corlith user sign-in-link`) | `{ token: string }` (as `Auth/Verify`; `no-store`, `no-referrer`). Opening the page does not use the link up; its button does | `POST /sign-in-link { token }`: success uses the link up, replaces the session id, signs the account in and answers a 302 to the intended page, as a password does. Error, shown on the same page: `token` ("is invalid or has expired" for every link that cannot be used: unknown, malformed, wrong, expired, used, voided, or of an account that is blocked or has since got two-step sign-in unless the link was made for recovery; also the two "not right now" answers of `Auth/Verify`). Audited as `user.sign_in_link.used`. It is no step-up: a change that asks for the password still asks for it |
| `Auth/TwoStep` | `GET /login/two-step` (only while this browser holds a pending sign-in for an enrolled account; otherwise, or once it has expired, a 302 to `/login` with an error flash "Your sign-in took too long or was not started here. Log in again.") | `{}` | `POST /login/two-step { otp }` — a six-digit code from the authenticator app, or one of the account's recovery codes (spaces and hyphens ignored, any case). Success: the session id is replaced, the account is signed in and the answer is a 302 to the intended page (`/admin` with `admin.access`, else `/`); a recovery code is used up and the next page flashes how many are left (audited `user.two_step.recovery_code_used`). Errors: `otp` "This code is not valid." (a wrong, reused or malformed code), "Too many attempts. Try again in N minutes." (per account, per client address and per network, like passwords). `POST /login/two-step/cancel` forgets the pending sign-in (302 to `/login`) |
| `Auth/TwoStepSetup` | `GET /login/two-step/setup` (only while this browser holds a pending sign-in of an account whose role requires two-step sign-in and that has none; else as `Auth/TwoStep`) | `{ stage: "proof" \| "setup", mailed: boolean, enrolment: TwoStepEnrolment \| null }` — first an **enrolment code** (`stage: "proof"`: `mailed` says whether this sign-in mailed one to the account's confirmed address; otherwise an administrator or the operator issues one), then the authenticator (`stage: "setup"`); `enrolment` (the secret) is in the one response to the proof, never in a `GET` (fifteenth review F2, F4) | `POST /login/two-step/setup { otp }`: at `proof`, the enrolment code (errors `otp`; under the second-step budget) answers this page at `setup` with `enrolment`; at `setup`, a current code of the new authenticator (errors `otp`) answers `Auth/TwoStepCodes` (200, not a redirect: the codes are in this one response): the authenticator is in force, the account is signed in with a new session id. Pages carrying a secret or codes set `encryptHistory` |
| `Auth/TwoStepCodes` | — (only as the answer to a completed `POST /login/two-step/setup`) | `{ recovery_codes: string[], continue_url: string }` — the ten new recovery codes, shown this once, and where to go next | — |
| `Admin/Account/Security` | `GET /admin/account/security` (`admin.access`; every response `no-store`, `encryptHistory`; a `GET` of an address its forms post to — `/admin/account/security/two-step`, `/admin/account/security/two-step/confirm`, `/admin/account/security/recovery-codes` — is a 302 to this page: those posts answer the page itself, so a reload or the way back after a refused form lands there) | `{ two_step: { enrolled: boolean; enrolled_at: string \| null; recovery_codes_left: number; required: boolean; setup_in_progress: boolean }, enrolment: TwoStepEnrolment \| null, recovery_codes: string[] \| null, address: { href: string; email: string; confirmed: boolean } \| null, sessions: { here: { signed_in_at: string \| null }; others: { key: string; signed_in_at: string \| null; expires_at: string }[]; complete: boolean }, preview_links: { links: { id, title: string \| null, by_token: boolean, made_at, until, first_opened_at: string \| null }[]; complete: boolean } }` — `preview_links`: the account's own live links that share a preview, newest first, at most 100 (`complete: false`: there are more), never an address; `title` is `null` for an item the account may not view any more; `sessions`: this browser's session and the account's others, each by the key it is stored under, which signs nobody in; `complete: false`: there may be more than were looked for; `signed_in_at` is `null` for a session from before it was kept; `address`: the way to `Auth/Address`, `null` on a site that sends no mail; `required`: one of the account's roles requires two-step sign-in (the authenticator can be replaced, not removed); `setup_in_progress`: this browser started a setup that may still be confirmed; `enrolment`: the new authenticator's secret, **only** in the response to the `POST` that started it (never on a `GET`, never again: fifteenth review F4); `recovery_codes`: new codes, in the one response that made them | `POST /admin/account/security/two-step { password, otp? }` (step-up: the current password under the step-up budget and, while an authenticator is in force, a current code of it or a recovery code; errors `password`, `otp`) answers this page with `enrolment` (an authenticator already in force stays in force until the new one is confirmed); `POST /admin/account/security/two-step/confirm { password, otp }` (the password again and a code of the new authenticator; errors `password`, `otp`, also "Start again: no new authenticator is being set up in this browser.") answers this page with `recovery_codes`; `POST /admin/account/security/two-step/cancel` (302 back, nothing changes); `POST /admin/account/security/recovery-codes { password, otp }` (new codes replace the old ones; errors `password`, `otp`) answers this page with `recovery_codes`; `DELETE /admin/account/security/two-step { password, otp }` (errors `password`, `otp` — refused while a role requires two-step sign-in; 302 back with a flash). `POST /admin/account/security/sessions { session, password, otp? }`: `session` is the key of one of `others`, or `all` for every one but this browser's, which ends the API tokens too (errors `session`, `password`, `otp`; audited `user.sessions.end`; 302 back with a flash; the owner is told by mail). `DELETE /admin/account/security/preview-links` withdraws every link to a preview the account made, `DELETE …/preview-links/{link}` one of them (no password, for it only takes access away; audited `content.preview_link`; 302 back with a flash). Every change is audited (`user.two_step.begin`, `user.two_step.enrol`, `user.two_step.recovery_codes`, `user.two_step.remove`), mailed to the account and moves the account's credential epoch: its other sessions and its API tokens end, this browser stays signed in (a new session id) |
| `Admin/Dashboard` | `GET /admin` | `{ stats: { content: number; users: number; plugins: number }, recent: EntitySummary[], warnings: string[], backups: { health: "waiting" \| "good" \| "failed" \| "overdue"; place: string; kept: number; encrypted: boolean; kept_unencrypted: number; last_good: string \| null; failed_at: string \| null; error: string \| null; note: string \| null; next: string \| null; running: boolean } \| null, can_back_up: boolean, backup_records: { state: "running" \| "kept" \| "failed" \| "stopped" \| "deleted" \| "missing" \| "changed"; started_at: string; ended_at: string \| null; bytes: number \| null; encrypted: boolean; asked: boolean; place: string; error: string \| null }[], backup_mail: { wanted: boolean; to_all: boolean } \| null, time_zone_settings: string \| null, first_steps: ("two_step" \| "mail" \| "content")[] }` (`backup_records`: the newest 100 runs, newest first, for whoever holds `site.status` while the site makes backups, else empty; `backup_mail`: for an administrator while the site makes backups, whether they are mailed when one fails (`PUT /admin/backups/notices` `{ wanted }`) and whether every administrator is mailed because all turned it off; `backups`: how the backups the site makes by itself stand, for whoever holds `site.status`, and null when it makes none; `can_back_up`: the viewer is an administrator, and may start one with `POST /admin/backups/now` (step-up; audited `backup.start`; refused while one is written or waits); `first_steps`: what is left to do on a site `corlith setup` made in the last thirty days, for its administrators; each goes away once it is done; `warnings`: configuration the running site found unsafe, one sentence each and empty normally — requests that arrive from a private or loopback address carrying `X-Forwarded-For` or `Forwarded` while `http.trusted_proxies` is empty, so every visitor shares one client address; the page shows them as a warning notice; `/healthz` lists the same as `warning:` lines after `ok`; `time_zone_settings`: where to choose the site's time zone, for whoever holds `publishing.administer`, until one is chosen) | — |
| `Admin/Content/Index` | `GET /admin/content/{type}?subtype=&status=&stage=&q=&text=&offset=` | `{ entity_type: string, subtypes: Subtype[], items: Paginated<EntitySummary>, filters: { subtype: string; status: string; stage: string; q: string; text: string }, stages: { name: string; label: string }[] }` (only what the user may view, counted the same way: see "Entity lists" below; `stages`: the stages of the stage sets covering the type's content types, empty without any — the page then offers no stage filter; `stage` matches an item's current stage, and for whoever may view the type's unpublished items its pending version's stage too; `q` matches titles, `text` searches the full text of `content` and `term` items — every language, each item once as its original, most relevant first, from the searcher's search budget: see "Search"; the index holds current versions only, so a `text` search ignores `stage` and answers it as empty) | `DELETE /admin/content/{type}/{id}`; refused because a `restrict` reference points at it → 303 to `Admin/Content/References` with an error flash |
| `Admin/Content/References` | `GET /admin/content/{type}/{id}/references` (needs view access to the item) | `{ entity: EntitySummary, referrers: { id: string; entity_type: string; subtype: string; title: string; field: string; edit_url: string \| null }[], hidden: number }` — referrers the user may not view are only counted in `hidden`; `edit_url` only where the user may edit | — |
| `Admin/Content/Form` | `GET /admin/content/{type}/new/{subtype}?form=`, `GET /admin/content/{type}/{id}/edit?form=` | `{ subtype: Subtype, entity: Entity \| null, entry_form: EntryFormOffer, terms: FormTerms, text_formats: TextFormatChoice[], item_key: { value: string \| null; may_set: boolean } \| null }` (`item_key`: the item's stable key, and whether the user may give it one — it has none, and the user holds `content.set_keys` —; `null` for a translation) (`entry_form`: the entry form `?form=` names, default `default` — the components it offers in order, each with its control, settings, label, help, placeholder, requiredness and section, its sections, and the forms to switch to; a field it does not offer is not shown; `terms`: per field with a term input, the term set and the terms the user may view, and whether the user may add one by name) (`text_formats`: every text format, `permitted` when the user holds its `text.format.<name>.use`; a `formatted_text` field offers the permitted ones among its `allowed_formats`, and shows a stored value's other format without offering it) | `POST /admin/content/{type}/new/{subtype}` or `PUT /admin/content/{type}/{id}` with `{ title, published, fields, key?, revision_id?, entry_form?, move?, note?, saved_at? }` (`key`: the item's first key; empty, or the one it has, changes nothing; 403 without `content.set_keys`; an error on `key` for one that is malformed or not free — the item that has it is named only to who may view it —, for an item that has another and for a translation) (`saved_at`: when the account's working copy was saved that the form has seen last, else `null`) (with review stages — `stages` not null, see "Review stages" below — the form shows no Published checkbox and sends `published` unchanged; `move` names a move of the latest version to make with the save, `note` its note; a change of `published` without a move is an error on `published`, a move that is not offered on `move`, a missing note on `note`) (held to the entry form: a field it does not offer keeps its stored value, a value sent for it is ignored; a field it requires must have a value, `fields.<name>` "is required"; an unknown form is 404; a term input with `create_new` takes `{ "new": "<name>" }` items, which become terms when the user holds `term.<set>.create`, else `fields.<name>`) (a `formatted_text` value is `FormattedTextValue`; a format that does not exist, that the user may not use, or text over its limits is an error on `fields.<name>` — a value exactly as already stored is kept without the permission); `POST /admin/text/preview { format, value }` (plain `fetch`, JSON, `X-XSRF-TOKEN`; needs `admin.access` and the format's permission, else 403; at most a burst of 10 and then one every 2 s per account, else 422 on `value`; an unknown format is 422 on `format`) answers `{ html: SafeHtml }`, shown through `FormattedText`. Also `stages: ContentStages \| null` (see "Review stages" below), `working_copy: WorkingCopy \| null` (the user's own autosaved edit of this item, or of a new item of this content type, with `conflict` when the item has a newer revision than the one the edit started from), `draft_saved_at: string \| null` (when that copy was last saved, also when it is not offered: the first `saved_at` an autosave sends), `composition: Record<string, CompositionRules>` (for each composition field the entry form offers: the part kinds with their settings, the text format, whether the user may write in it, the marks and link kinds it allows, `max_parts`, `max_depth`) and, for an existing item, `may_share: boolean` (whether the user may make links that share a preview) and `schedule: ScheduleState` (`{ allowed, time_zone, publish, unpublish, revision_id }`, each time `{ at: UTC, local: "YYYY-MM-DDTHH:MM" in the site's zone, current }`, `current` when it is bound to the item's current revision: a publish bound to an earlier one is skipped when due; the scheduler's own saves keep it bound; saving the schedule again binds it to the revision the form shows, `revision_id`). Autosave: `POST /admin/content/{type}/{id}/working-copy` or `POST /admin/content/{type}/new/{subtype}/working-copy` with `{ title, published, fields, revision_id?, entry_form?, saved_at }` (`saved_at`: when the copy was saved that this window has seen last, else `null`; one another window has saved since is not written over, 422 on `saved_at`; plain `fetch`, JSON, `X-XSRF-TOKEN`; held to the entry form — fields it does not offer are dropped — and checked like a save's values without the `required` rule; at most a burst of 30 and then one a second per account, else 422 on `working_copy`; at most 25 copies per account, the least recently saved dropped) answers `{ id, saved_at, conflict }`; `POST …/working-copy/discard` with `{ saved_at }`, held to the same, answers `{ discarded }`; a successful save through the form deletes the copy, unless another window has saved it since `saved_at`. Schedule: `PUT /admin/content/{type}/{id}/schedule { publish_at, unpublish_at, revision_id }` (wall-clock times in the site's zone, empty clears; `revision_id`: the `schedule.revision_id` the form was rendered with — a time is set only on the version its author saw, else an error on `revision_id`; needs `publishing.schedule` and edit access; a past time, one more than ten years ahead or one a clock change skips is an error on that key; an unpublish time not after the publish time is an error on `unpublish_at`) |
| `Admin/Design/Edit` | `GET /admin/content/{type}/{id}/design?field=` (update access to the item, a composition field whose settings have `design` and which the default entry form offers, else 404; without `field` the first such field) | `DesignEditProps`: see "Designer", "Editor" | the saves listed there |
| `Site/Plugin` | a public route of a plugin: `GET` at its address on the site or `/plugins/{id}/{*path}`, and what its forms answer | `{ plugin: { id: string; name: string }, document: UiDocument, layout: Layout }` — `document` as drawn by the host: links are addresses of the site, `rich_text` has `html` (`SafeHtml`), forms and actions a `ticket`, and `words` are the host's own in the page's language. The code and styles that draw it load only where a document is shown | native forms (no script, no CSRF token): `_ticket`, `contact-website` (left empty) and the fields; a refused one is a 303 back with `errors` and `old` (`old._form` is the form's `key`) |
| `Site/Account` | `GET /account` (signed in; anybody else is sent to sign in; `no-store`) | `{ layout: Layout, pages: { title: string; href: string }[], address: { href: string; email: string; confirmed: boolean } \| null }`: the way to `Auth/Address` (`null` on a site that sends no mail), the `[[account_pages]]` of running plugins that this person may open, in the page's language, and always the way to `Auth/Security`. Public pages say where it is in `auth.account` to whoever is signed in | — |
| `Site/Closed` | any public address a plugin's gate closed with a message (403; `private, no-cache`) | `{ message: string \| null, summary: { title, text } \| null, pass: string \| null, sign_in: string \| null }`: `summary` only where the visitor could see the item if it were open. A gate that answers with a document of the plugin's renders `Site/Plugin` with it (503, 401 or 403) and the same ways in as links below it | |
| `Site/Preview` | `GET /admin/content/{type}/{id}/preview?presentation=`, `GET /admin/content/{type}/new/{subtype}/preview?presentation=` | `Site/Entity`'s props built from the **requesting account's own** working copy (field access decided on the stored item, or for a new item on an unsaved one the user would own), plus `preview: { presentation, presentations: { name }[], edit_url }`; `layout.meta.noindex` is `true`. Not found when the account has no copy or may no longer edit the item (another account's copy is never read: there is no copy id in the address). `Cache-Control: no-store`, `X-Robots-Tag: noindex, nofollow`, outside the page cache; rate-limited per account (a burst of 10, then one a second). Opened by the editor in a new window (`noopener`), never framed: the content security policy is unchanged (`frame-ancestors 'none'`). The page reloads its props every 4 s while open (`usePoll`). | — |
| `Admin/Content/Scheduled` | `GET /admin/scheduled` | `{ items: ScheduledChange[], time_zone: string, can_administer: boolean, settings_url: string \| null, preview_links: { max_days: number, limit: number } }` — the pending publish/unpublish changes of the items the user may view, soonest first (at most 500), each `{ id, item, entity_type, title, action, run_at, local, scheduled_by, edit_url }` | `PUT /admin/scheduled/settings { time_zone }` (an IANA zone name; the form is on `Admin/Config/Index` for whoever may open it, else here; `publishing.administer`; through the authority gate, audited `editorial.settings.update`); `PUT /admin/scheduled/preview-links { max_days }` (the longest a new preview link may last, 1 to `limit`; `publishing.administer`, audited `editorial.settings.update`) |
| `Admin/Content/ShareLinks` | `GET /admin/content/{type}/{id}/share-links` (`publishing.share_previews`, and the right to edit the item and view it unpublished) | `{ item: { title, edit_url }, url: string, links: ShareLink[], shareable: boolean, lifetime: { default_days, max_days }, created: { address, until } \| null }` — the live links that share a preview of the item, newest first, each `{ id, made_by, by_token, made_at, until, first_opened_at }`, never an address. `created` is there only in the answer to making one. Sent `no-store` | `POST` to the same address `{ days }` answers with the page itself and `created` (errors: `days`, `item`); `DELETE` to it withdraws every link of the item, `DELETE …/share-links/{link}` one |
| `Admin/Content/Revisions` | `GET /admin/content/{type}/{id}/revisions` | `{ entity: EntitySummary, revisions: { id: string; title: string; author: string \| null; message: string; created_at: string; current: boolean; pending: boolean; stage: string \| null; by: { kind: "operator" \| "account" \| "unattended" \| "system" \| "plugin" \| "visitor" \| "self_service"; front: string \| null; tool: string \| null; token: string \| null } \| null }[] }` (`pending`: the item's pending version, listed only for whoever may view the item unpublished; `stage`: the stage the revision was saved in; the page shows a stage column when any revision has either; `by`: how the revision was made, as the save pipeline recorded it — never from what was submitted —, `null` for a revision written before that was recorded; `token` is the API token's id, only for a reader holding `audit.view`, who sees it in the audit log too) | `POST /admin/content/{type}/{id}/revisions/{revision}/revert` |
| `Admin/Structure/Index` | `GET /admin/structure` | `{ entity_types: { name: string; label: string; subtypes: Subtype[] }[] }` | `DELETE /admin/structure/{type}/{subtype}`; `POST /admin/structure/designed-page` (the content type `designed_page`, as a new site has it; offered while no content type can be designed; 409 where it exists) |
| `Admin/Structure/Form` | `GET /admin/structure/{type}/new`, `GET /admin/structure/{type}/{subtype}/edit` | `{ entity_type: string, subtype: Subtype \| null, field_types: { name: string; label: string }[] }` | `POST /admin/structure/{type}` or `PUT /admin/structure/{type}/{subtype}` with a full `Subtype` (fields in order); `POST /admin/structure/{type}/{subtype}/rename { new_name }` (entities, permissions and every role's grant of them move with the subtype; 302 to the renamed subtype's edit page; errors: `new_name`) |
| `Admin/People/Index` | `GET /admin/people?q=&offset=` | `{ users: Paginated<{ id: string; username: string; email: string; status: "active" \| "blocked" \| "pending"; roles: string[]; last_login_at: string \| null; card: string \| null }>, filters: { q: string }, registration_open: boolean }` (a `pending` user is a sign-up whose address is not confirmed yet; it cannot log in, carries a placeholder username (`pending-<id>`) until its link's holder chooses one, cannot be given roles, and is deleted when its link expires or at the latest three days after it was created, also once sign-up is closed; `registration_open`: the site's sign-up is open, so a link can be sent again; the resend button is labelled with the address) | `DELETE /admin/people/{id}`; `POST /admin/people/{id}/resend-verification` (`user.administer`; only a pending sign-up, 409 otherwise and 409 while sign-up is closed; sends a fresh link to the stored address through the same request path as the public form — the old link stops working — and is audited as `user.resend_verification`, twice: `attempted` and `completed`) |
| `Admin/People/Form` | `GET /admin/people/new`, `GET /admin/people/{id}/edit` | `{ user: { id; username; email; status; roles; two_step_enrolled: boolean; two_step_required: boolean; lent_roles: { user_id: string; role: string; given_by: string; ends_at: string }[] } \| null, roles: { name: string; label: string }[], can_reset_two_step: boolean, second_step: boolean, enrolment_code: string \| null }` (`two_step_required`: a role of the account requires two-step sign-in; `second_step`: the visitor has an authenticator, so a code of it is asked for with their password; `enrolment_code`: a new code for the account, **only** in the response to the `POST` that made it; `can_reset_two_step`: the user holds the restricted `user.two_step.reset`, or is an administrator; `lent_roles`: the roles plugins gave the account until a moment, `given_by` being `plugin:<id>`; they are no part of `roles`) | `POST /admin/people` or `PUT /admin/people/{id}` with `{ username, email, status, roles, password? }` (a non-administrator may change only accounts whose every role they could assign themselves, and assign only such roles: otherwise 403; a new address, status, role set or password ends the account's sessions and links, and a new address is unconfirmed until verified); `POST /admin/people/{id}/two-step/reset { password, otp? }` (removes the account's authenticator and recovery codes: `user.two_step.reset` — restricted — or an administrator, and the takeover rule of account changes; `password` is the acting user's own current password and `otp` a code of their own authenticator, errors `password`, `otp`; audited `user.two_step.reset`; ends the account's sessions; 302 to the edit page with a flash); `POST /admin/people/{id}/two-step/enrolment-code { password, otp? }` (the same rules, and `user.administer`; only for an active account that must set up an authenticator and has none, else error `password`; `no-store`, `no-referrer`, `encryptHistory`; audited `user.two_step.enrolment_code`, and the owner is told by mail that a code was made) answers this page with `enrolment_code`; a `GET` of that address is a 302 to the edit page |
| `Admin/People/Permissions` | `GET /admin/people/permissions` | `{ roles: { name: string; label: string; is_admin: boolean }[], permissions: { id: string; title: string; declared_title: string; description: string; restricted: boolean; provider: string; unavailable: Record<string, string> }[], grants: Record<string, string[]>, confirm_restricted_roles: string[] }` — `title` is in the viewer's language (a catalogue's or an override's wording), `declared_title` is the permission's declared English (what the install review showed); the page shows the key, and the declared title when it differs; `unavailable` maps a role name to why the permission can never be granted to it (restricted permissions are never granted to `anonymous`); newly granting a restricted permission to a role in `confirm_restricted_roles` (`authenticated`) needs `confirm_restricted: true` | `PUT /admin/people/permissions { grants, confirm_restricted? }` (errors: `grants.<role>`, `grants`, `confirm_restricted`) |
| `Admin/People/Roles` | `GET /admin/people/roles` | `{ roles: RoleRow[], can_set_admin: boolean }` | `DELETE /admin/people/roles/{role}` (built-in roles refused with 409) |
| `Admin/People/RoleForm` | `GET /admin/people/roles/new`, `GET /admin/people/roles/{role}/edit` | `{ role: RoleRow \| null, can_set_admin: boolean }` | `POST /admin/people/roles { name, label, position, is_admin, two_step_required? }` or `PUT /admin/people/roles/{role} { label, position, is_admin, two_step_required? }` (only administrators change `is_admin`; `two_step_required` under the same rules as the rest of the role — only administrators change it on an administrator role — and not on `anonymous`; marking a role ends the sessions of its members who have no authenticator; errors: `name`, `label`, `is_admin`, `two_step_required`) |
| `Admin/Plugins/Index` | `GET /admin/plugins` | `{ plugins: PluginRow[], modified?: string[], allow_unsigned: boolean, max_upload_bytes: number, publisher_keys: PublisherKey[], ledger_authenticated: boolean, ledger_adoption_pending: boolean, ledger_problem: string \| null }` (`plugins`: a line each, those that need something first; `modified`: deferred, the ids whose files are not what was installed; `ledger_authenticated` false: no `plugins.ledger_key` vouches for the publisher ledger — the page warns; `ledger_adoption_pending` true: a key is set but the ledger has entries beyond the exported head, so it was not adopted and plugins are held until an operator runs `corlith plugin ledger-adopt` — the page warns) | `POST /admin/plugins` (multipart, field `package`); `POST /admin/plugins/{id}/enable { capabilities: string[], consent_sha256, password }` (the consent digest — package and signer — the dialog showed: a different one is refused on `plugin`; `password` is the acting user's current password — step-up, refused on `password` when missing, wrong or throttled; a non-administrator may grant only capabilities whose permissions it holds — `entity:read:<type>` ↔ both view permissions of the type, `entity:write:<type>` ↔ create, edit-any and delete-any of every subtype of the type, `log` and `kv` ↔ none, anything else administrators only — refused on `capabilities`); `POST /admin/plugins/{id}/approve { version, capabilities: string[], consent_sha256, password, acknowledge_removed: string[] }` (the staged update's digest; the same step-up and capability rule; `acknowledge_removed` must equal, as a set, the candidate's `removed_restrictions` — the restrictions approving it removes from the running version — else a validation error on `acknowledge_removed` naming them; the audit record `plugin.approve` lists them; `enable` takes the same `acknowledge_removed` against `PluginInfo.removed_restrictions`, and the consent dialogs list them first, "This change removes these restrictions: …", with a checkbox each); `POST /admin/plugins/{id}/reject` (discard the staged update); `PUT /admin/plugins/{id}/settings { settings, password? }` (for a plugin whose `removal` list is not empty the settings can lift its restrictions: full administrator authority, 403 otherwise, and `password` — the acting administrator's current password, refused on `password` when missing, wrong or throttled); `POST /admin/plugins/{id}/disable { confirm_restrictions: string[], confirm_version?, confirm_consent_sha256?, password? }` and `DELETE /admin/plugins/{id} { … }` (for a security-critical plugin — one whose `removal` list is not empty — removing its restrictions needs full administrator authority, 403 for anyone else, and `password`, the acting administrator's current password, refused on `password` when missing, wrong or throttled; the client disables the buttons for a non-administrator; for a security-critical plugin `confirm_restrictions` must equal its `removal` list as a set — the client ticks each item — and the confirmation is bound to `removal_version` and `removal_consent_sha256` as shown (`confirm_version`, `confirm_consent_sha256`): a missing or wrong restriction list is a validation error on `confirm_restrictions` naming the items, also for a missing body, a missing version one on `confirm_version`, and a confirmation for another version or other contents than the installed ones — for example after an upgrade — is refused on `plugin`; for any other plugin `[]` or no body); `POST /admin/plugins/keys/revoke { key, reason, password }` (administrators only, 403 otherwise, and the client offers it only when `auth.is_admin`; `password` is the acting administrator's current password; errors: `key` — not 64 hex digits, `reason` — empty, `password` — missing, wrong or throttled; on success a flash and a redirect to `/admin/plugins`. Permanent: nothing the key signed installs or runs, every plugin it signed stops, and security-critical ones are held — still denying — until disabled or uninstalled); `POST /admin/plugins/{id}/recover { version, contents_sha256, accept_removed: string[], reason, password }` (administrators only, 403 otherwise, and the client offers it only when `auth.is_admin` and `recoverable` is not empty, on a held plugin: run an earlier installed version despite its revoked signer; `contents_sha256` is the version's recorded digest and `accept_removed` equals its `removes` as a set, else refused on `plugin`; errors: `version` — not installed, `reason` — empty, `password` — missing, wrong or throttled; through the authority gate, audited as `plugin.recover` with the manager's record); `POST /admin/plugins/{id}/activate { version }`; `POST /admin/plugins/{id}/rollback` (the version list shows what switching removes in `versions[].removes`, behind a confirmation). A refused change (enabled dependents, unmet dependencies, no previous version, nothing staged) is a validation error on `plugin` (`version` for an unknown or malformed version). An upload or version switch that needs review is staged beside the running version (which keeps running), flashed as a warning; after a switch the client opens the update's consent dialog. A staged update that only waits for the site's minimum release age (`plugins.release_age`) carries `soak_until` ("Waiting to soak until …"; the server activates it once it has soaked, audited as `plugin.promote_soaked`, and an administrator may approve it earlier); one that is a version the system rolled back after it failed its probation carries `rolled_back` ("Rolled back automatically: …"; audited as `plugin.probation_failed`) |
| `Admin/Plugins/Site` | `GET /admin/plugins/site` | `{ closed: ClosedPart[], held: { plugin, reason }[], links, link: string \| null }` (`frontend/src/types/contract.ts`): what plugins close, and their short links; `link` is a new private link, only in the answer that made it | `POST /admin/plugins/site/links { plugin, rule, days }` (renders the page with `link`, `no-store`), `DELETE /admin/plugins/site/links { plugin, rule }` (ends every link of the rule) |
| `Admin/Plugins/Show` | `GET /admin/plugins/{id}` (`?review` opens the question before enabling, or that of the waiting update) | `{ plugin: PluginInfo, connections?: PluginConnection[], text_formats?: TextFormatChoice[], chosen_format?: string \| null }` (`chosen_format`: only of a plugin that writes content) | The actions above; after them the plugin's page is shown, after uninstalling the list. A theme has no page here (404) |
| `Admin/Plugins/Browse` | `GET /admin/browse-plugins?q=&category=&sort=&show=&offset=` | `BrowseProps`: see [Browsing for plugins](#browsing-for-plugins) |
| `Admin/Plugins/BrowsePlugin` | `GET /admin/browse-plugins/{id}` | `BrowsePluginProps`: see [Browsing for plugins](#browsing-for-plugins) |
| `Admin/Plugins/Page` | `GET /plugins/{id}/{*path}` | `{ plugin: { id: string; name: string }, document: UiDocument }` (shown marked as third-party content; a document whose form has a non-hidden field named or labelled like a secret — password, token, PIN, card number, … — is refused by the server and not rendered by the client) | forms inside the document post to plugin routes; a plugin rejecting the input (its `invalid` error) sends the visitor back with the message in `errors.form`, a plugin `not_found` is a 404, any other plugin failure the `Error` page (500) |
| `Admin/Config/Index` | `GET /admin/config` (also the answer to the import preview) | `{ site_settings: { name: string; front_page_subtype: string; slogan?: string; visitor_account_links: boolean; icon?: string; home_page: string }, images: { id: string; filename: string }[], home_item: string \| null, home_listings: { name, label }[], time_zone: { chosen: string \| null } \| null, export_available: boolean, import_preview: ImportPreview \| null, max_archive_bytes: number }` | `PUT /admin/config { name, slogan, front_page_subtype, visitor_account_links, home_page, icon: string \| null }` (error `home_page`: a new choice must be a published content item or a listing that can be a home page; `icon`: a public image of the media library; error `icon`); `GET /admin/config/export` (a `.tar.gz` download of `<name>.yml` files, not an Inertia page); `POST /admin/config/import/preview` (multipart `archive`; renders this page with `import_preview`, nothing changes); `POST /admin/config/import` (multipart `archive`, `digest` from the preview, `password` = the acting user's current password; applies all or nothing; errors: `archive`, `password`). Namespaces: an archive holds `system.site` (needs `config.administer`), `subtype.*`, `presentation.*` and `entry_form.*` (`structure.administer`; a presentation or entry form that does not fit the subtype it names — from the archive or stored — is an `archive` error), `plugin.<id>.<key>` (`plugin.administer`; the plugin must be installed), `listing.*` (`listings.administer`; a listing that does not fit the subtypes it covers or whose page path is taken is an `archive` error) and `text.format.*` (`text.administer`; a format that would keep more needs full authority, else 403); a document of a namespace the user does not administer refuses the import with 403, an unknown or site-local document (`system.module.*`) is an `archive` error; the export contains only what the user administers; a secret setting is exported and shown as `[secret: kept as stored]`, and sending that back keeps the stored value |
| `Admin/Audit/Index` | `GET /admin/audit?action=&source=&q=&offset=` (restricted `audit.view`) | `{ entries: Paginated<{ id: string; seq: number \| null; at: string; source: string; actor_kind: string; actor_id: string \| null; actor_name: string; action: string; target_kind: string; target: string; summary: unknown; redacted: boolean; ip: string \| null; session: string \| null }>, filters: { action: string; source: string; q: string }, actions: string[], sources: string[], chain: { intact: boolean; problem: string \| null; records: number; unchained: number; head_seq: number \| null; head_hash: string \| null } }` — every authority change (accounts, credentials, roles, grants, configuration imports, plugin trust and consent, content structure, text formats), newest first, with where it came from (`ip`, and `session`: a digest, never the id) and the verification of the hash chain (`chain`); `action` filters by family (`user.`, `role.`, `config.`, `plugin.`, `subtype.`, `job.`, `cache.`, `mail.`, `text.`, `paths.`, `redirect.`, `menu.`, `media.`, `display.`, `listing.`, `agent.`, `approval.`, `audit.`), `source` is one of `admin`, `cli`, `import`, `system`, `self-service`, `plugin`, `api`, `agent`, `unattended`, `q` searches the actor's name and the target; what of each record a reader may read is decided by its action's class in the kernel's table of audit actions (`governance::actions`): a `paths.` or `redirect.` record for a reader who holds neither `paths.administer` nor `redirects.administer`, a `menu.` record for one who also lacks `menus.administer`, and a record of an action the table does not know for one without `paths.administer`, is listed with `redacted: true`, `target: ""` and `summary: null` (its paths may name hidden titles), and `q` never matches such a record's target for that reader; every other record has `redacted: false` | — |
| `Admin/Audit/Show` | `GET /admin/audit/{id}` (restricted `audit.view`) | `{ record: AuditEntry, undo: { possible: boolean; ready: boolean; problem: string \| null; now: unknown; then: unknown; translations: string[]; left: string[] } }` — one record, as `Admin/Audit/Index` gives it, and what undoing it would change; `possible`: this kind of change can be undone from its record; `ready`: nothing is in the way; `problem`: why it cannot be undone, or what is in the way; `now`, `then`: what is there and what would be (`null`: nothing); `translations`: the languages whose translations come back with what was deleted; `left`: what does not, and why | `POST /admin/audit/{id}/undo` (step-up, and the permission of the change itself; audited as that change and as `audit.undo`; back to this page, with an error message when something is in the way) |
| `Admin/Jobs/Index` | `GET /admin/jobs?state=&queue=&type=&offset=` (restricted `jobs.administer`) | `{ counts: { queue: string; state: JobState; count: number }[], queues: string[], pauses: { queue: string; paused_at: string \| null; waits: string[] }[], states: JobState[], jobs: Paginated<JobRow>, filters: { state: string; queue: string; type: string }, schedules: ScheduleRow[], metrics: { succeeded: number; retried: number; dead: number; recovered: number; schedules_fired: number } }` where `JobState` is `"pending" \| "running" \| "succeeded" \| "dead" \| "cancelled"`, `JobRow` is `{ id: string; queue: string; job_type: string; state: JobState; priority: number; attempts: number; max_attempts: number; run_at: string; created_at: string; updated_at: string; started_at: string \| null; finished_at: string \| null; lease_expires_at: string \| null; locked_by: string \| null; producer: string; last_error: string \| null; cancel_requested: boolean; summary: unknown; sensitive: boolean; payload_erased: boolean; payload_bytes: number }` and `ScheduleRow` is `{ name: string; spec: string; next_at: string \| null; last_fired_at: string \| null; registered: boolean; package: string \| null }` (`package`: the plugin whose schedule it is, `registered` while the plugin runs and may have jobs; `null`: the site's own) — the background job queue. `pauses`: every queue, since when it is paused, and the types of job that wait in it while it is (none: it cannot be paused). A job is shown only through its own redacted `summary` and its redacted, bounded `last_error`: the payload is never sent. `state` ignores unknown values, `queue` and `type` are exact matches, `metrics` count this server process since it started | `POST /admin/jobs/{id}/retry` (a dead or cancelled job runs again from its first attempt; 409 for any other state and for a job whose payload was erased); `POST /admin/jobs/{id}/cancel` (a pending job is cancelled at once, a running one is asked to stop; the flash says which); `POST /admin/jobs/purge { state: "succeeded" \| "dead" \| "cancelled", older_than_hours: number, queue?: string }` (deletes finished jobs; other states and unknown values are validation errors on `state`). `POST /admin/jobs/queues/{queue}/pause` and `…/resume` (step-up; audited once, `job.queue.pause` and `job.queue.resume`, and not when nothing changed; a validation error on `queue` for one that cannot be paused). Every other action is audited (`job.retry`, `job.cancel`, `job.purge`), twice: a record with `summary.phase` `attempted` before it runs (the permission is checked then) and one with `completed` or `failed` after and answers with a redirect back to the page and a flash |
| `Admin/Jobs/Show` | `GET /admin/jobs/{id}` (restricted `jobs.administer`; 404 for a job that is gone) | `{ job: JobRow, attempts: { attempt: number; outcome: "failed" \| "timed_out" \| "panicked" \| "lost"; error: string; worker: string \| null; started_at: string; ended_at: string }[], queue_paused: boolean, can_retry: boolean, can_cancel: boolean }` (`attempts`: those that failed, oldest first, at most the newest 200; `error` is redacted and bounded, and names no mail address) — one job, never its payload | the list's retry and cancel, which answer with the list |
| `Admin/Mail/Index` | `GET /admin/mail?offset=` (restricted `mail.administer`) | `{ transport: { kind: "smtp" \| "log" \| "custom"; configured: boolean; host: string \| null; port: number \| null; tls: "start_tls" \| "implicit" \| "none" \| null; from: string }, accounts: { registration: boolean; password_reset: boolean }, queue: { queue: string; pending: number; running: number; dead: number }, senders: { address: string; added_at: string; confirmed_at: string \| null }[], suppressions: { address: string; reason: "bounce" \| "complaint" \| "manual"; created_at: string }[], paging: { offset: number; page_size: number; more: boolean } }` — how mail is sent (never a credential: `configured` false means the log transport, which only logs, and sign-up and password reset are off), the mail queue's counts (the page links to `/admin/jobs?queue=mail&state=dead`) and the suppression list, newest first | `POST /admin/mail/suppress { email }` and `POST /admin/mail/unsuppress { email }` (an invalid address is `errors.email`; suppressed addresses are skipped by delivery; audited as `mail.suppress` and `mail.unsuppress`, twice each: `attempted`, then `completed` or `failed`); `POST /admin/mail/senders { sender }` (sends the link that confirms the address; `errors.sender`) and `POST /admin/mail/senders/remove { sender }` (`mail.sender.add`, `mail.sender.remove`; the link's page `/plugins/-/sender/{token}` records `mail.sender.confirm`) |
| `Admin/People/PersonalData` | `GET /admin/people/personal-data` (restricted `user.administer`; also the answer to the search and to an erasure that is not complete) | `{ email: string, found: PersonalData \| null, erased: PersonalErased \| null }`. `PersonalData`: `records`, `messages`, `jobs`, `files`, `grants`, `submissions` and `values`, each with its `plugin`; `addresses: { address, expires_at }[]`, which wait to be confirmed; `no_mail: { reason, since } \| null` (the address gets no mail; an erasure keeps that); `unreached: { plugin: string; why: "cannot_say" \| "not_running" \| "failed" \| "unfinished" \| "more_left" \| "values_name_them" \| "mail_names_them" \| "records_name_them"; collection: string \| null }[]`, where there may be more. `PersonalErased`: how many of each went, `running` (messages and jobs that ran just then), `no_mail_kept`, `left: { plugin, text }[]` (what plugins had to leave, in their own words: plain text) and `unreached` (`found` is `null` before a search; the browser keeps it as a file) | `POST /admin/people/personal-data/export { email }` (renders this page with `found`, `no-store`) and `POST /admin/people/personal-data/erase { email }` (deletes it for good; 303 back with a flash that counts what went, or this page with `erased` if anything is left or uncertain). Both need a stepped-up session, an invalid address is `errors.email`, and both are audited (`personal.export`, `personal.erase`) without the address |
| `Admin/Caches/Index` | `GET /admin/caches` (restricted `cache.administer`) | `{ cache: { backend: "none" \| "memory" \| "database" \| "chain"; pages_enabled: boolean; page_ttl_secs: number; page_http_max_age_secs: number; pending_invalidations: number \| null }, pages: { hits: number; misses: number; bypassed: number } }` — how the cache is set up and what this server process has done with public pages; `pending_invalidations` counts invalidations that failed and are retried (while any is pending nothing is served from the cache; `null`: everything is waiting for one) | `POST /admin/caches/clear` (clears every cache on every server; audited as `cache.clear`) |
| `Admin/Media/Index` | `GET /admin/media?offset=` (`admin.access` plus `media.upload` or `media.administer`; both restricted and never held by `anonymous` or `authenticated`) | `{ files: Paginated<FileView & { owner: string \| null; usage: number }>, upload: UploadRules, all_files: boolean, suggested_renditions: string \| null, films: FilmService[] \| null }` (`films`: the outside services whose films may play on the site's pages, `null` without `media.administer`) — newest first; every file with `media.administer` (`all_files`), otherwise the user's own; `usage`: how many live uses it has — rows that refuse its deletion through the library (fields, names introduced by someone who may attach it, configuration, key/value entries, redirects); earlier revisions, cited names and working copies are not counted. See "Files and media" | `POST /admin/media` (the upload, below); `DELETE /admin/media/{id}` (as on `Admin/Media/Show`); `PUT /admin/media/films { services: string[] }` (`media.administer`: these services and no others; audited as `media.films.update`) |
| `Admin/Media/Show` | `GET /admin/media/{id}` (one's own file with `media.upload`, any with `media.administer`; anything else 404) | `{ file: FileView, owner: string \| null, status: "temporary" \| "permanent", sha256: string, usage: { kind: "field" \| "text" \| "revision" \| "working_copy" \| "configuration" \| "key_value" \| "redirect" \| "hidden"; live: boolean; entity: { id: string; title: string; entity_type: string } \| null; field: string \| null; name: string \| null }[], usage_more: number, can_delete: boolean, can_purge: boolean, cache_minutes: number, same_content: { id: string; filename: string; owner: string \| null }[] }` — `usage` lists every place that names the file, each only as the user may see it (thirty-second review Y9: an item only when they may view it, a field only when they may see it, a revision or a pending version only when they may see unpublished versions, a working copy only to whom may view its item or wrote it, a configuration document's or redirect's name only with `media.administer`; anything else `hidden`), `field` the field's label, `live` whether it refuses deletion; places that use it live come first, an item's revisions are one place, and at most 100 are listed (`usage_more`: how many more; thirty-third review Z8); the delete dialog says how many places the user may not see name the file (they are left without it; the places past the listed ones are counted among them: thirty-fourth review AA9); `can_delete`: nothing uses the file live; `can_purge`: the user holds `media.purge`; `cache_minutes`: `media.serve.public_max_age` in minutes, rounded up (how long copies cached elsewhere may outlive a deletion or erasure); `same_content`: to `media.purge` holders only, other files with identical content they may manage (at most 20), each erased from its own page | `DELETE /admin/media/{id}`: only while nothing uses it live (else 303 back here with an error flash), audited `media.delete` (`attempted`, then `completed` or `failed`; `completed` carries what named the file as it was deleted, read in the deleting transaction); 303 to `/admin/media` with a flash. `POST /admin/media/{id}/purge` (`media.purge`, a stepped-up session: otherwise 303 back with the `step_up` error the step-up dialog answers): erases the file whatever names it (the permission is checked before the step-up), audited `media.purge` (`attempted`, `completed` with `"erasure": "requested"`, then `erased`, by the removal job, once storage confirms every stored object gone and the last pass over their keys two hours later is done: thirty-fifth review AB3); 303 to `/admin/media` with a flash: "Erased …" when every stored copy is gone (saying the last pass follows), "Erasure of … requested" while the removal job still retries some, either way saying copies cached elsewhere may be shown for up to `cache_minutes` more |
| `Admin/TextFormats/Index` | `GET /admin/text-formats` (restricted `text.administer`) | `{ formats: { name: string; label: string; version: number; restricted: boolean; trusted_only: boolean; filters: TextFilterConfig[]; elements: number; roles: string[] }[] }` — every format; `restricted`: its permission is restricted (it keeps more than basic HTML); `roles`: the roles that may use it (administrator roles included) | — |
| `Admin/TextFormats/Form` | `GET /admin/text-formats/{name}` (restricted `text.administer`; 404 for an unknown format) | `{ format: TextFormatConfig, restricted: boolean, permission: { id: string; title: string; declared_title: string }, roles: { name: string; label: string; is_admin: boolean; granted: boolean; unavailable: string \| null }[], universe: { elements: { name: string; attributes: string[] }[]; global_attributes: string[]; url_schemes: string[]; filters: string[]; image_hosts: string[]; max_image_dimension: number; limits_ceiling: TextLimits }, can_loosen: boolean, confirm_restricted_roles: string[] }` — `format` is the stored `text.format.<name>` document (`corlith_text::TextFormat`: `name`, `label`, `version`, `filters`, `policy` with `elements`, `global_attributes`, `url_schemes`, `classes`, `links`, `heading_ids`, `id_prefix`, `images: { hosts, max_dimension }`, `limits`, `trusted_only`); `universe` is everything a format may keep (`image_hosts` is `text.image_hosts`); `can_loosen`: the user may make it keep more (administrators); `permission`: the format's `text.format.<name>.use`, named as on the permissions page (key, title, declared title) | `PUT /admin/text-formats/{name} { label, filters, policy, limits, trusted_only }` (the version moves on; through the authority gate, audited `text.format.update` with what it widened; a change that widens needs an administrator, else 403; anything outside the universe or invalid is an error on `format`; a flash names what it widened); `PUT /admin/text-formats/{name}/roles { roles: string[], confirm_restricted? }` (the roles whose grant of `text.format.<name>.use` changes, through the same writer and rules as `PUT /admin/people/permissions`: errors `grants.<role>`, `grants`, `confirm_restricted`) |
| `Admin/Paths/Aliases` | `GET /admin/paths?q=&offset=` (`paths.administer`) | `{ aliases: Paginated<AliasRow>, filters: { q: string }, subtypes: { entity_type: "content" \| "term"; name: string; label: string; has_pattern: boolean }[], regenerate: RegenerateStatus \| null, collisions: CollisionRow[], can_redirect: boolean }` (`collisions`: addresses naming more than one item; `can_redirect`: the user holds `redirects.administer`; see "Paths, menus and page metadata"; `subtypes`: content types, then term sets) | `PUT /admin/paths/{id} { path }` (a manual alias; errors `path`); `DELETE /admin/paths/{id}` (its path then redirects to the item); `POST /admin/paths/regenerate { entity_type, subtype }` (both empty: every content type and term set; `subtype` alone: a content type; errors `subtype`; a background job, its progress in `regenerate`) |
| `Admin/Paths/Patterns` | `GET /admin/paths/patterns` (`paths.administer`) | `{ subtypes: { entity_type: "content" \| "term"; name: string; label: string; alias: string; title: string; description: string }[], tokens: { name: string; description: string }[] }` (content types, then term sets) | `PUT /admin/paths/patterns/{entity_type}/{subtype} { alias, title, description }` (unknown tokens and unbalanced braces are errors on the field; audited `paths.pattern.update`) |
| `Admin/Paths/Plugins` | `GET /admin/paths/plugins` (`paths.administer`) | `{ plugins: { id: string; name: string; pages: { route: string; own: string; proposed: string; address: string; in_use: boolean }[] }[] }` — the public pages of running plugins and where they answer | `PUT /admin/paths/plugins/{id} { addresses: Record<route, string> }` (empty: at the plugin's own address only; errors `addresses.<route>`) |
| `Admin/Paths/Settings` | `GET /admin/paths/settings` (`paths.administer`) | `{ settings: { transliterate: boolean; case: "redirect" \| "not_found"; sitemap: boolean; robots: string; redirects_per_item: number }, default_robots: string, sitemap_url: string, robots_url: string }` | `PUT /admin/paths/settings { transliterate, case, sitemap, robots, redirects_per_item }` (errors `robots`, `redirects_per_item` (1–1000; how many automatic redirects each item keeps, default 10); audited `paths.settings.update`) |
| `Admin/Redirects/Index` | `GET /admin/redirects?q=&offset=` (`redirects.administer`) | `{ redirects: Paginated<RedirectRow>, filters: { q: string }, statuses: number[], can_external: boolean }` (`can_external`: the user holds the restricted `redirects.external`) | `POST /admin/redirects { source, target, status }`, `PUT /admin/redirects/{id} { source, target, status }` (errors `source`, `target`, `status`; an external target needs `redirects.external`, else 403); `DELETE /admin/redirects/{id}`; `POST /admin/redirects/prune { unused_days }` (deletes automatic redirects unused for that many days, 1–3650; errors `unused_days`). Audited `redirect.create`, `redirect.update`, `redirect.delete`, `redirect.prune` |
| `Admin/Menus/Index` | `GET /admin/menus` (`menus.administer`) | `{ menus: { name: string; label: string; links: number; built_in: boolean }[] }` | `POST /admin/menus { name, label }` (errors `name`, `label`; 302 to the new menu's form); `DELETE /admin/menus/{name}` (`main` and `footer` cannot be deleted: 409). Audited `menu.create`, `menu.delete` |
| `Admin/Menus/Form` | `GET /admin/menus/{name}` (`menus.administer`; 404 for an unknown menu) | `{ menu_definition: { name: string; label: string; links: MenuLinkInput[] }, limits: { max_depth: number; max_links: number }, items: Record<string, { entity_type: "content" \| "term"; title: string; path: string; published: boolean }> }` (`items`: the content items and terms the menu links to that the editor may view, for their labels: by id, or by `content/key:<type>/<key>` and `term/key:<term set>/<key>` where a link names a key; a link's `id` may be either form) | `PUT /admin/menus/{name} { label, links: MenuLinkInput[] }` (the whole tree; a new item or term link must point at one the editor may view, of that kind; errors `label`, `links`, `links.<link id>`; audited `menu.update`) |
| `Admin/Assistant` | `GET /admin/assistant` | `{ configured: boolean, draft: PluginDraft \| null }` | `POST /admin/assistant/stream { instructions, plugin_id }` (streamed, see below); `POST /admin/assistant` (same input, no progress, answers with this page) |
| `Site/Home` | `GET /?offset=` (the list; `system.site`'s `home_page` can put one item or a listing here instead, see "The home page"; an offset is moved to the start of the page it falls in and is at most the last page: `?offset=1000000` is the last page, never an empty one) | `{ items: Paginated<Entity>, displays: Record<string, RenderTree>, markup: Record<string, SafeHtml>, media: Record<string, FileView>, urls: Record<string, string> }` (see "Caching of public pages"; `displays`: item id → its render tree in the `summary` presentation; `markup`, `media`, `urls`: see "Presentations, entry forms and render trees"; each item's `fields` hold only the fields the visitor may see that its tree shows, reference values only for the items the tree shows) | — |
| `Site/Entity` | `GET /content/{id}` (`content` items only; another type is 404) | `{ subtype: Subtype, entity: Entity, display: RenderTree, byline?: boolean, markup: Record<string, SafeHtml>, media: Record<string, FileView>, urls: Record<string, string> }` (`display`: the item in its `full` presentation, which the page shows; `entity.fields` holds the source of the fields the visitor may see that the tree shows (a field hidden in the presentation is in no prop), which the frontend never renders as markup; `media`: the files of those fields, see "Files and media") | — |
| `Site/Entity` | `GET /shared-preview/item?token=` (a link somebody made on `Admin/Content/ShareLinks`) | the props above, of the item's latest saved version as a visitor who is not signed in would have it, without the fields the link's maker may not see, and `shared_preview: { until: string }`: the page says that it is a preview and until when. Private files are at `/shared-preview/item/files/{file}?token=`. Sent `no-store`, `Referrer-Policy: no-referrer`, `X-Robots-Tag: noindex, nofollow`, without a cookie. 404, the same for each, for an unknown, ended or withdrawn link; 429 after 30 of those a minute from one client (a link that shows its item is not counted) | none |
| `Site/Term` | `GET /term/{id}?offset=` or the term's alias (a term the visitor may view; anything else 404; `/term/{id}` of a term with an alias answers 301 to the alias, the offset kept; offsets as on `Site/Home`, 20 items a page) | `{ term_set: Subtype, term: Entity, display: RenderTree, children: TermNode[], items: Paginated<Entity>, displays: Record<string, RenderTree>, markup, media, urls, layout }` — the term in `full`, the terms directly below it the visitor may view, and the published content items that reference it through a term reference field, restricted in the query to what the visitor may view (`items.total` counts only those) and each in `summary`. Cached for visitors who are not signed in like the other public pages | — |
| `Site/Listing` | a listing's page path, `<path>/<value>` with its address parameter (re-dispatched to `GET /listing/{name}[/{value}]`; visiting that internal address answers 301 to the path), `?<filter key>=…&sort=<key>&page=<n>` (while access hooks decide: `&after=<continuation>` instead of `page`) | `{ listing: ListingDescription, parameter: { kind: "term"; id; title } \| { kind: "author"; id } \| null, chosen: { filters: Record<string, string>; sort: string \| null }, results: { items: Entity[]; total: number \| null; page: number; page_size: number; pages: number \| null; more: boolean; next: string \| null; groups: ListingGroups \| null }, displays: Record<string, RenderTree>, markup, media, urls, layout }` — see "Listings" below | — |
| `Admin/Listings/Index` | `GET /admin/listings` (`admin.access` and the restricted `listings.administer`) | `{ listings: { name; label; entity_type; subtypes: string[]; path: string \| null; feed: "none" \| "atom" \| "rss"; api: boolean }[], max_listings: number }` | `DELETE /admin/listings/{name}` (audited `listing.delete`; placements naming it then leave its piece out) |
| `Admin/Listings/Form` | `GET /admin/listings/new`, `GET /admin/listings/{name}` (`listings.administer`) | `{ listing: Listing \| null, options: ListingOptions }` — see "Listings" below | `POST /admin/listings` (a new `Listing`; 302 to its form) or `PUT /admin/listings/{name}` (the whole `Listing`; its `name` cannot change); errors keyed by the path within the listing (`label`, `subtypes`, `criteria.items.0.items.1.value`, `sort`, `page_size`, `visitor_filters.<key>[.op\|.field\|.label\|.choices]`, `visitor_sorts.<key>[.sort]`, `parameter[.field]`, `show.fields`, `show.presentation`, `page.path`, `page.title`, `page.feed`, `name`); audited `listing.update`. `POST /admin/listings/preview` (plain `fetch`, JSON body: a `Listing`, `X-XSRF-TOKEN`) answers `{ problems: Record<string, string>, unavailable: string \| null, results: { items: { id; title; subtype; published; language; created_at; href: string \| null }[]; total: number \| null; more: boolean; checked: boolean; partial: boolean; groups: ListingGroups \| null } \| null, groups: ListingDescription["groups"] }` — the first page as the requesting account sees it |
| `Admin/Stages/Index` | `GET /admin/stages` (`admin.access` and `stages.administer`) | `{ sets: StageSet[], max_sets: number }` — see "Review stages" below | `DELETE /admin/stages/{name}` (refused with errors on `stages` / `subtypes` while items are in its stages or have a pending version; the Index page lists them) |
| `Admin/Stages/Form` | `GET /admin/stages/new`, `GET /admin/stages/{name}` (`stages.administer`) | `{ set: StageSet \| null, content_types: { name; label; set: string \| null }[], limits: { max_stages; max_moves; max_label } }` (`content_types[].set`: the set covering that content type now; one covered by another set is shown disabled) | `POST /admin/stages` (a new `StageSet`; 302 to its form) or `PUT /admin/stages/{name}` (the whole `StageSet`; its `name` cannot change); errors keyed by the path within the set (`name`, `label`, `description`, `stages`, `stages.1.name`, `start`, `moves`, `moves.0.from`, `moves.0.to`, `subtypes`, `scheduled_publish`, `scheduled_unpublish`) |
| `Admin/Stages/Queue` | `GET /admin/review` (`admin.access`; menu "Awaiting review" under Content) | `{ items: { id; subtype; title; language; translation_of: string \| null; set; stage: StageView; pending: boolean; updated_at; moves: MoveView[]; edit_url }[] }` — the items with a move the user may make (at most 200); read-only, each linking to its edit form | — |
| `Site/Search` | `GET /search?q=&page=` (also under a language's prefix) | `{ layout: Layout, search: { query: string; action: string; throttled: number \| null }, found: { items: SearchResult[]; terms: string[]; total: number; page: number; page_size: number; pages: number; more: boolean } }` — see "Search" | — (the form is a `GET` of `search.action`) |
| `Admin/Search/Index` | `GET /admin/search` (`admin.access` and the restricted `search.administer`) | `{ settings: SearchSettings, options: SearchOptions, status: SearchStatus }` — see "Search" | `PUT /admin/search` with a `SearchSettings` (errors keyed `page_size`, `fields.<type>.<subtype>`, `excluded.<n>`; saving queues a rebuild; audited `search.settings.update`); `POST /admin/search/rebuild` (audited `search.rebuild`); `GET /admin/search/status` answers the `SearchStatus` as JSON |
| `Admin/Events/Index` | `GET /admin/events?severity=&source=&since=&q=&offset=` (`admin.access` and the restricted `events.view`) | `{ events: Paginated<StoredEvent>, filters: { severity: string; source: string; since: string; q: string }, severities: string[], sources: string[], ranges: string[], audit_url: string }` — see "Operational events" | — |
| `Admin/Events/Show` | `GET /admin/events/{id}` (`events.view`; 404 for an unknown id) | `{ event: StoredEvent, audit_url: string }` | — |
| `Admin/Imports/Index` | `GET /admin/imports` (`admin.access` and the restricted `import.administer`) | `{ runs: ImportRun[] }` (the newest 100) — see "Imports" | — |
| `Admin/Imports/Show` | `GET /admin/imports/{id}?level=&after=` (`import.administer`; 404 for an unknown id) | `{ run: ImportRun, messages: ImportMessage[], filters: { level: string }, levels: string[], first: boolean, next: string \| null }` | `POST /admin/imports/{id}/rollback` (step-up: `errors.step_up`; a conflict while an import over the same site works) → the run |
| `Admin/Content/Show` | `GET /admin/content/{type}/{id}?presentation=` (view access) | `{ entity: EntitySummary, subtype: Subtype, presentation: string, presentations: { name: string }[], display: RenderTree, markup, urls, media, editable: boolean }` — the item as the presentation (default `full`) shows it to the user, with their field access | — |
| `Admin/Display/Index` | `GET /admin/structure/{type}/{subtype}/display` (`structure.administer`) | `{ subtype: Subtype, presentations: { name: string; customised: boolean }[], entry_forms: { name: string; customised: boolean }[], max_documents: number }` (`full`, `summary` and `default` always listed first) | `DELETE` of a presentation or entry form (below) |
| `Admin/Display/Presentation` | `GET /admin/structure/{type}/{subtype}/presentations/{name}` (`structure.administer`; an unknown custom name is 404) | `{ subtype: Subtype, document: { name, label, components: PresentationComponent[], hidden: string[], sections: DisplaySection[], byline: boolean }, customised: boolean, built_in: boolean, presenters: Record<string, { name: string; label: string; settings: DisplaySetting[] \| null }[]>, image_renditions: string[] }` — every field placed: the stored components, then fields added since with their defaults; `presenters`: per field, those that can show it, each with what it says about its settings (`name`, `label`, `help`, and `kind` with its bounds, choices and default; `null` when it says nothing: the page then offers them as JSON) | `PUT …/presentations/{name} { label, components, hidden, sections }` (creates a custom one under a new name; unknown keys are refused; errors keyed `label`, `components.<field>[.presenter\|.settings\|.section]`, `hidden.<field>`, `sections.<name>.label`, `name`; through the authority gate, audited `display.presentation.update`); `DELETE …/presentations/{name}` (a built-in one back to its default, a custom one deleted; audited `display.presentation.reset`) |
| `Admin/Display/EntryForm` | `GET /admin/structure/{type}/{subtype}/entry-forms/{name}` (`structure.administer`) | `{ subtype: Subtype, document: { name, label, components: EntryFormComponentDefinition[], hidden: string[], sections: DisplaySection[] }, customised: boolean, built_in: boolean, inputs: Record<string, { name: string; label: string; control: InputControl; settings: DisplaySetting[] \| null }[]>, image_renditions: string[] }` | `PUT …/entry-forms/{name} { label, components, hidden, sections }` (as presentations; also `hidden.<field>` "is required and cannot be hidden from a form"; audited `display.entry_form.update`); `DELETE …/entry-forms/{name}` (`display.entry_form.reset`) |
| `Admin/Terms/Index` | `GET /admin/terms` (`admin.access`) | `{ term_sets: { name: string; label: string; description: string; hierarchical: boolean; can_create: boolean }[], can_administer: boolean }` | `POST /admin/terms { name, label, description }` (`structure.administer`: a `term` subtype with the `parent` and `position` fields, through the gate like every subtype; errors `name`, `label`; 302 to the set's tree) |
| `Admin/Terms/Tree` | `GET /admin/terms/{set}` (`admin.access`) | `{ term_set: Subtype, tree: TermNode[], hierarchical: boolean, max_depth: number, can_create: boolean, can_edit: boolean }` — the terms the user may view, siblings by position then title (a term whose parent is not visible, or whose ancestry loops, is at the top level) | `PUT /admin/terms/{set} { tree: { id, parent, position }[] }` (the whole arrangement, checked first: terms of this set, no cycle, at most `max_depth` levels; then each moved term is saved with the user's own edit access, a revision each; errors on `tree`) |
| `Admin/Themes/Index` | `GET /admin/themes` (`admin.access` and the restricted `themes.administer`) | `{ themes: ThemeRow[], site_theme: string \| null, previewing: string \| null, can_manage_packages: boolean, allow_unsigned: boolean, max_upload_bytes: number }` — every installed theme package (`ThemeRow`: `{ package: PluginInfo, used, previewing, usable, problems: string[], zones, arrangements, stylesheets, fonts, options }`: `usable` when it runs and compiles, `problems` why not); `can_manage_packages`: the user holds `plugin.administer` (install, enable, approve, switch versions, uninstall) | the package lifecycle goes through the plugin endpoints (`POST /admin/plugins` with a theme package, `…/{id}/enable`, `approve`, `reject`, `activate`, `rollback`, `disable`, `DELETE`), which return to `/admin/themes` for a theme; `PUT /admin/themes/site { theme: string \| null }` (the site's theme, `null`: the built-in look; only a running theme that compiles, else an error on `theme`; audited `theme.activate`); `POST /admin/themes/{id}/preview` (this session only; 302 to `/`); `DELETE /admin/themes/preview` |
| `Admin/Themes/Settings` | `GET /admin/themes/{id}/settings` (`themes.administer`; 404 unless the theme is running) | `{ package: { id, version }, tokens: { name, kind: "colour" \| "font", default, value }[], fonts: string[], options: { name, title, description, kind: "choice" \| "boolean", choices, default, value }[], pairs: { foreground, background, ratio }[], minimum_contrast: 4.5, logo: string \| null, images: { id, filename, url, width, height }[] }` (`images`: public raster images of the media library, newest 100) | `PUT /admin/themes/{id}/settings { tokens: Record<string, string>, options: Record<string, string \| boolean>, logo: string \| null }` (errors `tokens.<name>`, `tokens` — a text pair below WCAG AA —, `options.<name>`, `logo` — not a public image; unknown keys refused; audited `theme.settings.update`) |
| `Admin/Placements/Index` | `GET /admin/placements` (`admin.access` and `placements.administer`) | `{ placements: PlacementInput[], zones: { name, label, in_theme }[], site_theme, menus, term_sets, content_types, roles: { name, label }[], languages: { name, label }[], blocks: { id, title, published }[], plugin_pieces: string[], listings: { name, label }[], page_kinds, limits: { max_placements, max_conditions, max_listing_items } }` (`plugin_pieces`: plugins declaring a `<id>.piece` hook; `blocks`: `id` is what a piece's `item` says, an id or `key:<type>/<key>`; a piece whose `item` is not among them names nothing the user may view) | `PUT /admin/placements { placements }` (every placement, in order; errors `placements`, `placements.<id>[.<part>]`; audited `theme.placements.update`) |
| `Admin/Account/Tokens` | `GET /admin/account/tokens` (`admin.access`; every response `no-store`) | `{ tokens: ApiTokenRow[], scopes: { id: string; title: string; declared_title: string }[], can_create: boolean, api_enabled: boolean, lifetime: { default_days: number; max_days: number }, created: { token: string; record: ApiTokenRow } \| null, second_step: boolean }` — the signed-in account's own API tokens, never their secrets (`ApiTokenRow`: `{ id, prefix, name, owner: { id, username }, scopes: string[] \| null, created_at, expires_at, last_used_at, revoked_at, agent: string \| null, state: "active" \| "expired" \| "revoked" }`); `scopes`: the permissions the account holds, named as on the permissions page (key, title, declared title); `created`: the token just made, in this one response; `second_step`: the account has an authenticator, so making a token needs a code of it too; every response sets `encryptHistory` | `POST /admin/account/tokens { name, expires_in_days?, scopes?, password, otp? }` (`api.tokens.own`; the password again under the step-up budget and, with an authenticator, a code of it or a recovery code; errors `name`, `expires_in_days`, `scopes`, `password`, `otp`; answers this page with `created`, never a redirect or a flash; audited `api.token.create`); `DELETE /admin/account/tokens/{id}` (one's own only, another's is 404; audited `api.token.revoke`) |
| `Admin/Agents/Index` | `GET /admin/agents` (`admin.access` and `agents.administer`; every response of `/admin/agents…` `no-store`) | `{ agents: AgentRow[], all_paused: boolean, api_enabled: boolean, budgets: { default: AgentBudgets; max: AgentBudgets }, policy: { provider: string \| null, self_hosted: boolean, setting: string, used_by: ModelUser[], classes: { class: DataClass; allowed: boolean }[] }, named_policies: { provider: string, configured: boolean, setting: string, used_by: ModelUser[], classes }[] }` (`AgentRow`: `{ id, name, owner: string \| null, state: "active" \| "paused" \| "deleted", budgets, created_at }`; `AgentBudgets`: `{ calls_per_minute, changes_per_day, tokens_per_day }`); `ModelUser`: `"site_assistant" \| "plugin_assistant"`; `policy`: the settings' data policy for the provider of `[ai]` itself, `named_policies`: those of the providers of `[ai.providers]`, all to read only | `POST /admin/agents { name, owner?, calls_per_minute?, changes_per_day?, tokens_per_day? }` (`owner`: a username, one's own account when empty; step-up; errors on those fields; audited `agent.create`); `POST /admin/agents/pause-all` (`agent.pause_all`); `POST /admin/agents/resume-all` (full authority, step-up; `agent.resume_all`) |
| `Admin/Agents/Show` | `GET /admin/agents/{id}` (as above) | `{ agent: AgentRow, all_paused: boolean, api_enabled: boolean, used: { calls; changes; tokens }, max: AgentBudgets, tokens: ApiTokenRow[], scopes: PermissionName[], lifetime, created: { token: string; record: ApiTokenRow } \| null, second_step: boolean }`; `created`: the token just made, in this one response; every response sets `encryptHistory` | `PUT /admin/agents/{id}` (budgets; owner or administrator, step-up; `agent.budgets`); `POST …/pause` (`agent.pause`); `POST …/resume` (step-up; `agent.resume`); `DELETE /admin/agents/{id}` (step-up; `agent.delete`); `POST …/tokens { name, scopes, expires_in_days?, password, otp? }` (as for one's own tokens; answers this page with `created`; `api.token.create`); `DELETE …/tokens/{token}` (`api.token.revoke`) |
| `Admin/Previews` | `GET /admin/previews` (`admin.access` and the restricted `previews.view`; the page is `no-store` and sets `encryptHistory`) | `{ previews: SitePreview[] \| null }`; `null`: this site is a preview. `SitePreview`: `{ id, name, address, state: "ready" \| "unfinished" \| "over", created_at, expires_at, personal_data: boolean, web_api: boolean, comparison: { at, counts: { preview, live, both, same }, changes: { name, side: "preview" \| "live" \| "both" \| "same", how: "created" \| "changed" \| "deleted", parts: string[], stand_in: boolean }[] } \| null }`: what `corlith preview diff` last found, at most 500 changes, names only | None: previews are made, compared and brought over on the command line |
| `Admin/SiteAssistant` | `GET /admin/site-assistant` (`admin.access` and the restricted `site_assistant.use`; the page is `no-store` and sets `encryptHistory`) | `{ conversation: SiteConversation \| null, max_message: number }`; `null`: the assistant is off. `SiteConversation`: `{ state: "ready" \| "thinking" \| "running" \| "stopping", said: { who: "person" \| "model", text }[], note: string \| null, steps: SiteAssistantStep[], digest: string \| null, plan: string \| null, ended: "done" \| "failed" \| "stopped" \| "unknown" \| null, messages_left: number, expires_at: string \| null, withheld: DataClass[] }`, always the viewer's own; `SiteAssistantStep`: `{ tool, sentence, input: { name, value }[], edits: { place, name, value: string \| number \| boolean }[], destroys: string \| null, about: { name, value }[], check: "ready" \| "again" \| "later" \| "refused", lines: string[], progress: "waiting" \| "running" \| "done" \| "failed" \| "not_run" \| "unknown", result: string[] }`, all of it the site's words; what `model` said is not, and is shown as text, marked, apart. While `state` is not `ready` the page asks again every two seconds | `POST …/ask { message }` (streamed as newline-delimited JSON: `{ type: "asking", round }`, `{ type: "reading", tool }`, `{ type: "drafted", tool, accepted }`, then one `{ type: "done" }` or `{ type: "error", message, fields }`; ends when the client goes away); `POST …/remove { plan, step }` (`plan`: the digest; `step` from 1); `POST …/move { plan, step, to }`; `POST …/edit { plan, step, values }` (`values`: by the `place` of an entry of `edits`, of the kind that is there; refused under `values`); `POST …/run { plan, confirmed: number[] }` (`digest` as shown; `confirmed`: the numbers of the steps with `destroys` that the person confirmed one by one, refused under `confirm` when one is missing; answers when the plan has begun; back to the page with an error message when it is another now); `POST …/clear` (deletes the conversation, or stops a plan that runs after its step) |
| `Admin/Approvals/Index` | `GET /admin/approvals?all=1` (`admin.access` and the restricted `approvals.decide`; every response of the list and of a request `no-store`) | `{ requests: ApprovalRow[], all: boolean, enabled: boolean, can_enable: boolean, tools: string[], mail_me: boolean }` (`ApprovalRow`: `{ id, tool, state: "waiting" \| "approved" \| "done" \| "failed" \| "unknown" \| "refused" \| "expired" \| "ended", account: string \| null, agent: string \| null, created_at, expires_at, ended_at, decided_by: string \| null }`); those that wait, or with `all=1` every one kept; at most 200; `tools`: what may be asked for | `POST /admin/approvals/enable` (full authority, step-up; `approval.enable`); `POST /admin/approvals/disable` (`approval.disable`; ends every request that waits); `PUT /admin/approvals/notices { wanted }` (one's own account: whether it is mailed about new requests, `mail_me`) |
| `Admin/Approvals/Show` | `GET /admin/approvals/{id}` (as above) | `{ request: ApprovalRow, readable: boolean, input: unknown, reason: string, about: ApprovalDescription \| null, refused_now: string \| null, changed: boolean, plan: string \| null, note: string \| null }`; unless `readable` (the viewer could make the call), `input`, `about`, `refused_now`, `plan` and `note` are `null` and `reason` empty; `plan` names what `about` says, made anew for this page, and is `null` while the call would be refused; `changed`: that is another plan than the one it was asked with; `about` (`{ target, facts: { name, value }[], removes: string[], changes: string[], unseen: string[], touches: number }`, while the request waits) is what the site itself says, `refused_now` why it cannot; with anything in `unseen` the viewer cannot approve; `input` and `reason` are the asker's, to be marked as such, apart from the site's; all are shown as text; every response sets `encryptHistory` | `POST …/approve { plan }` (the digest that was shown; runs the call as the approver; 403 when part of what goes is not visible to them; audited `approval.approve`, `approval.outcome` and as the call itself; back to this page, with an error message when the plan has changed or the request waits no more); `POST …/refuse { note? }` (error `note`; `approval.refuse`) |
| `Error` | any failure | `{ status: number, message: string, code?: "csrf" }` (`code`: only on the refusal of a request for its CSRF token, which the client acts on; the kind of any other failure is in the JSON errors and the log, not on the page) | — |
| `Admin/Media/Renditions` | `GET /admin/media/renditions` (`admin.access` plus `media.administer`) | `{ renditions: (ImageRendition & { used: RenditionUse[]; sample: { url, width, height } \| null })[], sample_file: string \| null, fixed: boolean, can_add: boolean }` — the renditions in force; `used`: the presentations and entry forms that name one (`url`: its page, `null` without `structure.administer`); `sample`: a public picture of the library in the saved rendition; `fixed`: `[media] renditions` in the server’s settings decides, nothing is changed here | `DELETE /admin/media/renditions/{name}` (refused while used, errors keyed `rendition`; audited `media.renditions.update`) |
| `Admin/Media/Rendition` | `GET /admin/media/new-rendition`, `GET /admin/media/renditions/{name}` (as above) | `{ rendition: ImageRendition \| null, sample, sample_file, fixed, formats: string[], max_side, max_operations, max_label }` | `POST /admin/media/renditions { name, label, operations, format, quality }`; `PUT /admin/media/renditions/{name}` (the same; the name is the path’s). Errors keyed `name`, `label`, `operations[.<position>]`, `quality`, `rendition`; audited `media.renditions.update` |

### Files and media

*Wired for trusted roles, awaiting independent verification* (`crates/corlith-media`,
`corlith_kernel::media`).

```ts
interface FileView {
  id: string; filename: string;          // a sanitised display name, never a path; a neutral one
                                         // (`file.png`) where an account card shows the file
  mime: string;                          // the sniffed type: the only one ever served
  size: number; width: number | null; height: number | null;
  visibility: "public" | "private";
  image: boolean;                        // a raster image (shown inline; image fields take only these)
  url: string;                           // `/files/<id>`: checked on every request
  renditions: Record<string, string>;    // signed URLs of the site's image renditions (raster images);
                                         // a private file's expire after an hour; those of one an
                                         // account card shows are unsigned, on every page, and
                                         // checked on every request
  rendition_sizes?: Record<string, [number, number]>; // width and height in each rendition: with
                                         // them the browser is offered every rendition of the same
                                         // proportions (`srcset`), and no picture moves the page
  created_at: string | null;             // null where an account card shows the file
}
interface UploadRules {
  allowed: boolean;                      // an upload to `url` would be taken from this user
  max_bytes: number;                     // `media.upload.max_bytes`, at most the request body limit
  types: string[]; extensions: string[]; // accepted types and their extensions (the `accept` list)
  url: string;                           // where to upload: `/admin/media`, or for one's own account
                                         // card `/admin/account/card/files`
  visibility?: "public" | "private";     // the `visibility` part to send (card forms: `private`)
}
// Values of `file` and `image` fields (settings: `allowed_types`, `max_size`, and for images
// `max_width`, `max_height`, `alt_required` — default true):
interface FileValue { file_id: string; description?: string }
interface ImageValue { file_id: string; alt?: string; title?: string }
```

**Uploading.** `POST /admin/media` is a plain same-origin request (`XMLHttpRequest`, so the
page can show progress): `multipart/form-data` with an optional `visibility` part (`public`,
the default, or `private`) **before** the `file` part, the session cookie, `X-XSRF-TOKEN` and
`Accept: application/json`. It needs `admin.access` and `media.upload` (403 otherwise, before
the body is read). Success is `201 { file: FileView }`; a refused file is `422` with the usual
JSON error report and the reason on `fields.file` (type not allowed, contents that do not match
the name or the declared type, an SVG outside the strict allow-list, an image too large or
malformed, active content, the scanner's refusal, the quota); too many uploads at once for the
account, the client address or the site is `409` ("try again shortly"); a body over the site's
limit is `413`. The file is stored under a generated key; what is stored is what the pipeline
produced (images are re-encoded without their metadata). Every attempt is audited
`media.upload` (`attempted`, then `completed` with the file's id, type, size and digest, or
`failed`); the audit page's action families include `media.`.
`POST /admin/account/card/files` is the same request for the form of one's own account card: it
needs `cards.edit_own` and `media.upload`, no `admin.access`, and stores the file as private
whatever `visibility` says, under a neutral name that keeps only the extension.

**Content form.** `Admin/Content/Form` also carries `media: Record<string, FileView>` (the files
its file and image fields reference, by id) and `upload: UploadRules`. A `file` or `image` input
uploads through `POST /admin/media` (showing progress), then puts the new id into the value;
an image needs its alt text unless the field says otherwise (`fields.<name>` errors: a file
that does not exist, someone else's upload — only one's own or unowned files can be attached —,
a type, size or dimensions the field does not take, missing alt text).

**Serving.** `GET /files/<id>` (not an Inertia page) sends the stored bytes with the stored
type, `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox`
and `Content-Disposition: inline` only for raster images, audio, video and plain text
(`attachment` for everything else, SVG and PDF included); ranges and conditional requests
work. A public file is `Cache-Control: public, max-age=<media.serve.public_max_age>, must-revalidate`
(default 300 s, so a deleted or erased file stops being served from caches that obey it within
five minutes; unless the
response sets or removes a cookie: then `no-store`). A private file is
`private, no-store`, and is sent only with a valid signed URL or to a user who owns it,
administers media or may view an item that references it — anyone else gets the same 404 as
for a file that does not exist. `GET /files/renditions/<rendition>/<id>?expires=&sig=` sends a
derivative the site signed (generated by the `media.derive` job after the upload, or on the
first request, within the image limits).

**Public pages.** `Site/Entity` also carries `media: Record<string, FileView>` (the files its
file and image fields show). A page that shows a private file is never cached and is sent
`no-store`; formatted text may show same-site images (`/files/<id>`) under the text formats'
image rules.

### Caching of public pages

**The home page** (`corlith_kernel::home`). With `home_page` naming a content item the viewer
may view and that is published, `GET /` renders `Site/Home` with `Site/Entity`'s props
(`byline` false, `breadcrumbs` the home crumb alone); naming a listing with a page that needs no
address parameter, with `Site/Listing`'s props (`listing.path` is `/`, so filters and pages link
there; the frontend shows no result count). Anything else is the list. The frontend tells the
three apart by the `entity` and `listing` props. While one is shown it has one address: the
item's `/content/<id>` and alias, or the listing's page path, answer 302 to `/`, and canonical
addresses, links, menus and the sitemap say `/`. Its page kind is `home`.

`Site/Home` and `Site/Entity` are cached for visitors who are not signed in. What is cached is the
page's own props (`items`, or `subtype` and `entity`; `markup` is rendered
from them for every response, through the text formats' own cache, so cached props never
hold rendered markup): the data the visitor may see, keyed by the
URL (`Site/Home` by `offset` only; every spelling of an entity id is one entry); at most 64 variants of one path are stored per epoch, the rest are rendered without the cache. The shared props
(`auth`, `menu`, `site`), flash messages, form errors and the CSP nonce are built for every response
and never cached, so the page contract above is unchanged. Visitors who are signed in are always
rendered fresh (and never receive what was cached for an anonymous visitor), and so is any page when
a plugin is installed or a module outside the kernel subscribes to `entity.access`, `entity.load`
or `entity.restrict_query`. The admin is never cached.

The response carries `Cache-Control` and `Vary` derived from the page's cache metadata merged with
the envelope's (it varies by user and session): never `public`, always `Vary: Cookie` (and
`X-Inertia`), and `max-age` capped by `cache.page_http_max_age_secs` — the default 0 gives
`no-store`, so no HTTP cache reuses a page without asking the server. A page rendered for a
signed-in account is always `private, no-store`.

### Entity lists and the reference picker

Every list of entities shown to a user (`Admin/Dashboard`, `Admin/Content/Index`,
`Site/Home`, the reference picker) is restricted in the database by the kernel's
`entity.restrict_query` handler, with the same rule that decides single items: published
items with `<type>.view_published`, everything with `<type>.view_unpublished`, a subtype's
items with its `edit_any`/`delete_any`, and the user's own items with `edit_own`/
`delete_own`. `total` therefore always counts exactly what can be listed. Restrictions of
other modules and plugins apply to lists and detail pages alike.

`entity_reference` inputs with a `target_type` are a search picker:
`GET /admin/references?type=<target_type>&subtypes=<a,b>&q=<text>` (title search) or
`&ids=<uuid,…>` (label current values) answers JSON `{ items: { id: string; title:
string; subtype: string; published: boolean }[] }`, at most 20, restricted like every list.
It needs `admin.access`; an unknown type is 404.

### Paths, menus and page metadata

*Written, awaiting independent verification* (`crates/corlith-paths`, `corlith_kernel::paths`).

**Public pages.** `Site/Home` and `Site/Entity` also carry the layout prop `layout` (built for
every response after the page cache, never cached with the page), and `Site/Home` carries
`urls` (item id → the address to link it with: its alias, else `/content/<id>`). Every
component that shows a public page reads `layout` through `SiteLayout` (it is absent on the
`Error` page, which shows no navigation then):

```ts
interface Layout {
  canonical_url: string;                 // absolute, from `app.base_url` (never the Host header),
                                         // with the page language's prefix
  alternates: { hreflang: string; href: string }[];  // the published versions (and x-default);
                                         // empty with one language
  languages: { code: string; name: string; dir: "ltr" | "rtl"; href: string;
               current: boolean; available: boolean }[];  // the language switcher
  menus: Record<string, NavLink[]>;      // every menu by name (`main`, `footer`, custom ones),
                                         // only the links this visitor may see
  breadcrumbs: { title: string; href: string | null }[];  // Home first; the page last (href null)
  meta: {
    title: string; description: string;  // plain text; empty description: no tag
    noindex: boolean;                    // `<meta name="robots" content="noindex">`
    og: { title: string; description: string; type: "website" | "article"; url: string;
          site_name: string };
  };
}
interface NavLink {
  id: string; title: string;             // text, never markup
  item: string | null; term: string | null; // the content item or term it links to, if any
  href: string; external: boolean;       // external: http(s)/mailto/tel elsewhere
  active: boolean; in_trail: boolean;    // the page shown / it or a link below it
  children: NavLink[];
}
```

The head of a public page is written with Inertia's `<Head>` from `layout.meta` (title,
`description` when not empty, `robots` when `noindex`, `og:*`) and `<link rel="canonical"
href={layout.canonical_url}>`: attribute values are text the renderer escapes, never
`SafeHtml`; the server keeps only `<title>`, `<meta>` and allow-listed `<link>` elements from the
render service, rebuilt from their parsed attributes (see "Server-side rendering"). Main navigation is a nested list in the header (`aria-current="page"` on the
active link), the footer menu in the footer, breadcrumbs a `nav` labelled "Breadcrumb".
Menus, breadcrumbs and the sitemap name an item only to who may open its page: access hooks are
asked, not the restriction of lists alone.

**Addresses.** A request whose path matches no route is resolved, in this order: an alias (the
page of its item — a content item or a term — after the same access check as its internal path
`/content/<id>` or `/term/<id>`: an item the visitor may not view answers exactly like an unknown
path, 404), a redirect (its status and `Location`; one to an
item the visitor may not view is a 404 too), else 404. A path that differs from a stored alias or
redirect only in spelling (letter case, percent-encoding, a trailing slash) answers 301 to the
stored spelling (letter case: 404 instead under the `not_found` case policy). Visiting
`/content/<id>` or `/term/<id>` of an item that has an alias answers 301 to the alias. Paths whose first segment
is a route's (`/admin`, `/login`, `/content`, …) are never aliases or redirect sources.
`GET /sitemap.xml` (an index) and `GET /sitemap/<n>.xml` (at most 50 000 URLs each: the front
page, then every content item and then every term a visitor who is not signed in may view,
except `noindex` ones, and the public pages packages name (`sitemap:pages`), at their canonical address in the sitemap's language) and `GET /robots.txt` are not Inertia pages; the sitemap is 404 while it is
switched off.

**Shapes used by the admin pages.**

```ts
interface LanguageRef { code: string; name: string; dir: "ltr" | "rtl" }
interface AliasRow { id: string; path: string; entity_type: string; entity_id: string;
                     language: LanguageRef | null;   // a translation's address
                     title: string | null;      // null: gone, or the reader may not view it
                     manual: boolean; updated_at: string; edit_url: string | null }
interface CollisionRow { path: string;
  held: { entity_type: string | null;           // null: a redirect made by hand
          language: LanguageRef | null;
          title: string | null; edit_url: string | null }[] }  // null: not for this reader
interface RegenerateStatus { state: "queued" | "running" | "done" | "failed";
                             entity_type?: "content" | "term" | null; subtype: string | null;
                             total: number; done: number; changed: number;
                             started_at: string | null; finished_at: string | null;
                             error: string | null }
interface RedirectRow { id: string; source: string; target: string;  // shown: path, URL or item path
                        target_kind: "path" | "url" | "item"; status: number; automatic: boolean;
                        hits: number; last_used_at: string | null; created_at: string }
interface MenuLinkInput {
  id: string;                            // [a-z0-9_-]{1,32}, unique in the menu
  title: string;                         // may be empty for an item link (its title is shown)
  target: { kind: "item"; id: string } | { kind: "term"; id: string }
        | { kind: "path"; path: string } | { kind: "url"; url: string };
  position: number; enabled: boolean; children: MenuLinkInput[];
}
```

Paths in `path` and `source` are cleaned and stored in canonical form; a path that is cleaned
to nothing, or starts with a reserved segment, is an error on the field. Redirect `target` is a
path on this site (one leading `/`) or an `http(s)://` URL; anything else (`//host`, `/\host`,
`javascript:`, user names in URLs, control characters) is an error on `target`. Menu link URLs
may also be `mailto:` or `tel:`. The menu editor saves the whole tree; its order is the order of
`links` (the editor writes each link's index among its siblings as its `position`), and it offers move up, move down, indent
and outdent buttons on every link, so it works with the keyboard alone.

**Content form.** `Admin/Content/Form` also carries, for the `content` type: `path: { alias:
string; manual: boolean; pattern: string }` (the item's alias, whether the author chose it, and
the content type's alias pattern, empty when there is none), `meta: { title: string;
description: string; noindex: boolean }`, and — only for users holding `menus.administer`, else
`null` — `menus: { name: string; label: string; links: { id: string; title: string; depth:
number }[] }[]` (parents to choose from) and `menu_link: { menu: string; id: string; parent:
string | null; title: string } | null` (this item's link, if one menu has it). The form sends
the optional `path: { alias, manual }` (`manual: false`: the alias follows the pattern and the
title; an empty manual alias removes it), `meta: { title, description, noindex }` and `menu:
{ menu, parent, title } | null` (`null` removes the item's link; absent: unchanged). Errors:
`path.alias`, `meta.title`, `meta.description`, `menu`. A wanted alias another page already
has gets a `-2`, `-3`, … suffix; the flash names the alias given.

### Languages and translations

*Written, awaiting independent verification* (`corlith_kernel::language`).

Public pages are at the language's prefix (`/fr/…`; the site language usually has none) and
show the version the visitor may see in that language (`Site/Entity`'s `entity` is the item —
its `id` is the original's — in the version's language, `entity.language`; a fallback version
in another language is marked with `lang` on the page's article). `/content/<translation id>`
answers with a 301 to the item's address in the translation's language.

| Route | Component | Props |
|---|---|---|
| `GET /admin/languages` | `Admin/Languages/Index` | `settings: LanguageSettings` (needs `languages.administer`) |
| `PUT /admin/languages` | — | a `LanguageSettings`; errors keyed `default`, `languages`, `languages.<n>.<field>`, `fallback.<code>` |
| `PUT /admin/account/language` | — | `{ language }` (an enabled code, or `""` to follow the site; needs `languages.choose`) |
| `GET /admin/content/{type}/{id}/translations` | `Admin/Content/Translations` | `entity_type`, `item: { id, title, subtype, language }`, `languages: TranslationLanguageRow[]` |
| `GET /admin/content/{type}/{id}/translations/{lang}/new` | `Admin/Content/Form` | as the content form, with `translation` (mode `add`), the original's per-language values to start from, no working copy or schedule |
| `POST /admin/content/{type}/{id}/translations/{lang}` | — | the content form's payload (`source`: the language translated from); then the overview |

A translation is edited (`GET …/{translation id}/edit`, `PUT …/{translation id}`, with
`keep_outdated`) and deleted (`DELETE …/{translation id}`) at its own id; its form carries
`translation` (mode `edit`), offers its per-language fields only and the alias only (no page
metadata or menu place: they belong to the item).

```ts
interface LanguageSettings {
  default: string;
  languages: { code: string; name: string; direction: "ltr" | "rtl"; enabled: boolean;
               prefix?: string; domain?: string }[];
  resolution: { url_prefix: boolean; domain: boolean; accept_language: boolean };
  fallback?: Record<string, string[]>;
}
interface TranslationFormState {
  mode: "add" | "edit"; action: string;   // POST to add, PUT to edit
  language: { code: string; name: string; dir: "ltr" | "rtl" };
  original: { id: string; title: string; language: string };
  overview: string; outdated: boolean;
}
interface TranslationLanguageRow {
  code: string; name: string; enabled: boolean;
  original: boolean;                      // the original is written in it
  translation: { id: string; title: string; published: boolean; source_language: string | null;
                 outdated: boolean; can_edit: boolean; can_delete: boolean;
                 updated_at: string } | null;
  can_add: boolean;
}
```

### Browsing for plugins

Permission: `plugin.administer`. The types are in `frontend/src/types/browse.ts`. Every text of a plugin
is plain text. A `GET` of a page asks no other server.

- `shelf`: where the list is from (`from`; `remote`: another server, which sees this one's address), whether
  an administrator `opened` it, `daily` (`null`: not answered), `looked_at`, `issued_at`, `problem` of the
  last look, `old`, and `has_list`.
- `Browse` adds `query`, `categories` with counts, `plugins` (24 a page), `total`, `limit`, `offset`, and
  `unlisted`: installed plugins the list does not have.
- `BrowsePlugin` adds `plugin`: its card, texts, pictures, `shown` (the version Install brings, or the newest
  when none can be installed) with what it asks for, `others` (plugins it needs or works with) and `versions`.
- `ledger_key` (also on `Admin/Plugins/Index`): `missing` when the ledger's key is lost and all plugins are held, `unset` when
  somebody has to set one before the first install, else `null`.
- A card's `state` is one of `available`, `installed`, `update`, `waiting`, `misfit`, `withdrawn`, `untrusted`.
- A row's `picture` on `Admin/Plugins/Index` is the address of its emblem in the catalogue, or `null`.
- `plugin_news` on `Admin/Plugins/Index` and `Admin/Dashboard`: `{ updates, waiting, withdrawn }`, or `null`
  when there is nothing to say or the person may not administer plugins. `Admin/Plugins/Index` also has
  `browse`: whether there is anything to browse.

| Request | Body | Does |
|---|---|---|
| `POST /admin/browse-plugins/look-again` | `{ open }` | Fetches the list. `open: true` the first time: the page has said whom the site asks. |
| `POST /admin/browse-plugins/once-a-day` | `{ daily }` | Look once a day, or not. |
| `POST /admin/browse-plugins/{id}/install` | `{ version }` | Fetches and installs (or stages) the version on offer; needs the step-up. Leads to `/admin/plugins/{id}?review`. Errors are keyed `plugin`. |
| `GET /admin/browse-plugins/{id}/emblem`, `GET /admin/browse-plugins/listed-pictures/{sha256}` | | A picture, through this server. The second is fetched once from where the list is. |

### Interface text (catalogues)

Every page is shown with one compiled catalogue of the interface (docs/ARCHITECTURE.md,
"Interface translation"): the public one of its language, or the admin one under `/admin`.

- **Address.** A full page load's `<head>` holds
  `<link rel="preload" href="/interface/<language>/<public|admin>.<hash>.json" as="fetch" crossorigin="anonymous" data-messages="">`.
  The app fetches it before mounting (`boot`), so the first render and hydration use it. The
  catalogue is not a prop.
- **Version.** `page.version` is `<assets version>~<hash>`, the hash of the whole catalogue of the
  page's language and scope, also where the page is sent only a part of it (no messages only some
  pages show). A page that needs the whole has `wholeWording: true` beside its version, and the app
  fetches `/interface/<language>/<public|admin>.<hash>.json` before it draws it if its document came
  with the part. An Inertia `GET` whose `X-Inertia-Version` names other wording is answered `409` with `X-Inertia-Location`
  (a full page load), like changed assets; a version without `~` is held to the assets only.
- **Render service.** The posted page object carries two more top-level keys, `catalogue`
  (the compiled catalogue) and `catalogueHash`; `renderPage` removes them before rendering, so
  the page the app sees — and the page data script — is the page object alone.
- **Format.** `{ lang, rtl, m: { id: pattern } }`; see `crates/corlith-i18n/src/compile.rs`.
  Components format with `useT()` (`frontend/src/hooks/useMessages.tsx`); every result is
  text. Ids are literals (`t("…")`, `messageId("…")`).
- **Server text.** `errors`, `flash.messages[].message`, permission titles, menu labels and
  other server-written text arrive already in the page's language.

`Admin/Interface/Index` (`GET /admin/interface?language=&q=&overridden=1&offset=`, needs
`interface.override`; `PUT /admin/interface` with `{ language, id, text }`, an empty `text`
removing the override; errors on `messages.<id>`):

```ts
interface InterfaceProps {
  interface_language: string;                     // not `language`: the shared prop
  languages: { code: string; name: string; dir: "ltr" | "rtl" }[];
  q: string; overridden_only: boolean;
  rows: { id: string; scope: "public" | "admin" | "server";
          english: string; translation: string | null;      // Fluent source, hidden characters written out
          override: string | null; override_revealed: string | null }[];
  total: number; limit: number; offset: number;
}
```

### Themes, zones and pieces

*Written, awaiting independent verification* (`crates/corlith-theme`, `corlith_kernel::themes`).

Every page but the admin's carries the shared prop `theme` (decided per response: the site's
theme, or this session's preview for an account holding `themes.administer`); the admin's pages
have none. `layout` (pages that have one) carries `zones`; sign-in and error pages carry their
pieces in `theme.pieces`.

```ts
type ZoneName = "announcement" | "header" | "navigation" | "feature" | "before_content"
  | "after_content" | "sidebar_start" | "sidebar_end" | "footer";
type Arrangement = "single" | "sidebar_start" | "sidebar_end" | "two_sidebars";
type PageKind = "home" | "item" | "term" | "listing" | "search" | "error" | "account";
interface ThemeProp {
  // What the site's script counts here for plugins (`POST /plugins/-/measured`), for visitors only.
  measures?: { plugin: string; name: string; what: string; pattern?: string }[];
  id: string | null;                     // null: the built-in look (no theme, or one that cannot be used)
  version: string | null;
  preview: boolean;                      // this session's preview: only it sees it
  stylesheets: string[];                 // `/theme-assets/<id>/<fingerprint>/<path>`, loaded on account pages too
  tokens: string | null;                 // `/theme-tokens/<id>/<fingerprint>.css`
  account_tokens?: string | null;        // colours-only token sheet kept for older clients; account pages now link `tokens`
  classes: string[];                     // `theme-<option>-<value>`, `theme-<option>`
  zones: ZoneName[];                     // the zones the theme's pages have
  arrangements: Record<PageKind, Arrangement>;
  logo: { url: string; width: number | null; height: number | null } | null;
  pieces?: Partial<Record<ZoneName, Piece[]>>;   // sign-in and error pages only
}
interface Layout { /* …as above… */ zones: Partial<Record<ZoneName, Piece[]>> }
type Piece =                              // a fixed set of kinds; every text is text, never markup
  | { kind: "branding"; id: string; title: string | null; show_logo: boolean }
  | { kind: "menu"; id; title; menu: string; links: NavLink[] }        // as the viewer may see them
  | { kind: "text"; id; title; text: string }
  | { kind: "content"; id; title; item: { id; title; language }; display: RenderTree;
      markup: Record<string, SafeHtml>; media: Record<string, FileView>; urls: Record<string, string> }
  | { kind: "terms"; id; title; terms: { id; title; href }[] }
  | { kind: "listing"; id; title; listing: ListingDescription; items: { id; title; subtype; language }[];
      displays: Record<string, RenderTree>; markup: Record<string, SafeHtml>;
      media: Record<string, FileView>; urls: Record<string, string>; more: boolean;
      groups: ListingGroups | null }
  | { kind: "search"; id; title; action: string }   // the search form (to `Site/Search`)
  | { kind: "plugin"; id; title; items: { text: string; href: string | null }[] };
    // `counted: { piece, placement }` beside it when the plugin is told what visitors do with it.
interface PlacementInput { id: string; zone: ZoneName; title: string; enabled: boolean;
  piece: { kind: "branding"; show_logo: boolean } | { kind: "menu"; menu: string }
    | { kind: "text"; text: string } | { kind: "content"; item: string }
    | { kind: "terms"; set: string; limit: number } | { kind: "listing"; listing: string; limit: number }
    | { kind: "search" } | { kind: "plugin"; plugin: string; name: string };
  conditions: { paths: string[]; exclude_paths: boolean; page_kinds: PageKind[];
                subtypes: string[]; roles: string[]; languages: string[] } }
```

- **What a page draws.** The frontend's `SiteShell` (public pages) draws the zones the theme
  lists; a zone with no piece shows its default (header: the site's name and logo; navigation:
  the `main` menu; footer: the `footer` menu and the site's name; other zones: nothing). Sidebars
  appear only in arrangements that have them, as labelled `aside`s; other zones are labelled
  regions. Pieces are resolved on the server for this page and this viewer (conditions, and each
  piece's content with the viewer's rights); nothing is decided in the browser.
- **Stylesheets.** A full page load links the token stylesheet on every themed page and the
  theme's own stylesheets on every one but `Auth/*` (`<link rel="stylesheet" data-theme-style>`,
  written by the server after the frontend's own); after client-side visits the frontend keeps
  exactly those links and removes them in the admin. The theme's rules apply only inside
  `.corlith-themed`, which `Auth/*` and admin pages never carry.
- **Files.** `GET /theme-assets/<id>/<fingerprint>/<path>` and `GET /theme-tokens/<id>/<fingerprint>.css`
  (not Inertia pages): what this site compiled from a running theme, `public, max-age=31536000,
  immutable`, `nosniff`, `default-src 'none'; sandbox`, `Cross-Origin-Resource-Policy:
  same-origin`, no cookie; anything else 404.

### Listings

*Written, awaiting independent verification* (`crates/corlith-listing`,
`corlith_kernel::listings`; see `docs/ARCHITECTURE.md`, "Listings").

```ts
// How a listing's page and piece show results and what a visitor may choose.
interface ListingDescription {
  name: string; title: string; description: string; entity_type: string;
  show: { style: "presentation"; presentation: string }
      | { style: "fields"; layout: "table" | "list"; fields: { name: string; label: string }[] };
      // a column of a named item: `name` is `<reference>.<field>` (`<reference>.`: its title)
  groups: { label: string; layout: "table" | "list";
            totals: { of: Figure; label: string | null; date: boolean }[];
            link: { kind: "address" } | { kind: "filter"; key: string } | null;
            path: string | null } | null;
  empty_text: string;                    // plain text; "" for the frontend's own words
  paging: "none" | "pages";
  visitor_filters: { key: string; label: string;
                     input: "text" | "number" | "date" | "boolean" | "choice" | "id";
                     multiple: boolean;  // several values, comma-separated
                     choices: { value: string; label: string }[] }[];
  visitor_sorts: { key: string; label: string }[];
  path: string | null;                   // the page's address in the page's language; null without a page
  feed: string | null;                   // its feed's address
}
type Figure = "count" | "sum" | "average" | "minimum" | "maximum";
// In place of the items until the visitor chooses a group; `name` null: the items without one.
interface ListingGroups {
  items: { name: string | number | boolean | null; value: string | null;   // `value`: for the link
           totals: (number | string | null)[] }[];                          // one for each described
  more: boolean;                         // there are more groups than `limit`
  withheld: boolean;                     // no figure can be given: every total is null
}
// The definition the admin form edits (`listing.<name>`; unknown keys are refused).
// `through` names a reference field of the listed items: the rest is of the item it names.
interface Listing {
  name: string; label: string; description?: string; entity_type: "content" | "term";
  subtypes: string[];
  criteria?: { match: "all" | "any"; items: Criterion[] };
  sort?: { through?: string; by: "created" | "updated" | "title" | "field"; field?: string; descending: boolean }[];
  page_size?: number; paging?: "none" | "pages";
  visitor_filters?: { key: string; label: string; through?: string; on: On; field?: string;
                      op: "eq" | "in" | "contains" | "gte" | "lte"; choices: { value; label }[] }[];
  visitor_sorts?: { key: string; label: string; sort: Listing["sort"] }[];
  parameter?: { kind: "term"; field: string; required: boolean } | { kind: "author"; required: boolean };
  show?: { style: "presentation"; presentation?: string }
       | { style: "fields"; fields: (string | { through: string; field?: string })[]; layout: "table" | "list" };
  groups?: { field: string; layout: "table" | "list"; totals: { of: Figure; field?: string }[];
             order: "name" | "count"; descending: boolean; limit: number };
  empty_text?: string;
  page?: { path: string; title: string; description: string; noindex: boolean; feed: "none" | "atom" | "rss" };
  api?: boolean;
}
type On = "title" | "published" | "author" | "created" | "updated" | "language" | "field";
type Criterion =
  | { kind: "condition"; through?: string; on: On; field?: string;
      op: "eq" | "ne" | "in" | "contains" | "gt" | "gte" | "lt" | "lte" | "is_null" | "is_not_null" | "within_days" | "upcoming";
      value?: unknown; quantifier?: "any" | "all" | "none" }
  | { kind: "group"; match: "all" | "any"; items: Criterion[] };
interface ListingOptions {
  entity_types: { name: string; label: string;
    subtypes: { name: string; label: string; presentations: string[];
      fields: { name: string; label: string; field_type: string;
                kind: "text" | "integer" | "number" | "boolean" | "datetime" | "reference" | "opaque";
                operators: string[]; sortable: boolean; terms: boolean; groupable: boolean;
                multiple: boolean; target: { entity_type: string; subtypes: string[] } | null }[] }[] }[];
  languages: { code: string; name: string }[];
  properties: { name: On; operators: string[] }[];
  limits: { max_subtypes; max_criteria; max_depth; max_sorts; max_page_size; max_visitor_filters;
            max_visitor_sorts; max_shown_fields; max_within_days; max_followed; max_totals; max_groups };
}
```

- **Values are typed** by what they compare with: a property's (`published`: a boolean;
  `author`: an account id or `"viewer"`; `created`/`updated`: an RFC 3339 time, or for
  `within_days` a number of days, 1–3650; `upcoming` (a date field from now on) none; `language`: codes or `"page"`), a field's by its
  kind (numbers as numbers, ids as ids, dates and times as RFC 3339; `in` takes a list); a value
  that does not fit is an error on `criteria.items.<n>.value`.
- **What visitors see.** Every result passed the same view decision as the item's own page and
  is in the version the visitor sees in the page's language; `results.total` (and `pages`)
  count only what the visitor may see, and are `null` while access hooks decide on single items
  (the page then offers previous and next only). `chosen.filters` holds the values used (as the
  visitor wrote them); anything undeclared or invalid in the query was ignored. A page past the
  last is the last page.
- **Groups** count only what the visitor may see. While access hooks decide on single items and there
  are too many to decide on, `withheld` is true and no figure is given.
- **Cached** like every public page for visitors who are not signed in (keyed by the path, the
  canonical choice of filters, sort and page, and the language).
- **The feed** (`<path>/feed`, not an Inertia page) is `application/atom+xml` or
  `application/rss+xml`, `public, max-age=300`, `Vary: Accept-Language`: the titles, addresses
  and dates of what a visitor who is not signed in may view, whoever asks.

### Review stages

*Written, awaiting independent verification* (`corlith_kernel::stages`).

A **stage set** names the stages items of its content types pass through and the **moves**
between them. Items whose current version is in a **live** stage are published. New items and
new versions of published items begin in the **starting stage** (not live); a newer version of a
published item waits as the **pending version** while the published (**live**) version stays
public. A move under the **own-work rule** may not be made by anyone who changed the version
since it was last live. A move may need a **note**, kept in the item's history.

On a published staged item, the content form's `path` (a manual alias, or none), `meta` (title,
description, `noindex`) and `menu` change only in a save whose `move` publishes it; any other save
that would change them is refused with the error `path.alias`, `meta` or `menu` ("is public: on an
item in review, it changes only with a move that publishes the item, in the same save";
sixteenth review G2). A promotion whose item changed since its pending version was saved is a
conflict ("the published version changed after this version was written…"; G5).

```ts
interface StageView { name: string; label: string; live: boolean }
interface StageSet {
  name: string; label: string; description: string;
  stages: StageView[];               // in order
  start: string;                     // a stage that is not live
  moves: { name: string; label: string; from: string[]; to: string; not_by_author: boolean; note_required: boolean }[];
  subtypes: string[];                 // content types (subtypes of `content`); one set each
  scheduled_publish?: string;        // the move a publish schedule makes (absent: none)
  scheduled_unpublish?: string;
}
interface MoveView {
  name: string; label: string; to: StageView;
  version: "latest" | "live";        // latest: the pending version, else the current one; live: the published one
  note_required: boolean;
  own_work: boolean;                 // the user changed the version: someone else must make it (shown disabled)
}
// `Admin/Content/Form`'s `stages` prop (null: the content type has no stages).
interface ContentStages {
  set: string; set_label: string;
  stage: StageView;                  // the current version's (a new item: the starting stage)
  pending: { revision_id: string; stage: StageView } | null;
  latest_revision_id: string | null;
  moves: MoveView[];                 // a new item: only moves allowed at creation
  history: { revision_id: string; at: string; author_id: string | null; author: string | null;
             from: StageView | null; to: StageView; kind: "move" | "save" | "created";
             note: string; pending: boolean; current: boolean }[];   // newest first
}
```

The content form offers the `latest` moves beside "Save without moving" in its own select
(sent as `move` and `note` with the save). Each `live` move is a separate button outside the
form that asks for its note and sends `POST /admin/content/{type}/{id}/moves { move, version:
"live", note, revision_id }` — `revision_id` is the current (live) revision: the history entry
with `current`, else the form's `entity.revision_id`; a stale one is an error on `revision_id`.
It answers 302 to the item's form.

### Search

*Written, awaiting independent verification* (`crates/corlith-search`, `corlith_kernel::search`;
see `docs/ARCHITECTURE.md`, "Search").

```ts
// Shown text: plain text, marked where it holds a searched word. Rendered as text (`<mark>`
// around marked pieces), never as markup.
interface SearchSegment { text: string; mark?: true }
interface SearchResult {
  id: string;                 // the item (its original's id)
  entity_type: "content" | "term"; subtype: string; language: string;
  title: SearchSegment[];     // the title the searcher sees
  snippet: SearchSegment[];   // up to 180 characters around the first hit, "… " / " …" where cut
  href?: string;              // the item's address in the page's language, for this visitor
}
interface SearchSettings {    // `search.settings`; unknown keys are refused
  fields: Record<string, string[]>;  // "<type>.<subtype>" → text fields indexed beside the title
  excluded: string[];                // "<type>.<subtype>" not searched at all
  page_size: number;                 // 1–50, default 10
}
interface SearchOptions {
  subtypes: { key: string; entity_type: "content" | "term"; subtype: string; label: string;
             fields: { name: string; label: string; field_type: string }[];  // text-bearing only
             title_only: boolean }[];  // field access or load handlers: only titles are matched
  limits: { max_fields: number; max_page_size: number };
}
interface SearchStatus {
  index: "postgres-tsvector" | "mysql-fulltext" | "sqlite-fts5" | "terms";
  documents: number;
  rebuild: null | { state: "queued" | "running" | "done" | "failed"; total: number; done: number;
                    started_at: string | null; finished_at: string | null; error: string | null };
}
```

- **What a visitor finds.** `q` is read up to 200 characters; its words of three or more letters
  or digits (folded: case and accents do not matter; common words left out) are the terms, at
  most 8 (`found.terms`); a result holds every term as the start of one of its words. Every
  result passed the item's own view decision and is the version the visitor sees in the page's
  language; its title, snippet, place and `found.total` come only from text the visitor may see
  (a content type with field access or load handlers is matched on titles only). At most the
  500 most recently changed matching items of each type are considered; past the last page is
  the last page.
- **`search.query`** is what the visitor typed (control characters removed, at most 200
  characters), echoed as text; `search.action` is the page's address in the page's language.
- **Budget.** Each search with terms takes one from the visitor's budget (30 a minute per client
  address; a signed-in account 60 a minute of its own). Past it the page answers 429 with
  `search.throttled` (seconds until one is back) and empty results.
- **Cached** like every public page for visitors who are not signed in, keyed by the canonical
  terms, the page and the language; `href`s and the echo are added per response.
- **The layout** is the page kind `search` (themes give it an arrangement; placements can target
  it) and is never indexed by search engines (`meta.noindex`). The search piece (`kind: "search"`,
  `{ id, title, action }`) is a form sending visitors to the page.

### Operational events

*Written, awaiting independent verification* (`corlith_kernel::events`; see
`docs/ARCHITECTURE.md`, "Operational events").

```ts
interface StoredEvent {
  id: string; at: string;                    // RFC 3339
  severity: "info" | "warning" | "error";
  source: string;                            // jobs, mail, plugin, auth, a crate's short name
  code: string;                              // job.dead, job.failed, sign_in.throttled, log, …
  message: string;                           // at most 1000 characters, redacted
  detail: Record<string, string>;            // at most 16 entries of 500 characters, redacted
}
```

- Every string is untrusted text (plugins and visitors influence it) and is rendered as text;
  the server removes control and invisible formatting characters and replaces credentials,
  tokens, session ids, keys, signatures, a URL's password and mail addresses before storing.
- Filters: `severity` (one of `severities`), `source` (one of `sources`), `since` (one of
  `ranges`: `1h`, `24h`, `7d`, `30d`) and `q` (text in the message or code, case-insensitive,
  literal); anything else is ignored and shown as empty in `filters`.
- Authority changes are not events: `audit_url` links the audit log (`Admin/Audit/Index`).

### Imports

*Written, awaiting independent verification* (`corlith_kernel::imports::page`; see
`docs/ARCHITECTURE.md`, "Importers").

- `ImportRun.state` is what the run says of itself; `interrupted` for one that says it works and
  gave no sign of life for thirty seconds by the database's clock. `works` is whether it works now.
- `counts` maps what was counted (`entries of type post`) to `ImportCount`: `found`, `new`,
  `updated`, `unchanged`, `used`, `kept`, `not_imported`.
- File names, sites, titles and messages come from another site's file: text, rendered as text.
- `level` is one of `levels`, else no filter; `after` is the id of the last message seen, and `next`
  what it is for the next page of 50. `foreign_id` is empty for what is said of the whole file.
- A run begins on the command line only. A rollback is begun by the page and goes on in the server
  after it answered; what it kept is among the messages, with the level `kept`.

### Presentations, entry forms and render trees

*Written, awaiting independent verification* (`crates/corlith-display`,
`corlith_kernel::display`, `corlith_kernel::terms`).

Pages show items through a **render tree**: the item as one presentation shows it to the viewer.

```ts
type RenderNode =
  | { kind: "text"; text: string; multiline?: boolean }
  | { kind: "time"; datetime: string; style: "date" | "date_time" | "relative" }
  | { kind: "link"; href: string; text: string }          // absolute http(s) only
  | { kind: "email"; address: string }
  | { kind: "item"; entity_type: string; id: string; title: string; link: boolean }
  | { kind: "markup"; key: string; field: string; index: number; summary?: number }
  | { kind: "image"; file: string; rendition?: string; alt: string; title?: string }
  | { kind: "file"; file: string }
  | { kind: "code"; text: string }
  | { kind: "composition"; parts: ShownPart[] };
type Mark = "strong" | "emphasis" | "code";
interface Run { text: string; marks?: Mark[]; link?: string }   // link: http(s), mailto: or /path
type ShownPart =
  | { part: "paragraph"; runs: Run[] } | { part: "heading"; level: number; runs: Run[]; anchor?: string }
  | { part: "list"; ordered: boolean; items: Run[][] }
  | { part: "quote"; runs: Run[]; citation?: string } | { part: "code"; text: string; language?: string }
  | { part: "separator" } | { part: "media"; node: RenderNode /* image or file */; caption?: Run[] }
  | { part: "embed"; node: RenderNode /* item */ } | { part: "columns"; columns: ShownPart[][] }
  | { part: "group"; label?: string; parts: ShownPart[] } | { part: "table"; header: boolean; rows: Run[][][] };
interface RenderField { kind: "field"; key: string; field: string; label: string;
  label_position: "top" | "beside" | "none" | "screen_reader"; multiple: boolean;
  values: RenderNode[]; note?: string; emphasis?: "normal" | "strong" | "muted" }
interface RenderSection { kind: "section"; key: string; label: string; items: RenderField[];
  note?: string; emphasis?: "normal" | "strong" | "muted" }
interface RenderTree { entity_type: string; subtype: string; id: string; presentation: string;
  items: (RenderField | RenderSection)[] }
```

- **Nothing in a tree is markup.** Text is shown as text; `link` only for absolute `http(s)`
  addresses (checked again by the frontend); `item` titles only for items the viewer may view
  (the others are removed from the tree, title and all), linked through `urls` (item id →
  address: an alias, `/content/<id>` or `/term/<id>`); `image` and `file` name files of the
  page's `media`. Formatted text is a `markup` node: the server renders it through its text
  format after the page cache and sends it as `markup[key]` (`SafeHtml`), placed only by the
  frontend's one `FormattedText` component. The frontend renders trees with one fixed set of
  components (`components/RenderTree.tsx`); own properties only. A **composition** node
  holds its parts, each rendered by its own component (`components/CompositionView.tsx`):
  runs are escaped text in `strong`/`em`/`code`, a run's link is shown only when the frontend's
  own check passes again (`http(s)` with `rel="noopener noreferrer nofollow"`, `mailto:`, or a
  path of this site through Inertia's `Link`); images, files and embedded items are the leaf
  nodes above, resolved like any other (an embedded item the viewer may not view is removed
  with its part). A heading part is at least level 2 (the page title is level 1).
  On the item's own page every heading has an anchor (`anchor` here, `id` in `markup`), once on the page:
  `text-` and a slug of its words, numbered when repeated; one a text already had stays.
- **Field access** decides what a tree, and every other prop of the page, may hold: a field
  the viewer may not see is removed from the item's `fields`, its rendered text and its files
  before the page is built (`entity.view_fields` hooks, hide wins; see `docs/ARCHITECTURE.md`).
- **Caching.** Trees are part of the cached page props (they hold no rendered markup and
  nothing that differs between visitors of one principal class); `markup` and `urls` are added
  after the cache. A presentation change passes the authority gate, which moves the shared
  change counter every cached page is keyed by.

`EntryFormOffer` (the content form's `entry_form`):

```ts
interface OfferedComponent { field: string; input: string; control: InputControl | null;
  settings: Record<string, unknown>; required: boolean; label: string; help: string;
  placeholder: string; section: string | null }
interface EntryFormOffer { name: string; label: string; components: OfferedComponent[];
  sections: { name: string; label: string }[]; choices: { name: string }[] }
type InputControl = "text_line" | "text_area" | "formatted_editor" | "number" | "checkbox"
  | "date_time" | "select" | "radios" | "reference_search" | "term_select"
  | "term_autocomplete" | "upload" | "json" | "composer";
type FormTerms = Record<string, { set: string | null; tree: TermNode[]; can_create: boolean }>;
interface TermNode { id: string; title: string; published: boolean; position: number;
  children: TermNode[] }
```

### Two-step sign-in

* **Pending sign-in.** After a correct password an account with an authenticator, or one
  whose role requires two-step sign-in, is **not** signed in: the session (its id replaced)
  holds only a pending sign-in — the account, its credential epoch, what is still needed
  and when it started. It grants nothing: every page sees an anonymous visitor, and only
  `/login/two-step…` reads it. It lasts ten minutes, belongs to the browser whose session
  holds it, and ends with any change of the account's credentials (password, address,
  status, roles, two-step), with `POST /login/two-step/cancel` and with logging out.
* **Codes.** Authenticator codes follow RFC 6238 (HMAC-SHA-1, six digits, 30-second steps;
  the step before and after the current one are accepted, and a step once used is never
  accepted again for the account). Recovery codes are sixteen characters from
  `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`, shown as four groups of four, each good once.
* **Throttling.** Wrong second-step codes count per account, per client address and per
  network, as wrong passwords do, but in a budget of their own: a password reset neither
  skips the second step nor clears its failures.
* **API tokens** do not take a second step: a token is made from a signed-in session (which
  passed it) with the password again, and a change of the account's two-step sign-in ends
  its tokens like any credential change.
* **Step-up for privileged changes** (sixteenth review G4). Creating or changing an account
  (`/admin/people…`), a role or the grants (`/admin/people/roles…`, `/admin/people/permissions`,
  a text format's users) and making an API token through a session need a recent step-up:
  `POST /admin/account/step-up { password, otp? }` (any signed-in account; the password under the
  step-up budget and, while an authenticator is in force, a code of it or a recovery code, under
  the second-step budget; `no-store`, 302 back with a success flash asking for the change
  again; the page behind keeps its state). It lasts ten minutes for that session. Without
  it the change answers the validation error `step_up` (the admin layout opens the
  "Confirm it is you" dialog, `StepUpDialog`, which posts the step-up; a refused one comes back
  as `step_up_password` / `step_up_otp` with `step_up` kept, and the change is then made again).
  Plugin approvals, enabling, settings and configuration imports keep asking for the password
  and take the second factor from the step-up (error `step_up` while the account has an
  authenticator and the session has not stepped up). Confirming a new authenticator is
  throttled like a second step; after five wrong codes the setup is void.
* Every page of this section is `no-store`, `Referrer-Policy: no-referrer`.

### Account cards

| Component | Route | Props | Actions |
|---|---|---|---|
| `Site/Card` | `GET /cards/{id}` (a card id; public cards only — unknown ids, ids of anything else and cards the visitor may not see are the same 404; cached for anonymous visitors like every public page) | `{ card: { id, title, fields }, display: RenderTree, markup, urls, media, layout }` — `fields` and `display` hold only the fields of the audiences the visitor reaches (`public` for visitors) | — |
| `Admin/People/Card` | `GET /admin/account/card` (one's own: signed in with `cards.edit_own`, no `admin.access` needed), `GET /admin/people/{id}/card` (`admin.access` and `user.administer`) | `{ account: { id, username }, own: boolean, action: string, base: string, translation: { code, name, dir, saved } \| null, languages: { code, name, dir, original, translated, current }[], subtype: Subtype, entity: Entity \| null, entry_form, terms, text_formats, media, upload, kept_versions: number, card_settings: { pages, bylines, audiences: Record<field, "own" \| "administrators" \| "public"> }, public_url: string \| null }` — never the account's address, status or roles. `kept_versions`: how many earlier versions of a card are kept. With `?language=<code>` (another language of the site, a saved card; else 404) the form edits the card's translation there: `entity` is the translation (or a new one started from the card's values, `translation.saved` false), `entry_form` offers the per-language fields only, `can_publish` is false; `languages` is the switcher (empty before the card is saved or with one language) | `PUT {action} { title, published, fields, revision_id?, entry_form? }` (`title` holds no line break, control or other unseen character; a public file is refused, `fields.<name>`; someone else's card: the takeover rule and the step-up, errors `step_up`; audited `user.card`; in another language the translation is saved — a shared field is not taken, someone else may not rename it); `DELETE {base}?language=<code>` removes that translation; 303 back with a flash |
| `Admin/People/CardSettings` | `GET /admin/people/cards` (`admin.access`, `cards.administer`) | `{ pages: "hidden" \| "authors" \| "chosen", bylines: boolean, fields: { name, label, audience }[] }` | `PUT /admin/people/cards { pages, bylines, fields: Record<field, audience> }` (errors `bylines` — bylines need public pages —, `fields.<name>`); audited `card.settings.update` |

On every public page (`Site/Home`, `Site/Entity`, `Site/Term`, `Site/Listing`) an item's
`owner` is its author's **byline** — a public card's display name while the site shows bylines
— or `null`, and `owner_url` (only then) the card's page. Admin pages keep the username.

### Server-side rendering (public pages)

`Site/Home` and `Site/Entity` are declared with `Routes::page`: when `ssr.enabled` is set, a
full (non-Inertia) visit by somebody not signed in posts the page object to the render service
(`frontend/src/ssr.tsx`, `POST {ssr.url}/render`), which answers `{ head: string[], body:
string }` with `body` = `<script data-page="app" type="application/json">…</script><div
data-server-rendered="true" id="app">…</div>`. The server keeps only the markup inside the
root element (refused if it contains `<script`) and the `<title>`, `<meta>` and `<link>` head
elements; the page data script is always its own escaped copy. The browser hydrates a root
marked `data-server-rendered` (`hydrateRoot`) and renders any other root from scratch.

Rules for every component a public page renders:

- Render the same markup on the server and in the browser: no `window`/`document` during
  render, no text that depends on the browser's time zone before hydration (`<Time>` shows the
  site's, the shared prop `site.time_zone`; where that is absent the site has chosen none, and
  it shows UTC until hydrated and the reader's own zone then), dates, numbers and plural forms only through
  `src/lib/written.ts` (engines differ in how they write them, so the server's texts go along
  in `<meta name="corlith-written">` and the browser repeats them), no inline `style` attributes. Text comes from
  the catalogue (`useT()`), which the render service is sent with the page.
- `SafeHtml` props are rendered only by `<FormattedText html={…} />`, as the content of its
  `div`. Meta tags and titles take text (an entity's title), never `SafeHtml`.
- Titles and meta tags go through Inertia's `<Head>`. The title callback (`pageTitle`) gets
  the page title already HTML-escaped and must return HTML (it escapes the site name).
  `Site/Home` sets `description` and `og:title`; `Site/Entity` sets `description`,
  `og:title` and `og:type`.
- `Admin/*` and `Auth/*` pages are never rendered on the server (`Routes::page` refuses
  `/admin…` paths), nor is any page for a signed-in account: its markup would name the account
  before the client can tell whether the page may still be shown. Inertia visits always get JSON.

If the render service is down, slow or answers anything unexpected, the same page is sent
with an empty `<div id="app"></div>` and rendered in the browser; `GET /healthz` adds a line
`ssr: ok` or `ssr: unavailable` (it stays 200 while the database answers).

Plugin assets: `GET /plugin-assets/{id}/{version}/{*path}` (not an Inertia page) serves a
file of the *active* version's `assets/` with the plugin crate's hardening headers
(`nosniff`, a `sandbox` content security policy, `Cross-Origin-Resource-Policy: same-origin`)
and `Cache-Control: private, max-age=31536000, immutable`. It needs the same access as the
plugin's pages (a permission of one of its `GET` routes); only passive types are served
(images, fonts, text, CSV, JSON), anything else — and any other version — is a 404.

A request body over the site's limit is answered with the `Error` page, status 413, and a
message naming the limit (the body is read and discarded rather than the connection being
reset; bodies far over the limit are refused with `Connection: close`).

```ts
interface PluginInfo {
  id: string; name: string; version: string; description: string; author: string;
  status: "installed" | "enabled" | "disabled" | "needs_review";
  active: boolean;                                // loaded and handling hooks/requests
  trust: PluginTrust;
  integrity: "intact" | "modified" | "missing";   // installed files vs. install digests
  api_version: string;                            // plugin interface it was built against
  deprecations: string[];                         // e.g. a deprecated interface version
  capabilities: { id: string; description: string; granted: boolean }[];
  routes: { path: string; label: string }[];      // links into Admin/Plugins/Page
  requires: { id: string; requirement: string; installed: string | null;
              enabled: boolean; satisfied: boolean }[];
  dependents: string[];                           // enabled plugins that depend on it
  versions: { version: string; current: boolean;  // every installed version, lowest first
              previous: boolean;                  // the rollback target
              trust: PluginTrust; granted: string[];
              removes: string[] }[];            // restrictions switching to it removes from the
                                                  // running version (empty: none; the dialog lists them)
  // The consent screen (from the plugin manager's review):
  manifest_sha256: string;                        // shown for reference
  consent_sha256: string;                         // consent binds to it (send it back)
  hooks: { name: string; description: string;     // what it sees and can change
           influences: boolean;                   // false: read only
           problem: string | null }[];            // why it is refused
  permissions: { id: string; title: string; description: string; restricted: boolean }[];
  declared_routes: { method: string; path: string; permission: string;   // "" : anyone
                     audience: "admin" | "public" | "webhook" }[];
  declarations: string[];                         // what it keeps, runs, opens and offers
  notable_declarations: string[];                 // those of them shown without being asked
  records: { kinds: number; personal: number };   // kinds kept; all but those said to be about nobody
  settings: { name: string; title: string; description: string;
              required: boolean; set: boolean;
              kind: "string" | "integer" | "number" | "boolean"
                  | "secret" | "choice" | "text" | "list";
              options: string[];                   // of a choice
              value: string | number | boolean | string[] | null }[];   // what the plugin sees (a secret: a placeholder that keeps it)
  publisher_change: { previous: string | null;    // key fingerprints (null: unsigned)
                      current: string | null } | null;
  sbom_components: number | null;                 // null: no SBOM in the package
  suspended: boolean;                             // paused by the circuit breaker
  storage: { keys: number; bytes: number;         // key/value use against the quota
             max_keys: number; max_bytes: number } | null;
  candidate: PluginCandidate | null;              // an update staged for review beside it
  security_critical: boolean;                     // restricts access, listings, saves or deletions
  held: string | null;                            // why it is held: meant to be enabled, not
                                                  // running, its restrictions still denying
  removal: string[];                              // what disabling/uninstalling removes, itemised
                                                  // (empty unless security-critical); sent back
                                                  // as `confirm_restrictions`
  disable_warning: string | null;                 // the sentence the confirmation shows
  removal_version: string;                        // the version `removal` describes: the confirmation is
  removal_consent_sha256: string;                 // bound to it and its digest (sent back as
                                                  // `confirm_version`, `confirm_consent_sha256`)
  removed_restrictions: string[];                 // restrictions enabling this version removes (its recent
                                                  // versions had them, it does not); each acknowledged
                                                  // as `acknowledge_removed`
  recoverable: RecoverableVersion[];              // only while held after its publisher key was revoked
}
// An installed version a held plugin may be recovered to (`POST …/recover`).
interface RecoverableVersion {
  version: string; contents_sha256: string;       // the recorded digest; the decision names it
  current: boolean;                               // the version that is held now
  signer_revoked: boolean;
  restrictions: string[];
  removes: string[];                              // what running it removes; sent back as `accept_removed`
}
// A line of the list: nothing in it takes reading a package's files.
interface PluginRow {
  id: string; name: string; version: string; description: string;
  status: PluginInfo["status"]; trust: PluginTrust;
  home: { path: string; label: string } | null;   // its own first page, while it runs
  needs: { kind: "held" | "review" | "update" | "setting" | "suspended" | "not_running";
           text: string | null }[];               // a sentence, a version or a setting's title
  picture?: string | null;
}
// A staged update: the consent-screen fields of PluginInfo (id, name, description, author, version, trust,
// capabilities, hooks, permissions, declared_routes, declarations, notable_declarations, records,
// settings, publisher_change,
// sbom_components, manifest_sha256, consent_sha256, security_critical) plus why it needs
// review.
interface PluginCandidate {
  /* …those fields… */ reasons: string[];
  removed_restrictions: string[];                 // what approving it removes from the running version
  soak_until: string | null;                      // RFC 3339: it only waits for plugins.release_age
  rolled_back: string | null;                     // set when the system rolled the running version back
                                                  // after it failed its probation: why
}
// Every trusted key (plugins.trusted_keys) and every revoked one, revoked ones marked.
interface PublisherKey {
  key: string;                                    // 64 lowercase hex digits
  fingerprint: string;
  scope: string | null;                           // trusted_keys scope (null: any id / not trusted)
  trusted: boolean;
  revoked: string | null;                         // the reason (null: not revoked)
}
// capabilities[] entries also carry `sensitive: boolean` and `weight: "data" | "reach" | "own"`
// (the group of the consent screen: content and people, the outside, the package's own).
// The signature, unless the installed files changed after install ("modified" then wins:
// the files no longer match what was verified, and the plugin will not run).
type PluginTrust = "trusted" | "untrusted_key" | "unsigned" | "modified";
interface RoleRow {
  name: string; label: string; position: number; is_admin: boolean;
  locked: boolean;                                // built in: cannot be deleted, admin flag fixed
  two_step_required: boolean;                     // members must sign in with two steps
}
// A new authenticator being set up: the secret (RFC 4648 base32, no padding), the
// `otpauth://totp/…` address an app reads, and that address as a QR code drawn by the page
// itself (no image, no third-party service): `modules` are the rows of the symbol, "1" dark.
interface TwoStepEnrolment {
  secret: string; uri: string; account: string; issuer: string;
  qr: { size: number; modules: string[] };
}
interface ImportPreview {
  digest: string;                                 // SHA-256 of the previewed archive
  created: string[]; updated: string[]; deleted: string[];   // config document names
  warnings: string[];                             // do not stop the import
}
interface PluginDraft {
  summary: string;
  requested_capabilities: { capability: string; reason: string }[];
  dependencies: { name: string; features: string[] }[];   // besides the SDK (allow-listed)
  capability_changes: { kept: string[]; removed: string[]; added: string[] } | null; // customisations
  warnings: string[];
  files: { path: string; content: string }[];
}
```

### Streamed assistant drafts

`POST /admin/assistant/stream` is a plain same-origin `fetch` (not an Inertia visit): JSON
body, session cookie, `X-XSRF-TOKEN` header, `Accept: application/x-ndjson`. Refusals
(permission, CSRF, invalid input, no provider) come first, as the usual JSON error report
`{ error: { code, message, fields? } }` with status 401/403/422 (an expired session is a
redirect, which the page reports as such). Otherwise the answer is `200`,
`Content-Type: application/x-ndjson; charset=utf-8`, `Cache-Control: no-store`: one JSON
event per line, in order, ending with exactly one `draft` or `error`:

```ts
type AssistantEvent =
  | { type: "round"; round: number }                    // a model turn started (1-based)
  | { type: "text"; text: string }                      // visible text, append to the last
  | { type: "tool"; name: string }                      // the model started submitting
  | { type: "rejected"; round: number; problems: number } // checks failed; it revises
  | { type: "draft"; draft: PluginDraft }
  | { type: "error"; code: string; message: string; fields: Record<string, string[]> };
```

Server-side failures carry the generic message only. Closing the request (the page's
Cancel button, or leaving the page) stops the generation on the server. Drafts are checked
with the plugin host's manifest validation before they are accepted.

`UiDocument` is the declarative interface a plugin returns instead of shipping JavaScript.
Its authoritative definition is the serde type of that name in the plugin crates; the
frontend renders it with one generic component and must treat every string in it as
untrusted text (never as HTML).

### Designer

The contract of the Page Designer's packages of work (`docs/design/page-designer.md`): the table, both compilers, the types, the proofs, the editor, the public parts for layout, basic kinds and media, and the server's part: saving, compiling, drawing data, sheets, site styles.

| What | Where | Held together by |
|---|---|---|
| Properties: values, bounds, CSS, kinds and areas that take them (`page` is the page itself); the limits of a design | `crates/corlith-design/properties.json` | read by both compilers |
| Expected CSS, refusals, whole designs, shared styles | `crates/corlith-design/samples/*.json` | `tests/golden.rs`, `src/design/compile/compile.test.ts` |
| Compilers | `crates/corlith-design/src`, `frontend/src/design/compile` | `tests/typescript.rs`: random designs through both |
| Types: stored design, new kinds, shown parts, page styles, site styles, commands, editor props | `frontend/src/types/design.ts` | `src/types/design.test.ts`: the same properties and kinds as the table |
| The canvas, layers, sheets by name, weights | `frontend/e2e/design-proofs.spec.ts` | Chromium, Firefox, WebKit; needs no running site |

**Stored** (`DesignedComposition`): `parts` as in "Compositions", plus the new kinds, and an optional `design` (`OwnDesign`, or `{ version, follow: true }` in a translation). Parts inside a part are always in
`parts`, `columns[].parts` or `items[].parts`. `design.parts` is keyed by part id; `styles` goes area → `base`, `at.<device>`, `hover`, `focus`, `active`, `selected`.

- **Units.** Numbers are whole. Lengths, ratios and values shown are thousandths (1500 is 1.5), percentages thousandths of a per cent (50000 is 50 %), angles thousandths of a degree, places on a map millionths of a degree. Times are
  milliseconds (`time`, `delay`, `each`, `plays_every`); a video's `start` and `end` are seconds.
- **Left out, not empty.** What is not set is left out; `null` in a design is refused. `off` is `true` or absent, never `false`.
- **Ids** are 1 to 32 of `a-z`, `0-9`, `_`, `-`. The ids of items (tabs, panels, slides, sides, pictures) and of parts are one namespace: each is there once. `__proto__` and `constructor` are valid, so keep what is stored by id in a
  `Map`; the compiler's `classes` have no prototype.
- **Text** is `DesignedRun`: a `Run` with the marks `underline`, `strike`, `raised`, `lowered` too, and `colour`, the name of a theme colour (`ColourToken`) drawn by a fixed class. Each only where the text format allows it.
- **Slides** beside one another: `across`, 1 to 6, and `across_on`, another number by device. **Accordion**: `strips` puts its panels beside one another, the open one wide and always one alone, each over its `picture` (a file, told to nobody: the title says it); `questions` writes schema.org's `FAQPage` into the markup. **Icon**: `draws` its lines, `when` it is `seen`, on `load`, on `hover` or with the `scroll`; `time`, `again` (each time it is seen) and `filled` `before` or `after`. **Listing**: the layout `ticker` moves its entries past in one line, takes no `pages`, and shows titles alone without `shows`.
- **Scrolling.** `scroll` of a part: `follows` while it passes through the window, `leaves` as it goes out at the top, down to a readable state (names in `drawings`), `strength` 1 to 3, `not_on`. **The page**: `reading_bar`, and `to_top`, `none`, `arrow`, `words` or `ring`; without one, the site's (`SiteStyles.to_top`), which pages without a design have too; `snaps` and `dots` for the boxes directly on it. `tilts` of a part leans it towards a mouse. **Video**: `corner` lets one of this site go on in a corner once it plays and is scrolled past (not with `opens_large`). **Tabs**: `ring` puts the titles, 8 at most, round what is open (not with `at_side` or `folds_on`).
- **Limits** are `limits` in `properties.json` (`docs/design/page-designer.md`, section 3.3), with `ms` or `bytes` in the names of those that have such a unit.

**What designed fields add to the twelve kinds** (left out when unset, and refused in other fields). `paragraph`: the area `first_letter`, no element but `::first-letter` of the paragraph (`pseudo` in `properties.json`), whose class is on the paragraph too; `drop` sets it beside the lines after it. `heading`: `link`. `list`: `icon`, the mark before every entry, with the area `icon`. `image`: `link`, `opens_large`, and `small`, another picture (`file`) on the device `on` and narrower ones (sent as `small` with `node` and the device's `max`, or not at all when the site has no such device); its entry in the design may have `loads`, `first` or `late` (sent in `look`). `code`: `file_name`, shown above it with the area `title`; `numbers`, of its lines, which are not copied with it; `copies`, a button that is there with scripts. A `box`, `group` or `columns` may have one `film` or `slideshow` among the layers of the plain `background` of its `self`; neither reaches CSS. `separator`: `text`, `icon`, with the areas `line` and `words`; its entry in the design may have a `pattern`, drawn along the line in the line's `text_colour`. A `box` and a `group` may have `edges`, shapes over the upper and lower edge, coloured and sized by the areas `edge_top` and `edge_bottom` (`text_colour`, `height`, `width`); without a colour they are the page's. The names of drawings are `drawings` in `properties.json`; no drawing reaches CSS.

**Sent to a public page.** `ShownPart` gains `look`: `class` for the part as a whole and `areas` for its other areas (class names, ready to use), `element`, `anchor`, `label`, `motion`, `scroll`, `behind` (pictures behind it). A
component puts `look.class` on its root element and `look.areas.<name>` on the element of that area, and nothing else of the look. The design itself, names in the structure list and conditions never leave the server.
A page with a design has `PageStyles`: `sheets` in link order (the site's, then one for each designed block, then the page's), linked after the theme's; `frame`, `hide_title`, `reading_bar`, `snaps`, `dots`, `to_top` and the page's own `class`. On a page over the whole width the boxes that are a `section` meet, without the gap other parts have between them, and the theme's own width for a page does not hold. `to_top` is `none` where the page wants no button, and is left out where nothing on the page but its blocks is designed: then the site's button counts, which every public page has as `layout.to_top`.

**Drawing the parts** (`CompositionView`, `components/parts/basic`). A page without a design fetches nothing more. `partsOf` (`late.ts`, called when a page is resolved) looks through the page's props for signs of a design (`look`, a part's `link`, a kind,
mark, colour or link only designed fields have) and fetches the chunks that draw it before the page is drawn. A page that shows pictures with `rendition_sizes`
fetches what writes `srcset`. The render service has all of it at hand (`atHand.ts`), and so has the canvas, where any part may be added at any time. The ordinary kinds are drawn by `drawPart` everywhere; `Dressed.tsx` puts the look on what it returns. Kinds few pages have are chunks of their own: `LATER` in `basic/index.tsx` names each kind's chunk and sheet, `prepare` in `chunk.ts` says which a page calls for, and each chunk exports `parts` by kind. The icons the parts' own buttons use are in `icons.tsx`, the others in `more-icons.ts`. The parts' own look, `styles/parts-basic.css`, is in the layer `corlith-look`, so a design's sheet wins; the server writes its link before the page's first element.
A kind without a component yet is drawn as the parts inside. `behind` is drawn behind every kind but lists, code and separators, which can hold nothing but what they are for; `x` and `y` are rounded to five per cent, since markup has no `style`. A layer of `behind` is a picture (`node`, `picture`), a `film` (with `not_on` as ranges of window widths, which the server makes from the devices as for `hide_on`) or a `slideshow` (with `nodes`). The server draws the first picture; with scripts it moves (`Moving.tsx`), with a button that stops it, and only when asked where the reader wants less motion. A `main` box is drawn as `div`: the page has its `main`.
Files are named by id and must be in the page's `media` (a video's `source.file`, `picture` and `captions`, a sound, a gallery's and a comparison's pictures). A film of another site is a link to its page there, and a map a list of places with links.

**One set for parts and packages.** `active/Carousel.tsx` (slides), `active/Clock.tsx` (countdown), `basic/Compared.tsx` (two pictures) and `basic/Viewer.tsx` (the large view) draw both the designer's parts and the nodes `slides`, `countdown`, `compare`, `gallery` and `pictures` of a package's document (`components/document/{SlidesView,CountdownView,CompareView,FloatingView}.tsx`, each a chunk; `document/late.ts` says which a page needs, and `prepareDocuments` fetches them before it is drawn). Their looks are in `styles/parts-shared.css`, linked by whichever of them is there, under `.composition--designed` or `.ui-parts`. A page without one of them fetches none of it.

**Parts that open, turn, slide or count** (`components/parts/active`: `holders.tsx` with tabs and slides, `accordion.tsx`, `asides.tsx`, `values.tsx`, `moments.tsx` and `chart.tsx`, each a chunk; `styles/parts-values.css` is the sheet of the last three, `styles/parts-active.css` that of the others). A listing (`live/listing.tsx`) is a chunk apart from the other parts of the site. The server draws what the browser draws, controls included, so nothing moves when scripts come; what must be otherwise without scripts is under `@media (scripting: none)` (all panels of tabs, both sides of a box, the row of slides scrolled, a countdown's moment, all words of a changing text). A panel at the side is a `<dialog popover>`: the browser opens it without scripts, `showModal` with them.
What a part does on one of the site's devices alone is a class, `<part>--on-<device>` (`lib/screens.ts`), and rules in the site's sheet, made for each device from `screens` in `properties.json`: tabs that fold, a menu behind a button, and how many slides stand beside one another (`part-carousel--on-<device>-<number>`), which the script reads from the page. `folds_on` is sent with the device's widths (`Screen`), since a folded title is another control. `over` of a countdown: its moment had passed when the page was made; a copy kept by a cache is put right by the browser's clock. What moves by itself has `Switch` and asks `LESS_MOTION` (`basic/switch.tsx`): use these for more of the kind. How full something is is written as classes (`part-filled-…`, to a tenth of a per cent), since markup has no `style`. On the canvas `drawing.canvas.opened` says which list of parts is shown; an element with `data-opens="<list>"` (-1: none) opens it when pressed, and selecting a part opens all it is in (`DesignActions.open`, `reveal`). What lies beside its part's root (the panel) has `data-inside`.

**Movement.** `motion` of a part: `name` is one of `drawings.motions` in `properties.json`, with a rule and `@keyframes` in `styles/motion.css`; it is sent with `not_on` as ranges. `lib/motion.ts` turns it into classes, times to the nearest tenth of a second and `each` to the nearest twentieth. `load` is played by the stylesheet alone; `seen`, and any part that stands still on a screen that is not one of a new site's, is played by `active/arrive.ts`, which makes only parts that are still below the window wait. Without the script, and where less motion is asked for, the part is simply there. An unknown name moves nothing. `scroll` is sent as `motion` is; its classes are played by the stylesheet alone, by scroll-driven animations (`animation-timeline`), so a browser without these leaves the part still, and so does a wish for less motion. They use `translate`, `scale` and `rotate`, never `transform`, which may be the look's. `arrive.ts` keeps a part still on a screen of the site's own making and starts icons that are drawn when `seen`. `components/PageAids.tsx` is the reading bar and the button to the top, in `styles/aids.css`: without scroll-driven animations there is no bar, and the button is always there. `snaps` and `dots` are for the boxes that lie directly on the page: the first is the stylesheet's (`scroll-snap-type: y proximity`, not where less motion is asked for), the second a chunk (`PageDots.tsx`) that reads the page once scripts run and names a box by its label or its first title. `tilts` of a part is sent as it is; `active/tilt.ts`, a chunk of its own, leans it towards a mouse. `corner` of a video of this site puts it in a corner of the window, in the browser's top layer, while it plays and its place is out of sight; its place keeps its height. Movement when pointed at is no field: `inspector/movements.ts` writes an ordinary look for the state `hover`.

**Class names.** `d-` and ten characters of the base-32 SHA-256 of the look's rules, one per area; `s-<name>` for a shared style of the site. Sheets are `/design-styles/site/<fingerprint>.css` and
`/design-styles/<revision>/<fingerprint>.css`, where the fingerprint is the first 16 hex digits of the sheet's SHA-256.

**Editor.** `Admin/Design/Edit` gets `DesignEditProps`, without the admin's menu (`DesignLayout`). `site_styles` is not called `site`, which every page has already. `text` has the marks and links the field's text
format allows. An empty `canvas.app` means the sheet the page itself links. Every change is a `Command`; applying one gives its reverse. Components drawn on the canvas are the public page's own and are in a frame: they
use their element's document, never the global `document` or `window`, and test nodes by `nodeType`, never by `instanceof`; ESLint refuses both in the files it lists for this (`eslint.config.js`; add yours).

*Saving* (`frontend/src/design/save`, `crates/corlith-admin/src/design.rs`). JSON with the CSRF token; only the named field is sent, and it is merged on the server, so the title and other fields are never touched.

| Request | Body | Answer |
|---|---|---|
| `POST /admin/content/{type}/{id}/design/working-copy` | `{ field, value, revision_id, keep?, saved_at }` | `{ saved_at, conflict }`. `saved_at` is when the draft was saved that this window has seen last (`draft_saved_at` of the page, then of each answer; `null` for none): when another window has saved it since, nothing is written, and 422 names `saved_at`. The same draft sent again is taken. The account's one working copy of the item, shared with the content form: what was changed there stays, and what someone else saved since is taken over where this account changed nothing. A copy equal to the item is deleted, unless `keep` is `true` (a preview shows the copy) |
| `GET …/design/working-copy?field=` | | `{ value, saved_at }`: the account's draft of the field as it is now, for a window whose own was refused on `saved_at`; the field itself, and `null`, when there is none. 404 as for the editor |
| `POST …/design/working-copy/discard` | `{ field, saved_at }` | `{ discarded, draft_saved_at }`: the design leaves the copy, unless another window has saved it since; `draft_saved_at` is that of what is left, or `null` |
| `POST /admin/content/{type}/{id}/design` | `{ field, value, revision_id, published }` | `{ revision_id, published, saved_at }`. A newer revision is an error on `revision_id`; a translation stays marked as it was, outdated or current |
| `POST /admin/design/site-styles` | `{ value, before }`, both `SiteStyles`; needs `design.site.administer` | `{ saved_at }`. 409 when the stored site styles are not equal to `before`. Reasons are on `fields`. Only `site/backend.ts` knows this request |
| `GET /admin/design/starters`, `GET …/{id}` (admin access) | | `{ starters: About[] }`; one as `{ about, value, files }`. `About` is `{ id, for: "section" \| "page" \| "default", name, category, saved_at }`; a "default" is the usual look a new part of its kind begins with |
| `POST /admin/design/starters` (`design.starters`) | `{ for, name, category, value }` | the `About`. Checked as a page is, and it may name no file its author may not see |
| `POST /admin/design/starters/{id}`, `POST …/{id}/delete` (`design.starters`) | `{ name, category }`; nothing | the `About`; `{ removed }` |
| `GET /admin/design/survey` (`design.site.administer`) | | `{ pages, kinds: Record<kind or plugin/piece, { parts, pages, places }>, broken, problems: { place, wrong[] }[] }`. It reads every page, so it is asked for only on request; `corlith design check` says the same |
| `POST /admin/design/prefs` (admin access) | `{ prefs }` | `{ saved_at }`: how the account likes the editor. It comes back as the prop `prefs` |
| `GET …/design/revisions?field=` | | `{ revisions: { id, created_at, author, message, current, pending }[] }`, the newest first, only those the person may see; `current` is the live one, `pending` the one waiting behind it. 404 as for the editor |
| `GET …/design/revisions/{revision}?field=` | | `{ value, followed }` as in `DesignEditProps`: the field as that revision has it, in the present version of the design. 404 for what the person may not see |
| `POST /admin/content/{type}/{id}/design/render` (update access to the item) | `{ field, parts }`, at most 60 parts | `{ parts: Record<id, ShownLive>, later: string[], sheets: string[] }`: what the live parts among them show **a visitor who is not signed in** (whoever asks), for the canvas; a part left out shows nothing, except those in `later`, which are to be asked for again (one request does no more than one page may show); as often as an account may save drafts, else 422 names `parts`; `sheets`: those of designed items among it. Nothing is stored |

Other errors are on `fields.<name>`. Without `design.use` a save or a draft that changes more than content is refused, and a design of a newer version is never replaced; nor is one kept whose sheet cannot be compiled. All requests are behind `DesignBackend`; `Saver` decides when: 3 s
after the last change, at least every 20 s, one at a time; unreachable: again after 5, 15, 30, 60 s and when the window gets the focus; signed out: when the window gets the focus; refused: at the next change.

*The way in.* A field of type `composition` with one value and the setting `design: true` ("Pages can be designed" on the content type's form; off unless turned on) can be designed. `composition[field].design` of the content
form says so, and the form then has "Design this page" (`DesignedField.tsx`): what was typed is kept in the working copy first. Once a value has a design, or parts only designed pages have, the form shows the button in the place
of the composer, which knows no designs and would leave them out. `design.use`, `design.overlay` and `design.site.administer` are held by administrators alone until a role is given them; without `design.use` the designer opens for
words, pictures and links.

*The store* (`frontend/src/design/store`). `DesignStore` holds the page outside React as a `Map` from id to `PartNode { part, parent, slot, slots }`: `part` has empty lists where parts go, `slots` has one list of ids for each column
or item. Documents are never changed in place, so an unchanged part is the same object. Everything goes through `store.run(command, options)`, which gives `{ done: true }` or `{ done: false, reason }`; `actions.run` also says why.

- `insert { place, parts, design }`, `move { ids, to }`, `remove { ids }`. `move.to.index` counts the parts that stay: the place in the list once `ids` are taken out. Ids inside other ids of the list are left out, and the rest go in the
  order of the page.
- `set_content { id, part }` sets what a part says. Its kind and id must be the same and parts inside `part` are ignored: they stay where they are, matched by the item's id, for columns by position. An item or column that is left out must be empty.
- `set_style { target, values }`, `set_part { id, values }`, `set_page { values }`: `null` takes a value away. `store.target(area)` is the target for the selected part, device and state.
- `set_off { off }` is "Show without design": the looks are kept and not drawn.
- `together { name, commands }` is one step. A command that fails leaves nothing behind.
- Reasons: `missing`, `inside_itself`, `holds_nothing`, `too_deep`, `too_many`, `id_taken`, `other_part`, `holds_parts`, `follows` (a translation showing the original's design), `content_only`.
- `options`: `name` (for the history; give it words in `words.ts`), `gesture` (all changes of one setting with the same one are one step, however slow; give each drag its own), `joins: false`, `select`.
  `store.closeStep()` ends a step. `store.undos` and `store.redos` are the history, oldest first, each with `name`, `about` and `at`.
- `store.value()` is the form to save, always with the same bytes for the same page. `store.part(id)` is one part with all in it; `store.ids()` makes new ids.

*Selectors* (`hooks.ts`): `useDesign(state => …)` for one piece of `{ doc, selected, head, editing, device, state, moving, version }`; `usePart(id)` and `usePartDesign(id)`, drawn again only when that part or its look changes;
`useIsEditing(id)`; `useDesignStore()` in handlers. `places.ts` answers where parts can go (`placesFor`, `stepPlace`, `placeAfter`), `commands.ts` why not (`placeProblem`), and `lookAt(stylesOf(doc, part, area), { state, device })` is what is set
for one device and state alone; `originOf` of the inspector says what comes from elsewhere.

*Actions* (`move/actions.ts`, `useDesignActions()`): what keys, menus, buttons and drags all call, and what says it in the one live region: `add`, `addHere`, `move`, `nudge`, `remove`, `duplicate`, `moveItem`, `undo`, `redo`, `choose`, `toggle`,
`say`. A new way to do something calls these and has no announcement of its own. A panel registers `actions.onFocus(region, focus)` with `bar`, `left`, `canvas`, `right` or `foot`, which F6 uses.

*The settings* (`frontend/src/design/inspector`, `controls`). Nothing there lists properties: groups, kinds, areas, bounds, units and choices are read from `properties.json`, and `ValueControl` draws a control for any type of value the
table has. A new property needs three things, and `controls.test.tsx` names what is missing:

- Words in `design_inspector.ftl`: `admin-design-prop-<name>`, `admin-design-choice-<name>` (or `-<property>-<name>` where the word depends on the property), `admin-design-field-<name>`, `admin-design-area-<name>`, `admin-design-settings-<name>`.
- Where it stands (`groups.ts`): `firstOf` is the few settings in sight at once, for each kind; `isSeldom` puts one behind "More settings" of its group. Without an entry it is in its group.
- A usual range or start in `amounts.ts`, where the table's bounds are far wider than anyone uses.

`originOf(property, styles, target, devices, shared)` tells where a value comes from: `here`, `elsewhere` (with its device, state or shared style) or `theme`. Only what is `here` can be put back there. A control that is dragged gives its
`gesture`, and `onDone` ends the step. `useSurroundings()` has the site's names, the theme's colours as they are drawn, and the pictures on the page. What a part says is a list of fields for each kind in `content.ts`;
`Fields.tsx` draws them, and those that are lists (pictures, places, rows) are in `lists.tsx`. With several parts selected the settings are those all of them take, set in one step (`SEVERAL_LOOKS`); `mixed` is a value that is not the same for all.

*Small screens* (`QuickBar.tsx`, `design__body--small`). Below 896 pixels the page has the window. One panel is open at a time, beside the page or, below 640, under it, and none at first; what is done to the selected part (write, up, down, settings) are buttons under the page. A setting that is asked for (`showSettings`, `focus`) opens its panel (`DesignActions.onOpen`). The page is drawn for the site's screen that fits the window, so looks set there are for that screen. Everything is there but dragging out of the add list; the panel says so.

*Choosing* (`frontend/src/design/library`). `FileField`, `IconField` and `NameField` choose a file, an icon, and a listing, menu, set of terms or field. `pages.ts` alone asks the server: it reads one prop of the admin page that lists them, with that page's
own permission, so there are no addresses for it. Who may not see the page types the name, or brings in a file. Every icon needs `admin-design-icon-<name>`, and units, named sizes and screens need their words too (`controls.test.tsx`).

*Site styles* (`frontend/src/design/site`). `SiteStore` holds them apart from the page, with an undo of their own; `LiveSite` draws them on the canvas as custom properties (`--corlith-<scale>-<name>`, `--corlith-colour-<name>`) and `.s-<name>`
while they are changed. Element defaults and changed devices are seen after saving and opening the designer again.

*Kept sections, pages and usual looks* (`frontend/src/design/own`, `crates/corlith-kernel/src/design/starters.rs`). They go in and out through the reader of the clipboard, so a file from another site is checked exactly like a paste. A file holds one or up to 100. `SiteStyles.parts_off` names the kinds the list of parts no longer offers; pages that have them keep them.

A form that makes an item may send `design` with the name of a composition field: the item is made as the form says, and the answer leads to its designer.

*Without a site* (`frontend/src/design/demo`, `frontend/src/design/trial.ts`). `npm run build:demo` builds the designer with one page for visitors who have no account, as static files in `public/demo`. `useTrial()` is `null` in a site's designer; in the demo it holds what
takes the place of Publish, saving and uploads, so anything new that needs a site must ask it. Three things keep the demo from the network, each enough by itself: `shutOff` replaces `fetch` and its like before the designer starts and answers from the page (`answers.ts`), the policy (`policy.ts`) allows
its own folder alone, and Inertia has no client and may not leave. A new request of the designer is refused there until `answers.ts` answers it. Host it with the policy as a header (`demoPolicy`), as `e2e/design-demo/site.ts` does.

*Tools* (`frontend/src/design/{add,structure,finder,history,clipboard,problems,prefs}`).

- **Clipboard.** Copied parts are text: `{ corlith: "parts", version: 1, site, parts, design }`; a copied look is `{ corlith: "look", version: 1, site, look }`. `PartReader` reads them by the rules of each kind and writes every value anew, so a new kind or
  setting must be added there or a paste leaves it out. Markup is read by `readMarkup` in a document that never runs and is never inserted. A `Report` counts what was left out, which is said and shown. What only the other site has
  (files, items, listings, menus, terms) becomes an empty box named after it; a part whose conditions cannot be read is left out, never shown to everybody.
- **Saved versions** are asked for in `history/revisions.ts` alone (`VersionSource`). A version is brought back by `restoreCommand`, one step that undo reverses to the byte.
- **Problems.** `problems/rules.ts` has one entry per rule with its weight and its two messages; `contrast.ts` measures the canvas as the browser drew it.
- **Ready-made pages and sections.** `starters/{pages,list}.ts` name them, `sections.ts` writes them through `Maker`: every word by a message, as `m.t` (must go), `m.claim` (a visitor would believe it: a quote, a promise), `m.ready` (may stay) or
  `m.number()` (`00`; no counters, ratings or dates, whose numbers would look like facts). `StarterDesk` puts one in as one step of undo, in the page's own language, with anchors that are free; a page brings its settings only where it is the whole
  page, and takes the place of others only when that was chosen. The drawings go through the ordinary upload, where the same content of the same person is one file. `examples.ts` lists what is left, by sentence and by the drawing's file name
  (`corlith-example-…`); "Publish" shows the list and may go on. A new section needs nothing but its function, its line in `list.ts` and its words: `starters.test.ts` holds each to this, `e2e/design-starters.spec.ts` to width, dark and axe.
- **Preferences** (`PrefsStore`) are kept for each account in the browser's storage; replace `browserPlace` once the server keeps them.
- **Hidden while editing** (`HiddenParts`) is a sheet of the canvas, never a change of the page.

*For the next packages.* `Edit.tsx` puts these together; replace the stand-ins there.

- **Round the page.** `canvas.round` (`PageRound`) is what a visitor who is not signed in is sent beside the page: `layout`, the type's label, the byline and the date. `Shell` draws it with `SiteFrame` and `ItemHead`, the components of the public page, so both are changed in one place; `e2e/design.spec.ts` holds every part of the canvas to its place on the public page.
- **Parts on the canvas.** `RealPart` (`canvas/draw.tsx`) draws the kinds of `components/parts/basic`, `active` and `live` with those components, given what `shownPart` (`canvas/shown.ts`) makes of a stored part. Live kinds come from `LiveParts` (`canvas/live.ts`), which asks the server for several at once, at most once a second, and stand as a named card (`OtherPart`) while they are asked for or when visitors see nothing.
  In a component, `drawing.canvas` is set on the canvas alone: put `root` (it has the mark) on the outermost element, draw runs with `drawing.Runs`, and start, open or close nothing. Files come from `canvas.files`
  of the props; files brought in or listed since are passed to `remember` (`library/pages.ts`), which tells the canvas; one it is not told of is drawn without its size, and a film as a card.
- **WP3, WP4.** The canvas draws every part through one component, `draw` of `Canvas` (`DrawPart`). It gets `part` without the parts inside, `look` as a public page does, `slots` (the parts inside, ready drawn, one for each
  column or item), `mark` (attributes for the outermost element: how a part is found and measured, so every part needs exactly one such element) and `words(index)`, which stands where text `index` does while it is edited. Lists of parts must be
  the direct parent of their parts; of tabs, panels and sides the one that was opened is shown (`opened`).
- For dragging: `dragParts` over the canvas and `followPointer` for the rest; `DropTargets` holds the canvas. After a drag the browser still sends a click: ask `wasDragged(document)`.
- **The add list** offers what `add/make.ts` can make and `DRAWN` (`components/parts/drawn.ts`) says visitors are shown; `parts/live/live.test.tsx` fails when that list and the drawing differ, so a kind is added there with its drawing. A kind that needs a choice first is in `ASKED` of `inspector/content.ts` with the fields that are asked, `unansweredPart` is how it begins and `unanswered` says what is still missing;
  `AskDialog` draws those fields with the settings' own controls.
- The class of a part's area is `l-<area>-<id>` on the canvas, where a look is one entry of a constructed sheet (`LiveLooks`). Class names of the public page are the compiler's.

**On the server** (`corlith_kernel::design`). For the editor's routes; every function takes the `AppContext` and the `Principal` who asks, and decides access itself:

| Function | What it does |
|---|---|
| `read(ctx, principal, id: Uuid, field: &Identifier) -> Result<Edited>` | Field `field` of an item or translation. `Edited { item, subtype, revision_id, value, newer, followed: Option<OwnDesign>, may: May { design, overlay } }`: the latest version with the fields the person may see; `value` as stored (an empty composition when there is none); `newer` when a newer Corlith wrote the design, which nothing can then be saved over; `followed`, the original's design when a translation follows it. Not found when the item or field is not theirs to see, or the field takes no design or many values |
| `save(ctx, principal, id, field, expected: Uuid, value: Value, published: Option<bool>) -> Result<Entity>` | Only that field changes, through the ordinary update: permissions, hooks, stages, revisions. `expected` is `Edited::revision_id`; `Error::Conflict` when there is a newer revision. Problems are keyed `fields.<field>`; a translation stays outdated or current |
| `Edited::check(principal, field, sent: &Value) -> Result<()>` | The rules of every save, for a draft that is kept without being saved |
| `read_revision(ctx, principal, id, field, revision: Uuid) -> Result<(Value, Option<OwnDesign>)>` | The field as a saved version has it, in the present form of a design, and the original's design when it follows it |
| `compile_draft(ctx, principal, id, field, value: &Value) -> Result<CompiledDraft>` | The unsaved value as visitors would get it, with the site's devices: `CompiledDraft { css, fingerprint, page, classes }`. Stores nothing; what cannot be compiled is a problem keyed `fields.<field>` |
| `site::styles(ctx) -> SiteStyles`, `site::save(ctx, actor: &Actor, before: SiteStyles, styles: SiteStyles) -> Result<SiteStyles>` | The `design.site` document; `save` needs `design.site.administer`, writes over `before` only (`Error::Conflict`), checks every value and is audited (`design.site.update`). Problems are keyed by list and name (`colours.brand`, `devices.phone`) |

`versions::may_replace` and `content_only` are not the caller's to run: `design::check_change` runs on `entity.validate`, so on every way an item is saved. Without `design.use` only content changes; without
`design.overlay` nothing is newly fixed, sticky or stacked. The editor's preview of a page needs no function of its own: a page drawn as a preview (`display::is_preview`) links its sheet at `/design-styles/draft/<random>.css`, kept ten minutes.

**What visitors get.** A composition node is `{ kind: "composition", parts, styles? }`; `styles` is `{ sheets, frame, hide_title, reading_bar, to_top?, class? }` and is there when a design is shown. `page_styles` (`PageStyles`) is a prop of the public pages and
the preview, left out when nothing on the page has a design: the sheets of the zones' pieces (`layout` or `theme.pieces`), listed items and the page, the site's first. The kernel adds it to every page whose kind shows themes' stylesheets, from the page's other props (`SharedProps::derived`); no page sets it itself. Parts of a designed composition have `part`, `look?` and the keys of their kind; media and embeds have a
`node`, as in every tree; a link is `{ href, new_tab?, rel? }`, an item's by id (`/content/<id>`, which redirects to its address). Live kinds (`listing`, `menu`, `terms`, `search`, `trail`, `site`, `item`, `piece`) are filled in on the server at the end of rendering, for the viewer of the page (`corlith_kernel::design::live`, types `ShownLive`), and drawn by `components/parts/live`:

- What was chosen is sent on (`layout`, `across`, `shows`, `pages`, `empty`; `marked`, `button_on`, `down`; `between`, `icon`), with what there is to show: a listing's `found` (entries, their trees, files, addresses), a menu's `label`, `terms`, the search page's address, the site's `text`, the item's `text`, `datetime` or `found`.
- A menu's links and the way to the page are taken from the page's `layout` (`useRound`), the logo from the theme.
- A part with nothing to show the viewer (the listing is gone, the field is not theirs to see) is not sent. A fault does the same, is logged, and keeps the page out of the cache. What each part was made of becomes a cache tag of the page.
- A listing with `pages` shows later pages at `?list=<which>.<page>`, `which` counting the page's listings from 1. Any other spelling is the page itself. `numbered` shows that page, `more` everything up to it (at most 50 entries). While an access hook decides about each row there are no such pages; `rest` leads to the listing's own page.
- An entry whose presentation has no text, in a listing that shows `text` (cards do unless told otherwise), has `words`: the first 180 characters of the first long text, formatted text or composition its own page shows this viewer.
- An item inside a listing shows no live parts of its own. One item shows at most 60, a set of terms at most 200 terms.
- `button_on` puts a menu behind a button on that screen and smaller ones: the links are sent twice, in a list and in a `<details>`, and the site's sheet shows one of them, so it works without scripts.
- `piece` goes through `PieceSource` (`corlith_kernel::design::pieces`), which has no pieces before interface 0.3 is joined: visitors are sent none, and `offered` names none.
In item values (`entity.fields`, the web API, listings) a composition is `{ parts }` without its design and without the parts it keeps back; who may edit the item gets the stored value from the web API.
`frame` `full_width` takes the site's width limit and side areas away, `blank` also its header, footer and areas; `hide_title` hides the title, its line and the breadcrumbs; `class` is on `main`. Account pages ignore all of it. A designed field is shown without its label.

- **Conditions** are not decided yet: a part with one, and what is inside it, is shown to nobody but those who edit it (`design::render`, `shown_to_anyone`). In a translation that follows, the original's conditions count, for the part and for whatever the original has it in.
- **Site classes.** `s-element-heading`, `-text` (paragraphs, lists, quotes), `-button`, `-image` come in `look.class` before a part's own. `s-element-link` and `s-element-field` have no part: a component puts them on links in text and on form fields.
- **Layers.** Corlith's stylesheets and a theme's are in `@layer corlith-look`, the protections in `@layer corlith-protect`, which comes first; a design's sheets are in none. A new stylesheet of the frontend (`parts-*.css`, `motion.css`) puts its rules in `corlith-look`, or no design can change them.
