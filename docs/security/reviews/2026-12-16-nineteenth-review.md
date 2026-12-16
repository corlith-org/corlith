# Nineteenth-pass security review — 2026-12-16

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `0f34a7c` with `git show`, `git diff 41dd1da..e7d48df`, `git diff e7d48df..0f34a7c`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

1. The seventeenth-review fixes, H1–H19 (`41dd1da..e7d48df`), against `docs/security/reviews/2026-12-15-seventeenth-review.md`.
2. The eighteenth-review fixes, J1–J13 (`e7d48df..0f34a7c`), against `docs/security/reviews/2026-12-15-eighteenth-review.md`.
3. The new code the fixes introduced: `ConfigSchema::kept` / `ConfigStore::is_kept`, `language::interface::change_override`, the `cards.sweep` job, `CardService` and its quiet entity service, the consent record (`account_cards.consent`, migration `cards/0002_card_consent`), and the render service's content-keyed catalogue cache.
4. The new and changed tests, and the honesty of the roadmap and the review status tables.

Line numbers are at `0f34a7c`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, database, clock or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, "fixed" here means "fixed by reading". Each exploit test still has to be seen to fail with its guard reverted. I could not check the authors' claims that they did this.

---

## Summary

- **The two Medium findings of the seventeenth review are fixed at their invariant.**
  - **H1:** a marker is now a pair of private-use characters around a 122-bit random key made for each build. Private use is refused in every catalogue path, and no secret is ever a message argument.
  - **H2:** the new `nesting()` reader agrees with the Fluent grammar everywhere I could construct a case. Where it does not follow the parser, it errs towards counting too much or refusing.
- **H3 is fixed at the invariant.** An actor whose origin states nothing is now refused, so the exemption fails closed.
  - The guard that is meant to stop drift, `step_up_coverage`, is a text heuristic. It cannot see methods, `pub(crate)` functions or other crates, and it matches by substring.
  - Four of its "exempt" reasons are false (K1). The functions behind them happen to be gated by what they delegate to.
- **H4 is improved but still bypassable.** An attacker with three IPv4 /24s or IPv6 /48s spends the whole anonymous share. The share is per process. Both are documented in the roadmap.
- **Account cards (J1–J11):** the reported exploits are closed. Three suspected residuals concern the new mechanisms themselves:
  - **K3:** an `entity_reference` field may still target `card`. `is_closed_entity_type` is asked in four places, not "every generic path".
  - **K4:** consent and the first-save link are written after the commit that moves the change counter, so a cached public page can outlive a narrowing.
  - **K5:** revision trimming orders by wall-clock time across instances, and can delete the current revision.
- **Docs:** the eighteenth review's own status table still says "open" for every J item. The seventeenth's H9 row, and the roadmap's G3/G15 line, still say that no H9 exploit test exists, but `225ddd8` added two (K10).

**Counts (new findings):** 0 High, 0 Medium, 0 Low-Medium, 6 Low (three suspected), 5 Info.

---

## Part 1 — verdicts on the seventeenth-review fixes (H)

