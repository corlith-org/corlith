# Twenty-first-pass security review — 2026-12-17

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `6d287ff` with `git show`, `git diff 192c5fb..6d287ff`, `git log` and `git grep`. The reviewer wrote none of this code.

**Scope.** `192c5fb..6d287ff`: commits `1e3671d`, `6322635`, `605c650`, `c0008d2` and `49cd174`, merged as `6d287ff`.

1. **Web API language selection and translations as sub-resources:**
   - `kernel/src/api/language.rs` and `api/translations.rs`;
   - the `api/handlers.rs` changes (`localize`, `languages_of`, `viewable`, `resolve_path`);
   - `api/mod.rs` (`gate`, `finish`);
   - `corlith-api` (`cors`, `input::TranslationBody`, `query`, `operations`);
   - `paths/resolve.rs` (`alias_for_visit`, `redirect_location`).
2. **Account mail language:** `kernel/src/mail.rs` (`MailLanguages`) and `corlith-mail/src/notifier.rs` (`AccountRequest::language`, `AccountFlows::messages`).
3. **Card translations:**
   - `kernel/src/cards.rs` (`version_in`, `save_translation`, `write_translation`, `delete_translation`, `sweep`);
   - `admin/src/cards.rs` (`?language=`, the DELETE routes);
   - the frontend card form.
4. **Tests:** `kernel/tests/api_languages.rs`, `mail_languages.rs` and `card_translations.rs`, and the changes to `api.rs`, `mail.rs`, `cards.rs` and `fourteenth_review.rs`.
5. **Documentation:** `docs/ARCHITECTURE.md`, `docs/guide/web-api.md`, `docs/ROADMAP.md` and the OpenAPI text.

Line numbers are at `6d287ff`. Paths are relative to `crates/` unless they start with `docs/` or `frontend/`. The twentieth review's L1–L11 are being fixed elsewhere and are not repeated here.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, database or load behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

No commit message in the range records a mutation run for any `attack_…` test (`docs/AGENTS.md` rule 11). I could not check this either way.

---

## Summary

**Reads hold.** No read path shows a translation the caller may not view: not its title, its values, its published state, or whether it is outdated. I checked:

- a single item (`?language=` or `Accept-Language`);
- item lists, `expand`, the listings endpoint and search;
- `paths/resolve`, including language-slot aliases and redirects;
- `GET …/translations` and `GET …/translations/{language}`;
- the `languages` member, which is computed for the caller in `present` and so covers every path that builds item JSON.

The `language` parameter refuses an unknown language and a disabled one with the same `invalid_query`, and never echoes the value. CORS `PUT` carries no credentials, and a cookie-authenticated `PUT` or `DELETE` goes through the CSRF check (`api/auth.rs:150-163`). Cursors are bound to the language. `Vary` and `no-store` hold.

**Writes leak existence.** Two doors tell a caller with `admin.access` whether a translation they may not view exists. One is the status `PUT …/translations/{language}` answers (M1). The other is the `source_language` member of an add (M2). Both contradict the module's, the guide's and the OpenAPI's statement: "a translation you may not view answers like one that does not exist". They disclose existence only, never content.

**Mail holds.** The recipient's stored language is read inside the job. A requester can choose only among enabled languages, and only the wording. The request path does the same work whatever the address.

**Card translations hold at the invariant.** Consent, audiences, public state and field access are decided on the card, and a translation only supplies the name and per-language values. Others cannot rename a translation. Deletion is in the card's delete, and the sweep cannot orphan a translation.

**Counts (new findings): 0 High, 0 Medium, 2 Low-Medium (M1, M2), 1 Low (M3, suspected), 5 Info (M4–M8).**

---

## Part 1 — what was checked and holds