| ID | Verdict | Evidence (`0f34a7c`) | Bypass / what remains |
|---|---|---|---|
| H1 | **Fixed at the invariant** | `corlith-mail/src/template.rs:319-321`: the key is `Uuid::new_v4()` (OS CSPRNG through `getrandom`, 122 random bits), made for each `default_template` build, which happens on every render. `:336` `own()` strips the key. `:342-380` `piece`: a variable must also be `[a-z_]+`. A marker without the key is written as text through `push_text` (braces become template text; in HTML `& < > "` are escaped). `forbidden_char` (`corlith-i18n/src/catalogue.rs:209-250`) refuses U+E000–F8FF, planes 15–16 and the noncharacters. It is applied to package catalogues and imports (`check_one`, `catalogue.rs:466`), to overrides (`lib.rs:310`, which also refuses `\r`) and to configuration translations (`corlith-entity/src/config_translation.rs:243`). | **No secret is a message argument.** `link`, `code`, `reset_link` and `login_link` are written by the template itself (`template.rs:440-560`), and only markers are passed to Fluent. Markers are resolved *before* minijinja fills values, and values are never parsed as template, so there is no second-order injection. No text can learn the key: it never appears in any template source, and the source is not cached across builds. Subjects are checked for controls, including `\n` (`message.rs:156`), so CRLF cannot reach a header. One residual is K9 (an override holder can stop account mail from being built). |
| H2 | **Fixed at the invariant (by reading)** | `catalogue.rs:297-395` `nesting()`. See "H2 against the parser" below. | The parser is still not run on a separate thread with a fixed stack (documented). |
| H3 | **Fixed at the invariant; the coverage guard is a heuristic** | `governance/mod.rs:1197-1206`: the exemption is now `user_id().is_none() \|\| stepped_up \|\| bearer == Unattended`. `Bearer::Unstated` is the default. Tokens are `Bearer::Token` (`api/auth.rs:131-135`), and so are refused. Step-ups were added to `delete_user` (`:2341`), `set_password`, `reset_site_key`, plugin `install`, `reject`, `activate`, `rollback` and `adopt_ledger`, and `update_overrides`. `Actor::unattended` is used outside tests only at `editorial/schedule.rs:971` (an audit record). | **No web handler builds `Unattended` or `Token` to get round the step-up.** The only raw constructions are `api/handlers.rs:327` (`revoke_current_token`: only reduces, exempt) and `stages/items.rs:1059` (an audit record). `Actor::unattended` is `pub` and nothing enforces "never on a request path" (Info). The guard and its exempt list: K1. |
| H4 | **Bypassable (raised bar; residual documented)** | `search.rs:84-89`, `:288-305`. The per-client cap is 4 a minute, the per-network cap (/24, /48) is 8, the share is 20. `access_hooked` counts `restrict_query` providers other than the kernel's own (`access.rs:640-660`). The client address comes from the validated `trusted_proxies` hop (`corlith-core/src/settings.rs:56-90`). The limiter map is bounded (`corlith-api/src/limits.rs:39-54`, `MAX_KEYS` with oldest-first eviction). | Three /24s or /48s (cheap with cloud or tunnel brokers) spend the whole share. The wider `prefix_group` (/16, /32) exists in `ClientKey` but is not used here. The share is per process. Signed-in users use their own `accounts` bucket and are never starved. Requests with no known address share one key, so behind a misconfigured proxy every anonymous visitor shares 4 searches a minute (fail-closed for availability). The plugin calls a search makes are still not charged (documented). |
| H5 | **Fixed** (one inconsistency, K8) | `catalogue.rs:159-200` checks values and orders min ≤ max. `messages.ts` `stringify` catches and falls back to the plain value. | `timeStyle`/`dateStyle: "none"` is accepted, but `Intl.DateTimeFormat` throws on it. The fallback catches this, so no page is blanked. There is still no React error boundary (documented). |
| H6 | **Reported path only** | `admin/people.rs:248`: `declared_title` is `p.title.as_str()`, the declared English. `Permissions.tsx:118-123` shows the key and the declared title. | The roles pages, the text-format role page, the token scope picker and the plugin review still show only the possibly retitled title. The roadmap says so for "plugin review and roles pages", but not for tokens or text formats. Overrides of security wording remain allowed (owner decision). |
| H7 | **Fixed for overlays saved in the admin; not for imported ones** | `entity/src/config.rs:98-131`, `:429-445`: `remove`/`delete` cascade to overlays in the same transaction, and `remove_moved` is used for renames. `config_translation.rs:392-397`: `apply` skips a key whose recorded `Original` (text and format) differs. | K2: an import may omit `of` (applies forever) or forge it. Legacy overlays apply as before (documented). Overlays orphaned before this change are still adopted by a rename onto their name. The rename test the review asked for was not written. |
| H8 | **Fixed** | `access.rs:1587-1599`: refuses `stage.is_some() && !status` on the unstaged path. Pending revisions are written with `status = stage.live`, which is false for every non-live stage (`stages/items.rs:643`, `:705`, `:799`, `:873`). | It also refuses drafts that were never published (documented). |
| H9 | **Fixed** | `admin/content.rs:864-873`, `admin/media.rs:110-160`. The tests exist (`225ddd8`). | The media page still names the *field* (`cover`) a hidden pending version uses, and the references page counts hidden referrers. Both are minor. |
| H10 | Open (owner decision) | — | Interacts with K3: a reference to a card can pin it. |
| H11 | **Fixed for display; deletion on the admin path only** | `language/configuration.rs:100-109` (read-time `translated()`), `:242-256` (languages read under the lock), `language/mod.rs:588-601` (overlays of a removed language deleted), `listings.rs:1600-1607`. | A language removed through a *configuration import* keeps its overlay documents. The read-time check hides them, but they return if the language is added again through the admin. The comment at `language/interface.rs:427` ("read under the lock too") is false: `ctx.languages.settings()` reads the cache. Info. Removing a language now irreversibly deletes its translations on a session alone (K6). |
| H12 | **Fixed for admin saves (latent; untested)** | `Overlay::of.format` (`config_translation.rs:186-199`). | No test was written. K2: an import can plant a translation keyed to a *future* wider format. |
| H13 | **Fixed** | `language/interface.rs:415-460`: `update_overrides` reads, changes, checks and writes under the lock, and `change_override` replaces the admin's cached read. | — |
| H14 | **Fixed, except Cn** | `forbidden_char`. `reveal_invisible` reveals everything `forbidden_char` refuses, plus the allowed marks. | Unassigned code points are allowed (documented). The allowed marks (LRM, RLM, ALM, ZWJ, ZWNJ) cannot reorder runs as embeddings and overrides do. At most they move neutral characters next to them, and the review page reveals them. Acceptable. |
| H15 | Open (documented) | — | — |
| H16 | Open (documented) | — | — |
| H17 | **Fixed as specified** | `events.rs:262-275`, `:331-336`, `:435-456`. | Runs of 6–8 digits now redact byte counts, millisecond durations, `YYYYMMDD` dates and numeric ids. That costs operators some diagnosis, not security. Still kept: secrets split by separators (`123 456`, `123-456`: one-time codes typed with a space) and quoted multi-word values after the first word (documented). |
| H18 | **Fixed** | `frontend/src/render.tsx:21-36`: the key is `JSON.stringify(catalogue)`, the content itself, not a hash, so there are no collisions. | Memory is bounded by `CACHED = 16` entries times the catalogue size. Each request pays `JSON.stringify` of the catalogue (CPU only). |
| H19 | Needs human decision (unchanged) | — | — |

### H2 against the parser

The reader counts placeables `{` and call parentheses `(`. It reads string literals only in expression frames, and variants as text. It pops a variant frame on the same line-start rule the parser uses (`[ * . }` or the margin, but not `{` at the margin). It refuses a margin line that could start an entry while anything is open, and it refuses variant keys containing anything outside `[A-Za-z0-9_.\- ]`. I tried:

- **Term references with arguments (`-t(-t(…))`), and calls nested inside an inline placeable inside arguments (`NUMBER({ $n -> … })`):** counted.
- **Attribute access (`msg.attr`, `-t.attr`):** no nesting.
- **Escapes in strings (`\"`, `\\`, `\u`, `\U`):** skipped two bytes at a time, never past a line end. A malformed escape makes the parser fail before it recurses.
- **CRLF and lone `\r`:** `\r` is an ordinary byte, `\r\n` ends a line. Disagreements only make the parser refuse.
- **Tabs:** a tab is not indentation for either.
- **Comments:** skipped only at top level. A `#` at the margin inside a placeable is refused.
- **Block text (variant text starting on the next line), `[key]` with newlines inside the brackets:** refused.
- **A `"` in variant text after a placeable at the margin:** covered by the test.
- **A same-line `}` after a variant (`*[o] x } "{{{…`):** the parser refuses `}` in text (UnbalancedClosingBrace) before recursing. The reader stays in a deeper frame, so it over-counts.

**After any parser error**, recovery resumes at a margin line that starts an entry. The reader refuses such a line whenever its stack is not empty, so the two cannot drift apart after an error.

**Very long flat lines** are linear. Size and entry-count limits apply before parsing.

**At format time,** message and term reference cycles are refused at check time (`reference_bombs_cycles_and_unknown_references_are_refused`). `fluent-bundle` also stops at 100 placeables per format, so resolution is bounded.

I found no construct where the reader counts less than the parser recurses.

---

## Part 2 — verdicts on the eighteenth-review fixes (J)