| Area | Verdict | Evidence (`6d287ff`) |
|---|---|---|
| Language decision and its bounds | **Holds** | `api/language.rs:38-118`. The parameter is matched only against `settings.enabled()`, after `code::parse`. Unknown, disabled, empty, repeated and CRLF values all give the same `kernel-api-language-unknown` or `given-once` message, which never contains the value (unit test `:166-200`). `Accept-Language` goes through `from_accept_language`, which returns `None` above 512 bytes *before* splitting and takes at most 16 ranges (`language/resolve.rs:138-145`). The refusal is answered before authentication and rate limiting, so it costs nothing to send. |
| `Vary`, `Content-Language`, `no-store` | **Holds** | `api/mod.rs:394-420`: `no-store` unless set, and `Vary: Authorization, Cookie, Origin` (plus `Accept-Language` when the header was consulted, including when it named nothing). Parameter and URL-prefix decisions vary by URL. `Content-Language` comes from a configured code. Wording issue: M6. |
| Cursors | **Holds** | `handlers.rs` `prepare` normalises the query to exactly one `language=<decided>` pair before every operation. List, search and listing fingerprints cover it (`query.rs` unit test `a_cursor_is_bound_to_its_language`). `language` is now a reserved listing key (`corlith-listing/src/lib.rs:81-83`). |
| Items shown in the language | **Holds** | `translation.rs:381-433` `shown`: translations of enabled languages only, `allows(View)` on the translation (which requires the original: `access.rs:1090-1100`), then `completed`, which re-checks the original and cuts fields by one decision (E1). `localize` keeps the original's id. `present` restricts on the *original* raw row and computes `editable` there. `handlers.rs:719-767` `languages_of`: the original's language plus translations of enabled languages the caller may view. It is built in `present`, which serves get, list, `expand` (`:848`) and listing items (`:1047`). Search builds no item JSON. |
| A translation's own id | **Holds** | `handlers.rs:575-592` `viewable` refuses `is_translation()`. `changeable`, update, delete, move and revisions all go through it. `translations::item` uses it too, so `/items/{translation}/translations` is not found. |
| Sub-resource reads | **Holds** | `translations.rs:172-223` (list: `allows(View)` per row) and `:226-234` (GET: `visible_translation`, then `shown`, which runs `load(View)`). The disabled-language nuance is M5. |
| `If-Match` and lost updates | **Holds** | `translations.rs:444-477`. The ETag is the translation's own revision, not the item's, and is compared with the translation's revision (the latest one for a staged type) and again inside `update_moving`. Two translators cannot overwrite each other. A usability edge on staged types is M4. |
| Idempotency keys | **Holds** | `translations.rs:318-334`. The key is per credential (`credential_key`) and per user, under its own `translation:` namespace. The digest covers type, item, language and body, so reusing a key for another item or language is a mismatch. `replay` (`:394-412`) re-checks `translation_of == original` and view. A replay is never another caller's answer. |
| Scope, `translate_own`, publish rule, stages | **Holds** | `may_write` (`admin.access`) runs first, and the principal is the token-narrowed one. `create_translation` (`access.rs:1347-1402`): view of the original, then `Update` or `can_translate(…, original.owner_id, language)`, so "own" means the original's owner on add, change and delete (`allows_version`). Only an item editor may publish a translation of an unpublished item. A staged add with `published: true` is refused unless a move is given (`stages/items.rs:763-765`), and the API refuses a move on add. A staged change may not flip `published` (`translations.rs:457-466`). |
| Shared and hidden fields | **Holds** | `TranslationBody` has `deny_unknown_fields`, and `known_fields` refuses names the subtype lacks. `offered_fields` uses `display.offer` on the translation, which offers per-language fields only (`display.rs:798-804`). A named shared, hidden or null field is 422 by name, on add and on change. |
| Own language, unknown language | **Holds** | `translation::add` refuses the original's language (422) and unknown codes. `path_language` gives 404 for unconfigured codes. |
| CORS `PUT` | **Holds** | `corlith-api/src/cors.rs:1-18`: listed origins only, never `Allow-Credentials`, so cross-origin calls carry a token, never the cookie. Cookie writes of any non-GET/HEAD method need the XSRF token (`api/auth.rs:150-163`). `accept-language` in the allowed headers changes nothing, since it is safelisted. |
| Path resolution per language | **Holds** | `paths/resolve.rs:270-331` is a faithful extraction of the page code. A language-slot alias the caller may not view is `Hidden` → 404. Redirects keep the F9 slot check, the routed check and the view check. One namespace across slots (`store::taken`) means a path cannot be both a hidden slot alias and a site-wide alias, so changing `?language=` gives no differential. |
| Mail: existence and injection | **Holds** | The recipient's stored choice is read only in the job (`notifier.rs:509`), never on the request path. `AccountRequest::new` records `current_language()` (a resolved language, not a header), filtered by `language_shape` when queued and again when run (`[a-z0-9-]`, ≤ 35 characters). `MailLanguages::messages` (`mail.rs:196-226`) accepts only enabled codes and falls back to the site language. A catalogue build failure falls back to English, so a bad value never kills a job. The deduplication key ignores the language. The payload gains only the code. Markers and subject checks are in the template builder and `MessageBuilder`, which do not depend on the language, and per-language overrides pass the same `forbidden_char` and subject checks. |
| Card consent and audiences in every language | **Holds** | `cards.rs:807-823`: `visible_fields` and consent are computed on the *card*, then `version_in` supplies values, then the same retain. `is_public` is decided on the card, so a card turned off shows in no language and has no byline (`bylines:931-962`). A translation row's id is not a card (`stored` requires the link). |
| Card writes by others | **Holds** | `save_translation` (`cards.rs:1252-1311`) goes through `run_account_action` (takeover rule, step-up, audit intent with language and field *names*, result with ids only). `write_translation:1341` refuses a rename by others, also on a new translation (the name must equal the card's). Shared fields are 422 (`:1326-1332`). Hidden fields keep stored values. `as_author` applies. |
| Card translation storage | **Holds** | Only `CardService::entities` writes it, and it derives the card from the account's link, so it cannot attach to another account's card. Revisions are pruned in the same transaction (`SaveStep` → `prune_revisions` on the translation's id), so growth is at most languages × `KEPT_REVISIONS`. There is a unique `(translation_of, language)` index (`corlith-entity/src/schema.rs:185-194`). The entity service deletes translations with their original (`service.rs:743-746`), so account deletion and the sweep take them. The sweep's `translation_of IS NULL` (`cards.rs:1575-1576`) skips only rows whose card is linked or will be swept with them. |
| Generic paths and cards | **Holds** | `generic_entry_points_refuse_cards` now covers `translation::add`, `create_translation`, `shown`, `overview`, generic `allows` (view, update, delete), `entities.delete` and the plugin host. Cards are not in `SEARCHED_TYPES`. The page cache keys every page by language (`pages.rs:273-291`), and translation writes call `forget(card)` and, for a public card, move the epoch. |
| Admin card form | **Holds** | `admin/src/cards.rs:58-80`: `?language=` must name a configured language other than the card's, and only with a saved card (else 404). The redirect target is rebuilt from the validated code. A DELETE without `?language=` never deletes the card. Others need `user.administer` and then the gate. Shared fields are silently held to stored values by the admin form (`content.rs:157-176`, the admin convention); the kernel 422 applies to direct callers. |

---

## Part 2 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| M1 | `PUT …/translations/{language}` answers 404 for an existing translation the caller may not view, and 403 or 201 for none | Low-Medium | confirmed by reading |
| M2 | `source_language` on an add is checked against stored translations regardless of visibility, before the permission check | Low-Medium | confirmed by reading (admin door: suspected) |
| M3 | Per-item query amplification: `localize` + `languages_of` + bylines run for every item and expansion, for anonymous callers | Low | suspected |
| M4 | A staged translation's `ETag` names the live revision, but `If-Match` must name the latest | Info | suspected |
| M5 | Configured-but-disabled languages are distinguishable through the translation sub-resource, and its list includes disabled-language translations that `languages` omits | Info | confirmed by reading |
| M6 | `Content-Language` names the requested language even when the original or a fallback is shown, and the OpenAPI text states the wrong precedence | Info | confirmed by reading |
| M7 | Card fallback walks past the card's own language; content stops there | Info | confirmed by reading |
| M8 | Request-path notices follow the *acting* request's language when the recipient made no choice | Info | confirmed by reading |

### M1 (Low-Medium; confirmed by reading). `PUT` tells a hidden translation from a missing one

**What.**

- `api/translations.rs:249-267` `put` reads `existing = translation::translation_in(…)` *as stored*.
- With no `Idempotency-Key`, `Some(stored)` goes to `change`, whose first check is `allows(View)` → **404** (`:425-432`).
- `None` goes to `add` → `translation::add` → `create_translation`. For a caller who may not add in that language, that is `AccessDenied` → **403** "kernel-access-refused-translate" (`access.rs:1374-1394`). For a caller who may add, it is **201**.
- With an `Idempotency-Key` and no `If-Match`, `add` answers a hidden existing translation with 404 (`:335-349`) and a missing one with 403 or 201. Same oracle.

The module comment (`translations.rs:12-15`), the guide ("A translation you may not view answers like one that does not exist", `docs/guide/web-api.md`) and `ARCHITECTURE.md` all claim otherwise.

**Attack.**

1. A French translator holds `admin.access` and `language.fr.translate`. They view a published story and want to know whether an embargoed German version is being prepared.
2. They send `PUT /api/v1/types/story/items/{id}/translations/de` with `{"title":"x"}` and no headers.
3. 404 means an unpublished German translation exists. 403 means none does, and nothing is written in either case.
4. Repeated over all items and languages, this maps the editorial pipeline: which items are being translated, and into what. Readers without `admin.access` are stopped earlier by `may_write` (403 in both cases).

**Invariant a fix should establish.** For a caller who may not view the stored translation, `PUT` answers exactly as it would if the slot were empty *and the caller could not add one*. Concretely:

- decide "may this caller add in `language`?" (`can_translate` or `Update` on the original) before looking at the stored row;
- answer a hidden occupied slot with that same 403 when the caller may not add;
- when the caller *could* add, existence is unavoidable, because the slot is unique. Answer it with the same 403 or 409 body whether the hidden row is pending, unpublished or in review, and say so in the docs. Alternatively, let a holder of `translate_*` for a language view that language's unpublished translations, which removes the case.

Add a test: a translator without `de` rights gets byte-identical answers for a hidden German translation and for no German translation. A second test should do the same with an `Idempotency-Key`.

### M2 (Low-Medium; confirmed by reading for the API). `source_language` is an existence probe

**What.**

- `language/translation.rs:786-794` (`add`) refuses a `source` that is neither the original's language nor a language with a *stored* translation: `translation_in(…).is_none()` → 422 `kernel-language-bad-source`.
- This runs **before** `create_translation` (`:797`), so before the caller's permission check, and without asking whether the caller may view that source translation.
- The API passes `TranslationBody::source_language` straight through (`api/translations.rs:350-361`).

**Attack.**

1. Any caller with `admin.access` who may view a published item sends `PUT …/translations/<L>` for a language `L` with no translation, with `{"title":"x","source_language":"fr"}`.
2. 422 `source` means there is no French translation. 403 (cannot add `L`) or 201 (can add) means one exists, published or not.
3. A caller who may add `L` also records the new translation as translated from a version it cannot see.

This is a probe of any source language through any free target slot, so it works even where M1's slot happens to be taken.

**Related pre-existing door (suspected; outside this diff).** The admin `POST` for adding a translation (`admin/src/translations.rs:199-245`) calls `target`, which uses `get_raw` with **no view check** on the original (`:131-151`), and then `translation::add`. The source check then runs before `create_translation`'s `authorize(View, original)`. An `admin.access` holder may therefore be able to probe, through 404 vs 422 vs 403, both whether a hidden *item* exists and which of its translations exist. I did not trace `content_paths::check`, which runs first. This is the same root as M2 and should get the same fix.

**Invariant.** `translation::add` makes no decision visible to the caller from rows the caller may not view, and none before the permission decision. Either:

- authorize first (view of the original, then may add), and treat a source the caller may not view exactly like an absent one; or
- move the source check after `create_translation`'s authorization, and check view of the source translation.

### M3 (Low; suspected). Per-item work grows with languages, for anonymous callers

**What.** One list page (`MAX_PAGE` = 100) plus `expand` (`MAX_EXPANDED` = 50) now runs, per item:

- `localize`: `get_raw`, `translations_of`, then for each fallback step an `allows` (which itself reads the original), then `get`, then `completed` (`get_raw`, `allows`, `subtypes.get`, `get`, `visible_fields`);
- `languages_of` (`handlers.rs:719-767`): a second `translations_of`, plus one `allows` per translation, each reading the original again. It runs whenever the site has more than one language, including when the request is in the item's own language;
- bylines (`cards.rs:931-962`): per public card owner, `subtype(ctx)` and a `translations` query inside the loop.

With L languages that is roughly 150 × (≈ 8 + 2L) queries for one anonymous request, which `needs_account: false` allows. Previously it was a small constant per item.

**Invariant.** Work per API request is bounded by a small constant times the page size, independent of the language count. Options:

- load the translations of all page items in one query (`translations_of(ids)`) and share it between `localize` and `languages_of`;
- skip `languages_of`'s per-row `allows` when the original's decision already settles it;
- hoist `subtype` out of the bylines loop.

### M4 (Info; suspected). Staged translations: `ETag` vs `If-Match`

`respond` sends `stored.revision_id` (`translations.rs:163-169`). After a change, `stored` is `get_raw(saved.id)` (`:501-506`), which for a staged type is the row's live revision. `change` compares `If-Match` with `load_latest(…).revision_id` (`:457-477`).

After a pending save, the client's next `PUT` with the returned `ETag` is 412 until it re-reads the item's `stage`. This fails safe, with no lost update. But the guide's "send its ETag as If-Match" is wrong for staged types. The fix is to send the latest revision the caller may edit as the `ETag`, or to document the `stage` revision.

Related: `DELETE` of a published translation of a staged item needs no stage move. This matches item `DELETE`, and is worth one sentence in the docs.

### M5 (Info; confirmed by reading). Disabled languages through the sub-resource

- `path_language` (`translations.rs:56-69`) accepts any *configured* language. A `PUT` to a configured-but-disabled code proceeds (403, 422 or 201), while an unconfigured code is 404. That enumerates disabled languages, which the `?language=` refusal deliberately does not.
- `list` (`:172-223`) returns translations in disabled languages, and their names, while `languages` (`handlers.rs:735-740`) and `localize` skip them.

Only viewable rows are listed, so this is configuration disclosure only. Either filter disabled languages consistently or document the difference.

### M6 (Info; confirmed by reading). Language headers and descriptions

- `Content-Language` is the *requested* language (`api/mod.rs:411-417`), even when every item in the body is the original or a fallback. Per-item `language` is right. Either say "the language of the request" in the guide and `ARCHITECTURE.md`, or omit the header when nothing was shown in it.
- `corlith-api/src/operations.rs:225` (the `language` parameter's OpenAPI description) says "Without it, `Accept-Language` decides (then the URL's language prefix, then the site language)". The code and the guide put the URL prefix *before* the header.

### M7 (Info; confirmed by reading). Card fallback order differs from content

`translation::shown` stops at the original's language in the chain (`translation.rs:399-401`, `break`). `cards::version_in` `continue`s past it (`cards.rs:884-889`). With the chain `de → en → fr` and a card written in `en` with a French translation, a German page shows a content item in English but the card in French.

This is not a disclosure: every value is consented and public. But it contradicts "in the page's language or its fallbacks", read the way content reads it.

### M8 (Info; confirmed by reading). Request-path notices and the acting language

`MailService::messages_for` (`mail.rs:358-362`) uses the account's stored choice, else `current_language()`. For a notice that someone else's request causes, such as an administrator resetting a person's password or changing their two-step state, the mail is in the *administrator's* request language when the recipient made no choice.

This is wording only, with no disclosure. The documented "account's own choice" is the admin-interface preference only (ROADMAP open item), so most accounts never have one. A recorded account language, such as the language of sign-up, would make account mail stable.

---

## Test quality

- **`attack_a_token_scope_and_language_grants_bound_translation` (`api_languages.rs:663-748`):**
  - Its last block claims "The translator may not publish a translation of an unpublished item either". The translator cannot *view* the draft, so the 404 comes from `viewable`, and the publish rule in `create_translation` (`access.rs:1395-1402`) is never reached. A role that may view unpublished items but not update them is needed to test the rule.
  - The `reader` case is 403 from `may_write`, not from a translate decision.
- **No test for the write doors of existence (M1, M2).** `attack_the_language_never_reaches_an_unpublished_translation` compares bodies only for `GET …/translations/{lang}`. There is no `PUT` or `DELETE` comparison for hidden vs missing, and no `source_language` probe.
- **Layered guards:**
  - For `GET …/translations/{lang}`, the `allows(View)` in `visible_translation` really is redundant with `shown`'s `load(View)`. Removing it would not be detected, but would not leak either.
  - For **`DELETE`** there is no later `load(View)`. Replacing `visible_translation` with `translation_in` would turn a hidden translation into 403 (from `allows(Delete)`) vs 404, which is an oracle, and no test deletes a hidden translation. The "redundant" claim does not hold for `DELETE`.
  - For **list**, the filter is the only layer. It is covered by the `items == []` assertion.
  - For cards, the generic refusal (closed type) and `allows_version` (original viewable) are two layers. `generic_entry_points_refuse_cards` exercises only the outer one for each entry point.
- **`attack_translations_take_no_shared_field_and_no_rename_by_others`:**
  - `unstepped.is_err()` accepts any error. Assert the step-up code.
  - The comment says "audited as a change of the card", but no audit record is read or checked for the absence of values.
- **`paths_resolve_per_language`:** the doc comment says the alias is unknown "in other languages", but no other-language request is made. Hidden vs unknown bodies are not compared.
- **`translations_are_added_changed_and_deleted_through_the_admins_rules`:** the idempotency replay is tested only for the same key, language and credential. Neither a key reused for another language (`IdempotencyMismatch`) nor another credential is tested.
- **`mail_languages.rs`** covers the stated claims: an enabled-only language, the account's choice winning, and the same request path for an address with and without an account. Subject single-line is asserted in the reset case only.
- **Existing tests:**
  - `fourteenth_review.rs` E1 keeps its strength. It now checks both the item in French and the sub-resource, and that the translation's own id is 404.
  - The `api.rs` sparse-members change only widens the always-present set.
  - The `mail.rs` change enables French so the test fits the new allow-list. It is not weakened.
- No mutation runs are recorded (rule 11).

## Docs honesty

- **The Translations ROADMAP tick** follows the project's convention: other lines are `[x]` while "awaiting independent verification". The three blockers the previous text named (API language selection, job mail language, card translations) are all implemented, and the leftovers are recorded as open items. It is honest, except that the API's existence promise is false for writes (M1, M2).
- **Overstated claims:**
  - "A translation you may not view answers like one that does not exist" (the guide, `translations.rs:12-15`, `ARCHITECTURE.md`): false for `PUT` (M1, M2).
  - The guide's `If-Match` example is wrong for staged types (M4).
  - The `language` parameter's precedence in the OpenAPI text is wrong (M6).
  - The handlers comment says one visibility guard is redundant with a later `load(View)`; this does not hold for `DELETE` or list (see Test quality).
- **New open items are accurate:**
  - type and field labels are not localised in the API;
  - conditions and sorts apply to originals;
  - there is no move on add;
  - there is no working copy;
  - the admin preference stands in for an account language;
  - `Accept-Language` is always read in the API (owner decision);
  - card translations have no outdated state and no per-language uniqueness.

  Add M3 (cost) and M7 (card fallback order).
- **Terminology:** nothing distinctive from another CMS is newly introduced. `outdated` and `keep_outdated` reuse the project's existing translation-state term, now exposed in the public API contract. "Language switcher" and "working copy" are generic.

## Go / no-go

**(a) Enabling the web API on a multilingual site with unpublished translations: conditional go.**

- **Holds:** every read path holds. An anonymous or reader caller cannot learn anything about an unpublished, staged, disabled-language or original-hidden translation.
- **Leaks:** M1 and M2 leak *existence* (never content) to holders of `admin.access` who may view the item.
- **Go now** if everyone with `admin.access` may know which languages an item is being translated into.
- **Otherwise,** fix M1 and M2 first. They are small ordering changes in `api/translations.rs::put` and `translation::add`. Watch M3 on sites with many languages and anonymous API traffic.

**(b) Card translations with public card pages: go.**

- A translation is never more public than its card: one consent, audience, public-state and field-access decision on the card, in every language, for pages, bylines and the API.
- Others cannot rename a translation, and their writes go through the step-up gate with an audit record that holds no values.
- Storage is bounded and deleted with the card.

M7 is a presentation inconsistency only.

---

## Status of the fixes

Written by the fix pass, **awaiting independent verification** (`docs/AGENTS.md` rule 11). The
author of the fixes wrote every exploit test first and saw it fail against the code reviewed
here, unless the table says otherwise; each guard was then removed alone, its test seen
failing, and restored (`git diff` clean of the mutation afterwards). Mutations were run on
SQLite.

| ID | Status | What changed | Tests (failed first?) | Mutation |
|---|---|---|---|---|
| M1 | Partly fixed (twenty-third review); answers fixed, ordering corrected in the twenty-third review's fix pass, awaiting verification | Only a translation the caller may view is ever looked at (`translation::visible_translation_in`, which the API's `PUT`, `GET`, `DELETE` and `slot_shown` share). A hidden one is an empty slot: `PUT` is an add; whoever may not add gets the same 403 either way. *Corrected (twenty-third review P13):* as first written, `put` decoded the body and looked up the slot — running a full view decision, with access hooks, on a hidden translation — **before** the add was authorised; only `add` itself authorised before `If-Match`, the title, the idempotency claim and the kernel's slot check. Since the twenty-third review's fix pass the right is decided on the item alone (`EntityAccess::authorize_versions`) before the body or the slot (P1). Whoever may add learns only that the language is taken (`translation::add`: `422` on `language`, one answer whatever the hidden translation is). *Corrected (P13):* a second add of a **visible** translation answers `422` only through the kernel's `translation::add`; through the API a `PUT` to a visible slot is a change (`428` without `If-Match`, `412` with a stale one), not `422`. `may_write` now runs before the path language (M5). | `attack_a_write_tells_no_hidden_translation_from_a_missing_one` (whole responses — status, headers but the request id, body — for four bodies × no header / `If-Match` / `Idempotency-Key`, and `DELETE`): failed first (404 vs 403). `attack_a_hidden_translation_answers_only_that_the_language_is_taken`: failed first (404). | Hidden rows looked at again in `put` (A), the API's authorisation-first removed (B), `may_write` after the language (I): each failed `attack_a_write_tells…`. |
| M1 (`DELETE`) | Holds; now tested | `DELETE` answered a hidden translation like a missing one already; its visibility check is its only one (no later `load`). | `attack_a_delete_of_a_translation_one_may_not_view_is_not_found` (a German translator kept from viewing one translation by an access hook): passed first, as expected. | `visible_translation` replaced by `translation_in` in `delete` (E): failed (204 instead of 404). |
| M2 | Partly fixed (twenty-third review P2, P10); the rest fixed in its fix pass, awaiting verification | `translation::add` authorises the add (view of the original, then may add) before the source or the slot is looked at, and a source translation the principal may not view is no source (same 422). The admin's add routes (`target`) now refuse an original the caller may not view exactly as a missing one, before the path check, the form or the add run. | `attack_the_source_language_tells_no_hidden_translation_from_a_missing_one` (API and kernel entry point; a non-adder gets access denied whatever the source): failed first (201 vs 422). Admin `attack_the_add_form_tells_no_hidden_item_from_a_missing_one` (four sources, and the add form): failed first (different 404 messages, one naming the id). | Source check on stored rows (D), kernel authorisation-first removed (C), the admin's view check removed (F): each failed its test. |
| M3 | Confirmed and fixed, awaiting verification | Measured with a new statement counter (`corlith_db::testing::count`, task-local, counted at the one execution boundary). Before: an anonymous list cost about 18 statements per item in the item's own language and 34 in another, plus about 9 per item for each language with a translation (20 items: 731 statements with one translation each, 1271 with four). Now the translations the caller may view are decided once per page (`EntityAccess::viewable_translations`, the same decision as `allows(View)` on each, in a few statements per type and chunk), shared by `localize` and `languages`; the card subtype is read once per byline list. After: 20 items cost 244 statements whatever the number of languages (0 extra per item as written, about 9 per item shown in a translation). | `the_cost_of_a_list_in_a_language`: fails on the old code by both assertions (per-item bound, growth with languages). | The old per-translation code is the mutation; its numbers are above. The rest (about nine statements per translated item) is an open item. |
| M4 | Documented; owner decision recorded | The guide's and the OpenAPI text's `If-Match` for a staged translation name `stage.latest_revision_id`, as for items; `DELETE` of a published translation of a staged item needs no move (said in both). Whether a staged `ETag` should name the latest revision is in the ROADMAP open items. | — | — |
| M5 | Partly fixed | `PUT` checks `may_write` before the language, so only callers with `admin.access` (who see every configured language in the admin's translation overview) can tell a disabled language from an unknown one. The list's inclusion of disabled-language translations is documented as intended (they are managed before the language is turned on). | Added to `attack_a_write_tells…` (a reader's `PUT` to a disabled and to an unknown language: alike). | (I) above. |
| M6 | Fixed, awaiting verification | `Content-Language` names the languages of what a response shows: items (and expansions), listing items, a translation, a card, a resolved path (`handlers::served_in`); otherwise the request's. The OpenAPI text puts the URL's prefix before `Accept-Language`, as the code does. | `items_are_shown_in_the_request_language_with_its_fallbacks` now asserts the header (German shown in French: `fr`; a mixed list: `en, fr`; an empty list: the request's). | `finish` overwriting the header again (H): failed. |
| M7 | Fixed, awaiting verification | `cards::version_in` stops at the card's own language, as `translation::shown` does. | `a_cards_fallback_stops_at_its_own_language`. | `break` back to `continue` (G): failed. |
| M8 | Not changed; owner decision recorded | The documented behaviour (the recipient's choice, else the request's language) stands; whether notices caused by someone else should use the site language or a recorded account language is in the ROADMAP open items. | — | — |

Test quality items: `attack_a_token_scope_and_language_grants_bound_translation` now tests the
publish rule with a role that may view the unpublished item but not edit it (403 with the
publish message, and an unpublished add then succeeds), and checks that the reader's refusal
is the same whatever the language (decided by `may_write`). Hidden-vs-missing comparisons of
whole responses now exist for `PUT` and `DELETE`. The other test-quality notes of this review
(card step-up code, audit content, `paths_resolve_per_language`, idempotency reuse) were not
in this pass's brief and are unchanged.