| ID | Verdict | Evidence (`0f34a7c`) | Bypass / what remains |
|---|---|---|---|
| J1 | **Fixed for every reported path; not at the entity boundary** | `corlith-core/src/lib.rs:25-37` `is_closed_entity_type`. It is asked in `access.rs:177`, `:197`, `:337`, `:407`, in `host.rs:202`, `:312`, `:343` (`entity_delete` goes through `find`, so it is covered), in `capability.rs:108` and in `hook_policy.rs:870-876`. `cards.rs:553-574`: `stored()` requires the link and `owner_id == linked account`. | **Capabilities:** a capability's entity type must be a machine name, so there is no wildcard (`entity:read:*` is refused). **Other paths** use their own allow-lists: listings (`LISTED_TYPES`), search (`SEARCHED_TYPES`), the API (content only), translation, revisions and stages (all through `EntityAccess`), and composition embeds (author must be able to view the target). **Not asked:** `entity_reference` field settings, which accept `target_type: card` (`entity/src/field_type.rs:507-557`) (K3). The suggested capability token on `EntityService` was not built, and the fix *adds* a second raw entity service (`CardService::quiet`, private to the module). The core doc's "every generic path asks … nothing else decides it" overstates (K10). |
| J2 | **Fixed** | `cards.rs:973-981` (`Writer::Other`: never turns a card on, and a rename turns it off), `:915-918` (audit intent includes `published`). | An administrator may still rewrite a *public* card's biography or links under the account's name without turning it off (K11, Info). |
| J3 | **Fixed at the invariant for audiences and pages** | `cards.rs:586-670` `Consent`. `:960-972`: `offered(now).narrowed(agreed)`, so the client can only *narrow* what the form offers *now*. Others' saves keep the consent (`:980`). Shown audience = `min(settings, consent)` (`:667-669`, `:791`). Settings narrowing applies at once. Cards saved before the migration agreed to nothing (`:616-623`), so they turn private on upgrade (fail-closed). | **Forging:** a forged `agreed` can only claim what is offered now. That is the account's own choice even if its form showed less. **Admin saves** never touch consent. **Settings import** widens settings, but consent caps what is shown. **Migration:** a nullable `Text` column added to an existing table (`:121-128`) is portable to PostgreSQL, MySQL, MariaDB and SQLite (not run). **Cache:** a settings change passes the gate, which moves the counter. K4 concerns consent written after the counter moved. K7 (Info) concerns the opt-out default under `authors` and the fact that every own save adopts the current terms. |
| J4 | **Fixed for the exploit; new races** | `cards.rs:983-992`: the quiet service is used when the card is public neither before nor after. `:908-913`: an own-save limiter (10, then one per 6 min, per process). `:1128-1163`: trimming to `KEPT_REVISIONS = 5`. | **Can a publicly relevant save take the quiet path?** Public→private: `was_public` is true, so the save is loud. Private→public: `will_be_public` is true, so it is loud. Bylines exist only for public cards. Blocks and deletions go through the gate. So not through `write` itself, except where its inputs are stale. `settings` comes from the kernel bin (suspected stale on another instance, if that bin is per process). The consent and the link are written outside the entity commit (K4). **Rate limit:** N instances give N× the budget; a public card's saves still flush (10 + 10/h per instance) and need `cards.publish_own`. **Trimming** is raw SQL, ordered by wall clock (K5). Files of trimmed revisions: media usage is tracked from the current fields by entity hooks, so trimming releases nothing extra and leaks nothing (by reading `corlith-media/src/lib.rs:14`). |
| J5 | **Fixed for publication; rest documented** | `cards.rs:91`, `:290-295` (`cards.publish_own` declared, granted to nobody), `:962-967`; `admin/cards.rs:437-450` (`noindex` meta and `X-Robots-Tag`). | **No other way to become public:** admins cannot turn a card on (J2); plugins cannot write cards (J1); cards turned on before the fix have no consent; there is no revert, schedule or stage for cards. Display names are still free text (documented). Unicode bidirectional controls in display names were not checked (Info). |
| J6 | **Fixed at the invariant** | `bundle.rs:820-828` `BundleSchema::kept`; `config.rs:375-381` `is_kept`, `:432-437` (`delete` refuses), `:625-628` (import keeps). `BundleStore::delete` checks `is_fixed`. A rename of the fixed bundle is refused. | `CardsModule::install` runs once, so a bundle deleted *before* this fix is not recreated at start (Info). |
| J7 | **Fixed (by reading)** | `governance/mod.rs:2360-2373`: `unlink` runs in the deletion's transaction, and the card is deleted after it. `cards.rs:1063-1109`: the link is written under `FOR SHARE` on the account row. `:1197-1229`: the sweep. | **Races:** PostgreSQL serialises the share lock against the deletion. On MySQL/MariaDB, `unlink`'s consistent read may miss a link committed meanwhile, but its `DELETE` still removes it, and the sweep collects the card ten minutes later. SQLite serialises writers. A first save completes in milliseconds, so the ten-minute window does not race it. K3 (a reference with `restrict` to a card) makes both the deletion and the sweep fail forever (suspected). |
| J8 | **Partly fixed (documented)** | `governance/mod.rs:762-796` re-checks under the lock after the write, records `authority_changed` and refuses the caller. The kernel test now uses a real stepped-up session origin (`kernel/tests/cards.rs:52-59`, `:779`). | The write stays. To exploit it, an attacker must race a role grant to the target, or their own revocation, and can then only change card text: it cannot turn the card on, and a rename turns it off. Low. No test interleaves the two (documented). |
| J9 | **Fixed** | `cards.rs:679-688`: own reach requires `cards.edit_own` in the principal's effective permissions. Test `a_scoped_token_does_not_read_its_owners_private_card_fields`. | `may_see_email` still has the pattern (pre-existing, documented in the review, not in the roadmap). |
| J10 | Open (documented) | — | Consent mitigates it: a pre-seeded public field shows nothing until the account saves under it. |
| J11 | **Fixed for own saves** | `admin/cards.rs:60-66`, `:162-174`: `DEFAULT_FORM` is forced on both the form and the save. | Administrators may still choose a form for others (by design). |
| J12 | Open (documented) | — | — |
| J13 | Recorded | — | Configuration-translation overlays of card field labels can still relabel a public field "private" in one language (eighteenth review Part 2). That is not in the roadmap's J lines. |

---

## Part 3 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| K1 | `step_up_coverage` sees only `\npub async fn` in the kernel and matches by substring; four "exempt" reasons are false | Low | confirmed by reading |
| K2 | A configuration-translation import takes `of` from the archive: a translation without it applies forever, and a forged one can be planted for a future wider format | Low (format part latent) | confirmed by reading |
| K3 | `entity_reference` fields may target `card`: a raw writer's reference pins a card against deletion (`restrict`) or makes account deletion cascade into content | Low | suspected |
| K4 | Consent and the first-save link are written after the commit that moves the change counter: a cached public page can keep a field the account just narrowed | Low | suspected (race) |
| K5 | Card revision trimming orders by wall-clock time across instances and can delete the current revision (no foreign key on `entities.revision_id`) | Low | suspected (clock skew) |
| K6 | Removing a language now irreversibly deletes its configuration translations, on a session alone | Low | confirmed by reading |
| K7 | Card consent defaults: under `authors` a new card is pre-ticked "shown", and every own save adopts the current terms | Info | confirmed by reading (design) |
| K8 | `dateStyle`/`timeStyle: "none"` passes the server check, but `Intl` rejects it | Info | confirmed by reading |
| K9 | An override holder can stop account mails from being built (a line break in a subject) | Info | confirmed by reading (mail refusal suspected) |
| K10 | Documentation drift | Info | confirmed by reading |
| K11 | An administrator rewrites a public card's content under the account's name | Info | confirmed by reading (design) |

### K1 (Low; confirmed by reading). The step-up coverage guard can drift.

**What.** `governance/step_up_coverage.rs:192-219` finds entry points with `rest.find("\npub async fn ")` in `crates/corlith-kernel/src` only, and keeps those whose signature contains `&Actor`. A "Gated" entry passes when its body contains any `GATES` string (`:236`), for example inside a comment or in a branch that never runs. It does not see:

- **Methods** (indented `pub async fn`), for example `EntityAccess::create_bundle`, `update_bundle` and `delete_bundle` (`access.rs:820-923`), and `MediaService::upload` and `delete` (`media.rs:484`, `:870`).
- **`pub(crate)` / `pub(super)` functions**, for example `two_step::set_role_requirement` (`governance/two_step.rs:654`), `revoke_retired` and `move_grants`.
- **Synchronous functions, and functions that take `Actor` by value or a `Principal` and build the actor inside.**
- **Other crates** (admin handlers, `corlith-plugin`). Today no admin handler writes authority stores directly: I grepped `ctx.users|roles|plugins.<mutator>` in `corlith-admin/src` and `kernel/src/api`.

**Wrong exempt reasons.** `two_step.rs` `begin`, `confirm`, `replace_recovery_codes` and `remove` (`:50-72`) are exempted as "the sign-in itself" or "the sign-in's enrolment, before any session exists". They are in fact signed-in self-service changes (`kernel/src/two_step.rs:369-484`). They are safe only because they call `governance::two_step::{start, confirm, replace_recovery_codes, remove}`, which take the password and code. Should that delegation change, the guard says nothing.

**Contestable exemptions:**

- `text.rs save_format` (CONTENT): if a format can ever be widened to allow active markup, a session alone plants script that runs during an administrator's next step-up window.
- `language/mod.rs save_settings`: destructive since H11 (K6).

**Fix (invariant: every function that takes an actor and writes is classified, and "gated" is proven by behaviour, not by text):**

- Classify by a behavioural test: call every entry point with a session actor that has not stepped up, and expect `step_up` or a documented exemption.
- Or parse with `syn`, including methods and `pub(crate)` functions, and require the gate on every path.
- Correct the four reasons, or list them as `Gated` through the delegate.

### K2 (Low, partly latent; confirmed by reading). Imported overlays choose their own `of`.

**What.**

- `language/configuration.rs:317-362` `check_import` validates an overlay's texts, keys, language and the importer's formats against the original's *current* format.
- `Overlay::of` comes verbatim from the archive. `shape_problems` checks only its size and that its keys have texts (`config_translation.rs:281-294`).
- `apply` skips a key only when a recorded original differs (`:392-397`).

**Exploit.** The holder of `language.<code>.translate_configuration` may import:

1. **An overlay with no `of`:** it applies whatever the original later becomes. A translator can make a translation survive the administrator's change of a menu link's title and target, which H7's fix was meant to stop.
2. **(Latent, H12)** a formatted member's translation with `of: { text: <current original>, format: "full_html" }` while the original is `basic_html`. The import's format check uses the current format, which the translator holds. The translation is inert until an administrator moves the original to `full_html`, then applies unfiltered. No production schema uses `Formatted` today.

The roadmap records (1) as "imported without them still applies"; (2) is not recorded.

**Fix (invariant: a translation's recorded original is what the store held when it was accepted):** on import, recompute `of` from the original as staged (`after`) for every key the archive brings, ignoring the archive's `of`. Or refuse an `of` that differs from it.

**Test:** `an_imported_overlay_is_recorded_against_the_original_it_was_imported_for`.

### K3 (Low; suspected). References to cards.

**What.**

- `entity_reference` settings accept any registered type as `target_type` (`entity/src/field_type.rs:507-557`). `card` is registered and nothing asks `is_closed_entity_type`.
- Editors cannot save such a reference, because the author must be able to view the target and nobody can view a card.
- A raw writer can. The plugin host's `entity_save` of *content* goes to `entities.create` and `update` (`host.rs:337-396`). Whether the raw service checks anything beyond the target's existence was not traced.
- Card ids are visible to anyone in public card URLs.

**Effect.** With a site-built reference field to `card`:

- **`restrict`:** `account_deleted`'s `ctx.entities.delete(card)` and the sweep fail forever. They are logged, but the deleted person's card is retained, which defeats J7 and erasure.
- **`cascade`:** deleting an account deletes content that references its card, with no content-delete check.
- **Either way:** the reference index links card ids to content.

**Fix (invariant: no field may target a closed type):** refuse `target_type` ∈ `CLOSED_ENTITY_TYPES` in the shared field-settings check (structure pages, gate, import). Then add the capability token on `EntityService` that the eighteenth review proposed, so raw writers fail closed.

**Test:** `no_reference_field_may_target_cards`.

### K4 (Low; suspected race). Consent and link outside the counter's commit.

**What.**

- In `cards.rs:1002-1017`, the card edit goes through `ctx.entities`, which moves the shared change counter at commit when `was_public || will_be_public`. `record_consent` runs *afterwards*, as a separate statement that moves nothing.
- In `:1037-1052`, a first save creates the card, which moves the counter when the card is public, and then `link()` commits, which moves nothing.
- Anonymous pages are keyed by that counter.

**Exploit / effect.** An account with a public card narrows `phone` from public to `own` and saves:

1. The edit commits and the counter moves.
2. Within the window, another instance renders `/cards/<id>` (or a byline page) under the *new* counter with the *old* consent, and caches it.
3. `record_consent` then commits without moving the counter.

The cached page keeps showing the phone until some unrelated write moves the counter, which on a quiet site can be days. The first-save case fails closed: the byline is missing until the next move.

**Fix (invariant: whatever decides a public page's content changes in the same commit that moves the counter):**

- Write the consent and the link inside the entity transaction, for example through a storage hook in the cards module.
- Or move the counter again after `record_consent` and `link` when the card is public before or after.

**Test:** a two-instance test that interleaves a render between the edit and the consent write; or, simpler, assert that the counter moved after `record_consent`.

### K5 (Low; suspected). Revision trimming can delete the current revision.

**What.**

- `prune_revisions` (`cards.rs:1128-1163`) keeps the five newest revisions by `created_at DESC, id DESC`, taking the time from the instance that wrote each one, and deletes the rest with raw SQL.
- `entities.revision_id` has no foreign key (`entity/src/schema.rs:42-61`).

**Effect.** With several instances whose clocks differ (minutes of skew are common without NTP), the current revision, written by a slow-clock instance, can sort below five older ones and be deleted. The card row then points at a missing revision: the card fails to load or edit (it shows as "not found" or as a conflict). A single instance with a clock step backwards does the same.

**Fix (invariant: trimming never deletes `entities.revision_id`):**

- Exclude the row's current (and pending) revision id explicitly.
- Prefer ordering by UUIDv7 `id` only within one writer, or by a monotonic per-entity sequence.

**Test:** `trimming_never_deletes_the_current_revision`, with backdated `created_at`.

### K6 (Low; confirmed by reading). Removing a language is destructive on a session alone.

**What.** Since H11, `language::save_settings` deletes every overlay document of a removed language in its transaction (`language/mod.rs:588-601`). `step_up_coverage` exempts it as content.

**Effect.** A stolen session, or one mis-click, irreversibly erases all configuration translations of a language. Re-adding the language does not bring them back, by design. H3's own invariant says "irreversible changes need the step-up".

**Fix:** require the step-up when the saved settings remove a language that has overlays. Or keep the overlays and rely on the read-time `translated()` check, which already hides them; that check alone also fixes H11.

### K7 (Info; design). Consent defaults.

- Under `authors`, a *new* card of an account holding `cards.publish_own` is pre-ticked "shown" (`Card.tsx:33`). A pre-ticked box is an opt-out, which many privacy regimes do not accept as consent.
- `Card.tsx:46` sends `agreed: card_settings.terms` with every own save. Fixing a typo therefore accepts any widened terms. The form shows the "behind" notice, but the account does not have to act on it.

The owner should decide whether widening needs an explicit tick.

### K8 (Info). `"none"` passes the server check but `Intl` refuses it.

`catalogue.rs:169` accepts `"none"` for `dateStyle` and `timeStyle`. `Intl.DateTimeFormat` accepts only `full`, `long`, `medium` and `short`, and throws a RangeError on `"none"`. The H5 fallback catches it, so nothing is blanked. But this contradicts the stated invariant that the server refuses whatever the browser throws on.

Also, `useGrouping: "false"` (a string) means "auto" in current engines and `true` in older ones.

### K9 (Info). An override can stop account mail.

A message pattern may span lines, and `forbidden_char` allows `\n` (`catalogue.rs:211`). An override of `mail-reset-subject` (or any `*-subject`) containing a line break makes `MessageBuilder` refuse the subject (`message.rs:156`). Password-reset and enrolment mail then fail for everyone in that language.

This needs `interface.override` and now a step-up. It is availability, not disclosure. Refuse line breaks in single-line message ids (`*-subject`, permission titles), or join subject lines with spaces when composing.

### K10 (Info). Documentation drift.

- **The eighteenth review's status table** (`2026-12-15-eighteenth-review.md:469-485`) still says "open" for J1–J12. `a76cb69` updated only the roadmap.
- **H9 test:** the seventeenth review's status (`:561`) and the roadmap's G3/G15 line (`ROADMAP.md:504`) say "no exploit test yet". `225ddd8` added `h9_a_pending_reference_is_not_listed_…` and `h9_a_file_only_a_pending_version_uses_…`.
- **`corlith-core/src/lib.rs:31`** ("Every generic path asks `is_closed_entity_type`; nothing else decides it"): listings, search and the API decide by their own lists, and field settings do not ask (K3).
- **`language/interface.rs:427`** says the languages are read under the lock, but it reads the cache.
- **The roadmap's J line** says "each seen failing with its guard reverted". This cannot be verified by reading.
- **The H7/H12 roadmap line** lists no H12 test, because none exists.

### K11 (Info; design). An administrator rewrites a public card's content.

J2's rule covers the published flag and the display name. An administrator covered by the takeover rule may rewrite a public card's biography or links. Those stay public under the account's name until the account notices. The edit is audited by field name, but the account is not notified. The owner should decide whether others' edits to a public card should turn it off, as a rename does.

---

## Part 4 — test quality

**New tests (seventeenth):**

- **`template::attack_catalogue_text_never_becomes_template_code`:** good. It bypasses the catalogue check with `Checked` built by hand, so it tests the builder itself, in the text and HTML parts, for both secrets, with the old fixed-marker form.
- **`a_quote_in_variant_text_does_not_hide_nesting`, `a_package_catalogue_cannot_hide_nesting`, `h2_…`:** run on a 128 KiB stack, so they are meaningful. They accept `catalogue-syntax` as well as `catalogue-too-deep`. That is correct for the reader, but it would also pass if a regression refused the text for an unrelated syntax reason.
- **`require_step_up_refuses_a_user_actor_without_origin`:** thorough.
- **`h3_plugin_code_and_passwords_need_the_step_up`:** `install` is called with `b"not a package"`, so the only assertion is that the step-up comes before parsing. That is fine.
- **Admin `h3_…` tests:** use `sign_in()`, and the delete and override tests also show success after a step-up. The plugin test uses a plugin that does not exist, so it shows only that the check comes first.
- **`g7_one_client_cannot_spend_every_visitors_search_share`:** asserts the per-client and per-network caps. It does not show the three-network bypass, which is documented.
- **H7 tests:** good for successors and recreation. There is no test for a rename onto an orphan, for an imported overlay without `of` (K2), or for H12.
- **`a_removed_override_is_not_restored_by_a_stale_save`:** good.
- **`h6_…`:** asserts `declared_title` on the matrix only.
- **`render.test.tsx` H18:** good.

**New tests (eighteenth, `kernel/tests/cards.rs`):**

- **`attack_a_plugin_cannot_read_or_write_cards`:** covers capability parsing, the manifest, five typed hooks and the five host calls through `KernelHost::with_access` (the wiring used in production). Good.
- **`attack_a_forged_card_is_not_any_accounts`:** covers both the unlinked case and the moved-owner case. Good.
- **`someone_elses_card_changes_under_the_takeover_rule_and_the_step_up`:** now asserts the `step_up` key and uses a real stepped-up origin (J8's test complaint is fixed).
- **`attack_an_administrator_cannot_turn_on_someone_elses_card`, `widening_…`, `authors_mode_…`:** assert what their names say.
- **`own_card_saves_are_rate_limited_and_private_saves_flush_nothing`:**
  - The counter assertions are real.
  - The limit assertion accepts any `Error::Validation(_)`, so a different validation failure passes.
  - It does not assert that trimming kept the *current* revision (K5).
- **`an_unlinked_card_is_swept_…`:** backdates `created_at` to test the grace period. It does not cover a racing first save or a referenced card (K3).
- **`an_import_without_the_card_bundle_keeps_it`:** good. It uses an operator import.
- **The `kernel/tests/cards.rs` `app()` helper** grants `cards.publish_own` to `authenticated`. `a_self_registered_account_cannot_publish_…` therefore builds its own app. Correct.

**Changed existing tests.** About 30 files changed `Actor::user(` to `Actor::unattended(`. I read every hunk of the `41dd1da..e7d48df` test diff:

- Before H3, `Actor::user(id)` had `session: None` and was **already step-up-exempt**. `unattended` keeps exactly that behaviour, so no test stopped testing a session path. None of the changed call sites built a session origin before.
- The one call site that does build a session origin (`Actor::unattended(manager.id).from_origin(Origin { bearer: Session, .. })`) still tests the session, because `from_origin` replaces the origin.
- `reset_site_key` with `unattended`: still reaches the operator refusal.
- `config_translation.rs` expected documents gained `of`: an intended change.
- `structure.rs`: formatting only.
- **None weakened.** The suite still has few session-path tests outside the H3/G4 files. That is the coverage gap the seventeenth review noted, not a weakening.

---

## Go / no-go

**(a) Pushing this tree to a public repository as pre-release software: go.**

- No High or Medium finding is open.
- The open items are recorded in the roadmap.
- Before pushing, fix K10's status tables so the public record does not claim J1–J12 are open, or that H9 has no test.
- The G8/H19 human-review items are not disclosure risks for a pre-release.

**(b) Giving `interface.override` to non-administrators: conditional go.**

- **Holds:** H1 is closed at the invariant (no catalogue text becomes template code, and no secret is an argument). H2 and H5 hold. Overrides now need the step-up, and H13 is fixed.
- **What the holder can still do:**
  - reword security and consent wording (H6 owner decision: sign-in, step-up, two-step, card audiences);
  - stop account mail (K9).
- Give it only to people trusted with that wording. Otherwise refuse overrides of `mail-*`, step-up, two-step and `admin-cards-*` ids to limited holders.

**(c) Installing package catalogues from untrusted authors: conditional go (for the catalogue part).**

- A catalogue can no longer crash the process (H2), inject mail code (H1) or blank pages (H5).
- It can still retitle its own permissions on the roles, text-format and token pages (H6 residual), though not on the grant matrix.
- Review the roles pages before granting a new package's permissions there.
- This says nothing about the package's *code*.

**(d) Public card pages with open registration: conditional go.**

- **Go** while `cards.publish_own` stays ungranted to `authenticated` (the default). Registration alone then publishes nothing, private saves flush nothing, and pages are `noindex`.
- **No-go** for granting `cards.publish_own` to every account until:
  - display names have uniqueness and reserved-name checks, or moderation (J5 rest);
  - K4 is fixed (stale public fields after narrowing).
- On a multi-instance site, fix K5 first in either case.

---

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| K1 | Step-up coverage guard drift; four false exempt reasons | Low | fix written (a `syn` check over every function taking an `Actor`, held proven on the syntax tree; the four reasons corrected), awaiting independent verification; handlers taking a `Principal` and the import's admin-side password remain (ROADMAP) |
| K2 | Imported overlays choose their own `of` | Low (partly latent) | fix written (a missing record refused, a mismatched one left out; orphans not adopted by a rename), awaiting independent verification |
| K3 | Reference fields may target `card` | Low | fix written (field settings, reference values, and the generic entity service refuses card writes), awaiting independent verification |
| K4 | Consent and link written after the counter moved | Low | fix written (in the save's transaction, before the counter), awaiting independent verification |
| K5 | Trimming can delete the current card revision | Low | fix written (the current revision is never trimmed; by revision id; in the save's transaction), awaiting independent verification |
| K6 | Language removal destroys translations on a session alone | Low | fix written (step-up when translations would be deleted), awaiting independent verification |
| K7 | Card consent defaults (opt-out, implicit acceptance) | Info | owner decision (ROADMAP) |
| K8 | `"none"` style accepted, `Intl` refuses | Info | fix written, awaiting independent verification |
| K9 | An override can stop account mail | Info | fix written (subjects single-line at check time and in the mail builder), awaiting independent verification |
| K10 | Documentation drift | Info | corrected (eighteenth status table, seventeenth H9/H6/H11/H12 rows, roadmap, the core crate's comment, the overrides' language read) |
| K11 | Administrators rewrite public card content | Info | owner decision (ROADMAP) |

The earlier findings this pass touched: J8 stays partly fixed (ROADMAP: the write under the lock is not contained); H6 now names permissions through one builder on the grant matrix, the API token scopes and the text-format page; H11's deletion of a removed language's overlays now also happens on import; J4's test asserts the limit's own refusal.

## To run when the machine allows

Use a separate target directory and run each database-backed test on every backend (PostgreSQL, MySQL, MariaDB, SQLite).

```
cargo test -p corlith-i18n
cargo test -p corlith-mail template
cargo test -p corlith-kernel --lib governance
cargo test -p corlith-kernel --test seventeenth_review --test cards --test config_translation
cargo test -p corlith-admin  --test seventeenth_review --test cards
npm --prefix frontend test -- render messages cards people
```

Revert each guard named in the roadmap's H and J lines, and confirm that its exploit test fails. This was claimed and not observed.

**Exploit tests to write first:** K3, K5, K2, then K4.
