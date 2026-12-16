# Sixteenth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `aa28ea8` with `git show`, `git diff f1f3027 aa28ea8`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.**

1. The fifteenth-review fixes: F1–F17, F19, F20 and F24; the `fifteenth_review.rs` test files; the roadmap's "Open items". This includes the existing tests the fix changed:
   - three tests in `crates/corlith-admin/tests/two_step.rs`;
   - `fourteenth_review.rs` `e3_…`;
   - `listings.rs` `item_addresses_…` and `access_hooks_decide_…`.
2. Review stages:
   - the entity crate's `0003_stages`, `save_pending` and `promote`;
   - the kernel `stages` module, the save guard and its task-local tickets;
   - the generated `stage_move.*` permissions, the own-work rule and `EntityAccess` routing;
   - schedules, the API's `stage` and `moves`, and the admin pages and queue.
3. Search and events:
   - the `corlith-search` crate;
   - the kernel `search` and `events` modules;
   - `/search`, the search piece, `/api/v1/search`, the admin text filter and the events pages.
4. The authority gate's lock declarations: the roadmap item marked "Needs human review".
5. The integration commits `284d387..aa28ea8`.

Line numbers are at `aa28ea8`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, browser, database or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, "fixed" here means "fixed by reading". The exploit tests named in the roadmap still have to be seen to fail with each guard reverted.

**How the work was split.** Three delegated passes each read one area independently:

1. the F fixes;
2. review stages;
3. search and events.

I did item 4 (the gate) myself, and spot-checked the delegated passes against the source:

- `bundle_rename.rs` (no stage handling at all);
- `paths/changes.rs:836-893` (a pending save writes the manual alias, the metadata and the menu);
- `host.rs` `entity_save` (it calls `EntityService::update` directly);
- `admin/people.rs:156-195` (no step-up);
- `events.rs:890-898` (the capture queue drops the oldest entry);
- `governance/mod.rs:1233-1278`, `:1594-1612` and `:2027-2133`;
- `stages/mod.rs:436-504` and `stages/config.rs`;
- `language/mod.rs:412-470`;
- `cache/chain.rs`.

---

## Summary

- **Fifteenth-review fixes:**
  - **Fixed at the invariant (by reading):** F1, F3 (CSS side), F6, F7, F8, F9, F12, F13, F14, F15, F16, F19 and F24.
  - **Fixed, with a documented residual:** F20 (a translation published once and later hidden still steers suffixes) and F17 (`session::login` is still `pub`).
  - **Fixed at sign-in, with residuals:** F2 (G10, G20, G22).
  - **Fixed for re-show, with a residual:** F4: confirmation is not throttled (G11).
  - **Reported path only:**
    - F5: history is cleared only on explicit sign-in and sign-out (G12).
    - F10: a stolen session still creates a lasting administrator (G4).
    - F11: deleting a marked role bypasses the guard (G9).
  - **No changed existing test was weakened.**
- **Review stages:**
  - **What holds:** the save guard and its tickets are sound for every writer that goes through `EntityAccess`, and `promote` and `save_pending` are compare-and-swaps.
  - **What fails:**
    - Renaming a staged content type silently takes it out of its stage set (G1).
    - A pending save publishes its manual alias, page metadata and `noindex` at once. That leaks embargoed text and bypasses review (G2).
    - Files named only by a pending version break the review, then are collected (G3).
    - Plugin host writes change live content without review, and the next promotion silently reverts them (G5).
- **Search:**
  - **What holds:** I found no confidentiality leak. Hidden items, translations, pending versions and hidden field text do not affect results, scores, snippets or totals, apart from a weak window oracle (G16).
  - **What fails:** cost. One request makes up to about 1000 per-row decisions, enough to drain a plugin access module's admission budget, which then fails closed for every anonymous view (G7).
- **Events:**
  - Anonymous requests can push real warnings out of the capture queue and the retention window (G6).
  - Redaction is shape-based, with several gaps (G18). No current call site was found to emit a secret.
- **The gate's lock declarations (G8):**
  - The languages' declaration has been silently dropped since `21bce09`, and stage moves are never declared under the lock.
  - On a site with several instances, a limited role administrator can revoke move grants it does not hold, which breaks the gate's "take away only what you could give" rule. It cannot grant or keep anything it should not.
  - Rated Low on a site with several instances, and Info on one instance.

**Counts (new findings):** 0 High, 3 Medium, 5 Low-Medium (two partly suspected), 13 Low (four suspected), 11 Info.

---

## Part 1 — fifteenth-review fixes: verdicts

| ID | Verdict | Evidence (`aa28ea8`) | Bypass / what remains |
|---|---|---|---|
| F1 | **Fixed at the invariant** | `kernel/listings.rs:1014-1020` (`scan_budget` ≤ 200); `:1032-1038` (while hooks decide, no `after` means page 0); `:1076-1121` (loop bounded, OFFSET from the sealed position); `:1232-1326` (seal and resume). The continuation key is its own kv key (`listings/continuation_key`), not the two-step key. Associated data: listing, canonical input or API fingerprint, parameter, language, viewer id. A forgery costs one kv read and one AES-GCM open, with zero hook calls. | Info: continuations never expire, and every anonymous visitor shares the empty-viewer scope (G27). The cost per request stays bounded. No per-client budget (documented). |
| F2 | **Fixed at sign-in; residuals** | `kernel/two_step.rs:144-171` (`Need::Proof`), `:292-318`. `governance/two_step.rs:414-439` (issue), `:453-490` (mailed offer), `:313-331` (remove refused while required). `auth/two_step.rs:432-439` (80-bit codes), `:915-959` (HMAC under an enrolment-purpose key, bound to the user id; replaces the previous code; 15 min mailed, 24 h issued), `:979-1001` (single use by a conditional DELETE with expiry), `:857-910` (second-step throttle). | **G10:** a user administrator can mail itself the code by changing the target's email. **G20:** voluntary enrolment of a not-yet-required account is password only. **G22:** the mailed code is plaintext in the job payload. On a site with no mail, an administrator has no way to issue a code; only the command line can (`cli/user.rs:154-165`). There is no insecure fallback. Anyone with the password can replace a *mailed* code (a nuisance, documented); an issued code is not replaced. |
| F3 | **Fixed at the invariant for clipping, covering and moving by focus rules** (CSS confirmed; rendering suspected) | `FocusRing.tsx:26-69`. The ring is a sibling of the themed root (`SiteShell.tsx:119`, `:177`). `app.css:278-300`: the protect layer adds `transform/translate/scale/rotate: none`, and the root gets `isolation: isolate; z-index: 0`, so nothing themed stacks above the ring. `:309-337`: the ring is `position: fixed` with z-index 2147483647. `theme/css.rs:391-414` (refusal list), `:1605-1615` (scoping to `.corlith-themed`), `:1681` (`corlith-` classes refused). | **G19 (suspected):** an ordinary (non-focus) rule such as `display: contents`, or off-screen placement, gives the target no usable box, so the ring is drawn elsewhere. Info: a theme can draw a decoy two-tone ring with `box-shadow`. Public pages use no top layer (`dialog` or `popover`). The theme test checks text only; rendering is checked by e2e only. |
| F4 | **Fixed at the invariant for re-showing the secret**; confirming now needs the password | `admin/two_step.rs:244-256` (a `GET` shows no secret), `:316-351`; `kernel/two_step.rs:399-431`; `governance/two_step.rs:221-233` | **G11:** confirmation is not throttled. |
| F5 | **Reported path only** | `admin/two_step.rs:77-79` (`sealed`), `admin/api_tokens.rs:61`; `http/session.rs:274-300` (cleared at login and logout); `inertia/mod.rs:412-433` | **G12:** history is not cleared when the session ends by an epoch move elsewhere or by expiry. |
| F6 | **Fixed at the invariant** (never replaced implicitly) | `governance/mod.rs:291-325`. `reset_site_key` (`:364-404`): operator only, needs `--yes`, audited, and removes what the key protected. `cli/db.rs:54+` | The key still lives in the database (documented). Info: a reset removes every authenticator without a notice mail (G30). A *readable but wrong* key, for example from another backup, still answers 500 to every enrolled account. |
| F7 | **Fixed at the invariant** | `paths/store.rs:731-760` (`taken` counts claims), `:921-1001` (claims under `lock_writes`), `:1384-1390` (redirect refusal); `kernel/listings.rs:236-245`, `:339-409` (claims in the gate's transaction); import `governance/mod.rs:2746` | Info (G29): a site with a legacy shadowed alias or nested listing, adopted unchecked at start, fails *every* config import until it is fixed by hand. |
| F8 | **Fixed** | `auth/two_step.rs:813-828`, `:894-907`; `governance/two_step.rs:548-584` | Someone with the password can block the owner's authenticator for a day (documented); recovery codes still work. |
| F9 | **Fixed at the invariant** | `paths/resolve.rs:259-272`; `paths/mod.rs:964`, `:1164`; `paths/changes.rs:855` | — |
| F10 | **Reported path only** | A current code is now required for start, recovery codes, remove, reset and issue (`governance/two_step.rs:123-165`). Token creation requires it only in the admin handler (`admin/api_tokens.rs:133-139`); `governance::api_tokens::create` does not enforce it. | **G4.** Password only: config import (`admin/config.rs:205`), and plugin enable, approve, settings, recover and revoke (`governance/plugins.rs:426`, `:472`, `:566`, `:739`, `:1057`). **No step-up at all:** creating or updating people (password, email, roles: `admin/people.rs:156-195`), role and permission changes, token revocation, cancelling a setup. |
| F11 | **Reported path only** | `governance/mod.rs:1614-1649` (`administrator_holds`), used only on role update (`:2337-2344`) | **G9:** `delete_role` (`:2382-2433`). |
| F12 | **Fixed** | `listings.rs:609-624` (`corlith_paths::encode`) | — |
| F13 | **Fixed** for reference filters | `listings.rs:1127-1181`, used in `count` (`:995`) and `run` (`:1049`) | The author filter takes any account id (documented). |
| F14 | **Fixed** | `governance/mod.rs:2704` (`&after`) | The new `search::check_import(&documents.0, …)` (`:2708`) repeats the archive-only pattern (G28). |
| F15 | **Fixed** (several instances suspected) | `themes/serve.rs:104-114`; `themes/mod.rs:472-492` | Each miss still costs one `decision_epoch` read. Correct only while every theme-settings change moves the decision epoch (gate commits do, `governance/mod.rs:1106`). |
| F16 | **Fixed** | Two-tone ring (`app.css:309-321`), with a forced-colours fallback | — |
| F17 | **Fixed for the kernel** | `principal.rs:72`; `sign_in` is crate-private. Only `principal.rs:77` calls `session::login`. | `session::login` stays `pub` (accepted on the roadmap). |
| F19 | **Fixed** | `paths/store.rs:381` (`COUNT(DISTINCT entity_id)`) | — |
| F20 | **Fixed for never-published translations** | as F9 | The residual is documented. |
| F24 | **Fixed** | `corlith-listing/src/lib.rs:81`; `definition.rs:478` | Info: a stored listing already using one of the new reserved keys now fails to parse. |

**Changed existing tests: none weakened (confirmed by reading).**

- **`two_step.rs` `the_way_back_from_a_refused_code_is_the_security_page`:** now sends the password and asserts the secret is not shown again. This is stricter, and follows from F4.
- **`two_step.rs` `the_security_page_sets_up_replaces_and_removes_an_authenticator`:** confirming sends the password, and new recovery codes and removal use a second-step code. This follows from F4 and F10.
- **`two_step.rs` `attack_skipping_the_setup_a_role_requires`:**
  - It asserts `enrolment` is null at the proof stage, and enrols with an issued code.
  - A removal while the role requires two-step now expects `REQUIRED_STAYS`, and the account stays signed in and enrolled. This follows from F2's "refuse" design, which replaces "sign out".
- **`fourteenth_review.rs` `e3_…` and `listings.rs` `item_addresses_never_name_a_hidden_translations_alias`:**
  - They first assert that a never-published translation has no alias. This check is new.
  - They then publish and unpublish the translation, so a hidden alias exists.
  - The original hidden-alias assertions still run against it.
- **`listings.rs` `access_hooks_decide_every_row_and_withhold_the_total`:** `?page=2` became `?after=<continuation>`, which follows from F1. The F1 test covers deep pages.

**The `fifteenth_review.rs` tests exercise their guards, by reading.**

- Each admin test asserts the refused behaviour.
- The F1 test counts hook calls and asserts that a forged cursor costs nothing.
- Gaps:
  - F10 does not cover people or role changes, or a reset of another account.
  - F11 does not cover deleting a role.
  - F4 does not cover guessing the code at confirmation.
  - F5 does not cover an epoch move.
  - The theme test checks the text of `app.css` only.

---

## Part 2 — new findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| G1 | Renaming a staged content type takes it out of its stage set: direct publishing, orphaned pending versions, and a revert that copies embargoed content into the row | Medium | confirmed by reading |
| G2 | A pending save applies the manual alias, page metadata, `noindex` and menu place at once: embargoed text goes public without review | Medium | confirmed by reading |
| G3 | Files named only by a pending version: the reviewer's promotion is refused at once, and the files are collected after the grace period | Medium (availability, integrity) | confirmed by reading |
| G4 | F10 bypass: a stolen session alone creates a lasting, enrolled administrator account | Low-Medium | confirmed by reading |
| G5 | Plugin host writes change the live content of a published staged item without review; the next promotion silently reverts them | Low-Medium | confirmed by reading |
| G6 | Anonymous requests push real warnings out of the events capture queue and the retention window | Low-Medium | confirmed by reading |
| G7 | One search makes up to about 1000 per-row decisions; with a plugin access module this can drain its admission budget, which fails closed site-wide for anonymous visitors | Low-Medium | cost confirmed by reading; plugin budget effect suspected |
| G8 | The gate's lock declarations: languages dropped, stage moves never declared; a limited actor revokes move grants it does not hold (several instances) | Low (several instances); Info (one instance) | confirmed by reading |
| G9 | F11 bypass: a limited actor deletes a marked role an administrator holds | Low | confirmed by reading |
| G10 | F2 residual: a user administrator obtains an enrolment code by changing the target's email | Low | code path confirmed; the verification step suspected |
| G11 | F4 residual: confirming a new authenticator is not throttled | Low | confirmed by reading |
| G12 | F5 residual: history is not cleared on epoch moves or expiry | Low | server side confirmed; browser behaviour suspected |
| G13 | `pending_chain` fails open past `MAX_WALK`: early pending revisions become visible | Low | confirmed by reading |
| G14 | Editing a move keeps its grants while widening what they allow; moves into live stages are not restricted | Low | confirmed by reading |
| G15 | A pending version's references are invisible to `restrict` and `set_null` | Low | confirmed by reading |
| G16 | Search's 500-row window is filled before the hook decisions: hook-hidden matches push visible results out | Low | confirmed by reading |
| G17 | Symbol "letters" such as U+1F150 make a 500 on MySQL/MariaDB and SQLite full-text queries | Low | suspected |
| G18 | Event redaction misses several secret shapes | Low (latent) | confirmed by reading |
| G19 | F3 residual: the focus ring is drawn elsewhere when an ordinary rule leaves the target no box | Low | suspected (browser) |
| G20 | Voluntary enrolment of a not-yet-required account takes the password only | Low (needs an owner decision) | confirmed by reading |
| G21 | Whether a pending version exists leaks to people who may not see it | Low | confirmed by reading |
| G22–G32 | See Info | Info | see each |

### G1 (Medium; confirmed by reading). Renaming a staged content type takes it out of its stage set.

- **What:**
  - `rename_locked` (`crates/corlith-kernel/src/bundle_rename.rs:44-125`) moves grants, displays and plugin bindings, but never `stage_set.*.bundles`. `bundle_rename.rs` does not mention stages at all.
  - `StageService::for_bundle` matches the literal name (`stages/mod.rs:459-472`).
  - From then on, `EntityAccess` routes the type as unstaged (`access.rs:1239`, `:1422`, `:1508`), and the guard returns nothing (`stages/mod.rs:582-587`).
  - The config check that refuses to take a content type with pending versions out of a set (`stages/config.rs:96-107`) is never reached.
  - It needs only `structure.administer`, not `stages.administer`.
- **Exploit:**
  1. A structure administrator renames `article` to `post`.
  2. Any editor with the type's ordinary publish permission now publishes directly: no move, no move permission, no own-work rule.
  3. The pending versions are orphaned. The edit form loads the pending version (`load_latest`) and sends its revision id, so the unstaged edit always reports a conflict, and the item cannot be edited.
  4. The unstaged `revert` (`access.rs:1506-1552`) does not call `hidden_revisions`. An editor who knows a pending revision's id can therefore revert the item to it, which copies embargoed content into the public row.
- **Fix (invariant: whether a row is staged never depends on a name another change can move):**
  - Rename the bundle inside every covering set, in the rename's transaction under the gate, or refuse the rename while a set covers the type.
  - Route any row with `pending_revision_id` or `stage` set through the staged path, failing closed when no set is found.
  - Make the unstaged `revert` refuse revisions that are not ancestors of the current row.
- **Exploit test (`crates/corlith-kernel/tests/stages.rs`):** `renaming_a_staged_type_keeps_its_stages`.
  1. A set covers `article`. Create an item.
  2. Rename `article` to `post`.
  3. A plain update with `published = true` is refused (`NEEDS_A_MOVE`), and `for_bundle(post)` is `Some`.

### G2 (Medium; confirmed by reading). A pending save applies the item's public settings at once.

- **What:** after every content form save (`admin/content.rs:592`, `content_paths.rs:146`), `paths::apply_form` (`paths/changes.rs:809-893`) writes:
  - the manual alias (`:841-849`), or removes it (`:850-852`);
  - page metadata, `noindex` included (`:885-889`);
  - the menu place (`:890-892`; this needs `menus.administer`).

  It does this even when the save wrote only a pending version. Since `3d68435`, only the *generated* alias follows the current row. `parse_form` (`:739-800`) checks nothing for an alias or metadata beyond permission to edit the item. The roadmap calls this an item setting, not version content.
- **Why it matters:** this is a leak of embargoed information *and* a review bypass. A manual alias and a meta description are rendered publicly. Under review stages, content an author cannot publish is exactly what is under embargo.
- **Exploit:**
  1. A contributor who holds only `submit` edits a published item with `path = {manual: true, alias: "acme-merger-announced"}` and `meta.description = "Acme to acquire X on 1 January"`.
  2. The body waits for review, but the live page answers at once at `/acme-merger-announced` (the old alias probably becomes a redirect) with that description in its `<meta>` and in shares.
  3. With `noindex = true`, the same contributor takes the live page out of search engines. Removing the manual alias changes its public address.
- **Fix (invariant: for a staged item, nothing visible to the public changes until a version becomes current through a move):**
  - Store the alias, metadata and menu intents with the pending revision, and apply them in `promote`.
  - Until that exists, refuse `path`, `meta` and `menu` changes in a save that writes a pending version, unless the actor holds a move into a live stage.
- **Exploit test (`crates/corlith-admin/tests/stages.rs`):** `a_pending_save_changes_no_public_address_or_metadata`.
  1. A published staged item.
  2. A submitter `PUT`s a new title, a manual alias and metadata.
  3. `alias_of` and `item_meta` are unchanged, and an anonymous `GET` of the new path is 404.

### G3 (Medium, availability and integrity; confirmed by reading). Files named only by a pending version.

- **What:**
  - `save_pending` (`entity/service.rs:219-266`) never runs `after_save`, so `entity.saved` → `sync_references` does not run, the file stays temporary, and `insert_pending` writes no index rows.
  - `media/hooks.rs:225-228` treats a file as "already referenced" only when `before` holds it *and* it is permanent.
  - `may_newly_reference` (`:169-180`) then requires the writer to own the file or hold media `administer`.
- **Exploit or accident:**
  1. Bob uploads an image into a pending version.
  2. Carol, the reviewer, makes any move or save on it. The save is validated as Carol (`as_author`) and fails at once: "references a file that belongs to someone else".
  3. After `gc_grace_secs` (default 6 h), the file is deleted. Nobody can promote the version any more, and the upload is lost.
  4. The roadmap names only the collection half of this.
- **Fix (invariant: a pending version's references are real references):** index references and file usage for the pending revision, with a "pending" usage kind. Count files the pending version already names as already referenced. This also fixes G15.
- **Exploit test (`crates/corlith-kernel/tests/stages.rs`):** `a_reviewer_promotes_a_pending_version_with_the_authors_upload`.
  1. Bob uploads and saves pending; Carol's `publish` succeeds.
  2. A variant runs `collect_garbage` with grace 0 before the promotion, and the file survives.

### G4 (Low-Medium; confirmed by reading). F10 bypass: a stolen session alone creates a lasting administrator.

- **What:**
  - `people::create` and `people::update` (`crates/corlith-admin/src/people.rs:156-195`) need only `user.administer` and a session, with no step-up.
  - Accounts an administrator creates are stored with `email_verified_at = now` (`auth/user.rs:575-598`).
  - When that account signs in, `Need::Proof` mails the enrolment code to whatever address the creator chose (`governance/two_step.rs:453-490`, `mail.rs:386-388`).
- **Exploit:**
  1. With a hijacked full-authority session, and neither the password nor a code, `POST /admin/people` with role `administrator` and the attacker's own mailbox and password.
  2. Sign in as that account and enrol with the mailed code.
  3. The attacker now has a lasting administrator with its own second factor, which outlives the stolen session. F10 now demands a code for an API token, which is a weaker form of persistence than this.
- **Related:** `PUT /admin/people/{self}` also sets one's own password without the current one.
- **Fix (invariant: while the actor has an authenticator, every change that mints a credential or authority needs password plus code, enforced in the governance functions, not the handlers):**
  - `create_user` and `update_user` when they set a password, an email or roles;
  - role and grant changes;
  - `api_tokens::create`;
  - config import;
  - plugin approvals and settings.
- **Exploit test (`crates/corlith-admin/tests/fifteenth_review.rs`):** `attack_a_session_alone_cannot_create_a_lasting_administrator`. An enrolled administrator's session creates an administrator with no password or code. The answer is a 422 on `otp`, and no account exists.

### G5 (Low-Medium; confirmed by reading). Plugin host writes change live staged content.

- **What:**
  - `host.rs` `entity_save` (around `:306-341`) calls `EntityService::update` directly.
  - The guard (`stages/mod.rs:611-619`) checks only status and stage, so title and field changes reach the published row at once.
  - `promote` (`entity/service.rs:291-298`) builds the new revision from `current.clone()` plus the pending data, without checking that the row is still the pending version's parent. A plugin's edit made in between is therefore reverted silently. The same holds for `set_null` detaches from deletes (`:511-576`).
  - Plugin revisions have no `author_id`, so a plugin edit made for a user never counts as that user's work.
- **Exploit:** a plugin with `entity:write:content` (or a plugin endpoint a user drives) edits a published article's body. The edit is public at once, without review; the next promotion silently undoes it.
- **Fix (invariant: every content change to a staged item goes through a move):**
  - Route host writes of staged items to `save_pending` in the starting stage, with the plugin as the author. At minimum, refuse host writes that change a published staged row's content.
  - Make `promote` compare-and-swap on "row revision is the pending version's base", or merge explicitly.
- **Exploit test (`crates/corlith-kernel/tests/stages.rs`):** `a_plugin_write_of_a_published_staged_item_waits_for_review`. A host `entity_save` of a new title leaves the row's title unchanged and creates a pending version.

### G6 (Low-Medium; confirmed by reading). Anonymous requests push real warnings out of the events log.

- **What:**
  - `capture` (`crates/corlith-kernel/src/events.rs:890-898`) drops the *oldest* queued entry when the queue is full (`MAX_CAPTURED`). The queue is drained every two seconds.
  - Flood control is per (source, code), and every captured log is code `"log"` (`:881`), so one crate's warnings share one key (`:429-454`).
  - The prune keeps the newest 10 000 rows (`:673-715`).
  - Anonymous requests can produce warnings at will:
    - a CSRF failure (`corlith-http/src/csrf.rs:92`, `api/auth.rs:157`);
    - `sign_in.throttled` (`admin/auth.rs:83-92`);
    - throttle warnings (`auth/throttle.rs:237`, `:246`).
- **Exploit:**
  1. More than 1000 tokenless `POST`s within one drain interval leave only CSRF warnings in the queue. In that interval, a plugin breaker opening, a security-critical plugin being held, or a 500 is reduced to one "N dropped" count.
  2. Thirty such warnings a minute per crate fill that crate's admission share, so the real warnings appear only as a "held back" count with no detail. The same applies to `sign_in.throttled` during a real brute force.
  3. At about 100 records a minute per process, the prune evicts every earlier genuine record after about 100 minutes.
  4. Standard-error logs and the audit log are unaffected.
- **Fix (invariant: what visitors trigger never displaces what they do not):**
  - Admit per key at capture time, dropping the newest entries of the flooding key.
  - Key captured logs by target and callsite.
  - Give security-relevant codes (plugin faults, 5xx, throttling) a reserved quota and retention.
  - Aggregate anonymous-triggerable codes into counters per network.
- **Exploit tests (kernel `events` unit tests):**
  - `a_flood_of_csrf_warnings_never_drops_a_plugin_fault`: one `corlith_plugin` warning, then 1500 CSRF warnings, then a drain. The plugin warning is stored with its detail.
  - `prune_keeps_security_events_under_anonymous_volume`.

### G7 (Low-Medium; cost confirmed by reading, plugin budget effect suspected). Search cost per request.

- **What:**
  - Each search examines up to 500 rows per type, for both `content` and `term`, whatever page is asked for (`crates/corlith-kernel/src/search.rs:1014-1059`).
  - Every row goes through `allows` (`:1113-1119`). That issues one database query per row and dispatches `restrict_query` again (`access.rs:992-999`). A translation costs a `get_raw` and another decision (`:1031-1037`).
  - Guarded types also cost a hooked load, `visible_fields` and a render (`search.rs:1190-1197`).
  - The roadmap acknowledges up to 1000 decisions per request.
  - The budget is 30 a minute per IPv4 address or IPv6 /64 (`media/src/work.rs:103-114`), per process. A /48 gives 65 536 budgets.
- **Exploit (the plugin part is suspected):**
  1. On a site with an `entity.access` or `restrict_query` plugin, searches for common prefixes from rotated /64s each make about 1000 distinct plugin calls. The decision cache misses because every payload is different.
  2. A few searches use up the plugin's anonymous admission partition (`corlith-plugin/src/admission.rs:42-48`).
  3. Every anonymous view decision then fails closed for the rest of the interval: pages answer not found site-wide.
- **Fix (invariant: a search's database and plugin cost is bounded by the page it shows):**
  - Skip the per-row re-check for rows that the restricted query itself returned.
  - Decide in score order and stop at `page_end + 1` decided hits, or cap decisions per search.
  - Charge budgets per /48 as well as per /64.
  - Charge search's plugin calls to their own partition.
- **Exploit test (`crates/corlith-admin/tests/search.rs`):** `one_search_calls_access_hooks_at_most_bounded_times`. A counting access hook and 600 matching items; one anonymous search; the hook calls and queries stay within the bound.

### G8 (Low on a site with several instances, Info on one; confirmed by reading). The gate's lock declarations.

This is security-critical kernel code, written for a human reviewer.

- **What:**
  - `Governance::on_lock_declare` (`governance/mod.rs:1233-1235`) stores one callback in a `OnceLock`; `set` silently ignores any later one. `AppBuilder::build` registers the text formats' declaration (`app.rs:930`) and then the languages' (`app.rs:998`), which is dropped.
  - This is not new: the languages' declaration has been dropped since languages were added (`21bce09`); at `f1f3027` the gate was already a `OnceLock` with the same two registrations.
  - Stage moves are declared only when `StageService::sets()` runs (`stages/mod.rs:436-456`, `:484-504`). It runs at start (`app.rs:1153`), after a set change on the changing instance, *after* `lock.release()` (`stages/config.rs:265`, `:301`), and on staged-content writes, the content form and the stage pages.
  - Languages are declared on every `settings()` call (`language/mod.rs:412-438`), which runs during language resolution on almost every request.
  - With the chain cache, another instance sees an invalidation within `sync_interval_ms` (default 1 s, `cache/chain.rs:11-15`) *of its next read*.
- **What the registry decides in the gate:**
  1. **Grants:** `apply_grants` (`governance/mod.rs:2053-2056`) and `grant` (`:2160-2165`) refuse an undeclared id. A limited actor additionally needs to hold the permission, and it must not be restricted (`:2061-2071`). Stage moves and translate permissions are not restricted.
  2. **Revocations by a limited actor** (`:2079-2097`): a permission that is *undeclared on this instance* is skipped (`continue`, "confers nothing"). The actor need not hold it.
  3. **Role assignment** (`beyond`, `:1603-1609`): an undeclared permission makes the role "beyond" the actor, so the assignment is refused (fail closed).
  4. **Retirement** (`revoke_retired`, `:1176-1201`) reads stored grants and ignores the registry. It runs in the change's own transaction, so it is consistent.
- **What a limited role administrator can do:**
  - **Revoke what it could not give (the only integrity break).**
    - Instance B started before a set or move was created on instance A. B has served no staged-content write and no stage page since, so the move is undeclared on B. The admin role and grant pages do not read the stage sets.
    - A limited actor holding only `role.administer`, whose request lands on B, saves `reviewer`'s grants without `stage_move.news.publish`. Rule 2 skips the check, and the grant is revoked.
    - The window on B is unbounded: it lasts until a staged write or a stage page runs *on B*.
    - For translate permissions, the window is at most the time between B's language resolution at the start of the request and the gate's lock (plus `sync_interval_ms`), so practically nil.
    - Effect: reviewers and publishers lose their moves, or translators their languages. This is a disruption of the editorial workflow, audited as `role.grants` under the actor's name. It escalates nothing.
  - **Grant what it should not: no.**
    - A move removed on A has its grants retired in the same transaction, so the limited actor no longer holds it and B refuses its grant ("not held").
    - Only a *full-authority* administrator can grant a just-removed move on a stale B. That grant then survives as a dead grant, and comes back to life if a move of the same name is created later.
    - That is a trusted actor's confused-deputy error (Info), not an attack.
  - **Keep what it should not: no.** Unchanged grants are not checked either way, and retirement ignores the registry.
  - **Availability:** on a stale B, grants of a new move are refused (rule 1), and so are role assignments of roles that confer it (rule 3). Both fail closed.
- **On one instance:** stage sets are re-declared right after the lock is released. Between the commit and that call, only a full-authority actor can act on the stale registry (the dead-grant case above). If `sets()` fails after the commit, the save reports an error although it was stored, and the registry is stale until the next read.
- **Rating:**
  - **Low** on sites with several instances: it breaks a stated gate invariant ("a limited actor may take away only what it could give"), but only for removal, and with no escalation.
  - **Info** on one instance.
  - Neither permission family is restricted. That is a design point in its own right (G14).
- **Why the `Vec` failed on MySQL:** not determined by reading.
  - The text formats' declaration already reads `config` on the lock's transaction (`text.rs:606-609`), so the extra statements do not change when InnoDB's REPEATABLE READ snapshot is first taken.
  - The failing check is `plugins.rs:944-955` (`lock_gate`: four attempts comparing `stored_revision` with this process's revision).
  - Hypothesis (suspected): the longer lock transaction widens a race in which another instance's plugin state write, or its `refresh`, lands outside the gate's lock. That uses up the four attempts. If so, the race exists without the extra declarations too and is only made more likely. It must be understood before the gate changes.
- **Fix (invariant: every grant decision about a permission derived from configuration is made against the configuration the lock's transaction reads):**
  1. **Independent of the registry, now:** in `apply_grants`, a limited actor's revocation of an *undeclared* permission requires holding it, exactly as for a declared one. Delete the `continue` at `:2082-2084` for `Authority::Limited`. This closes the only integrity break without touching the lock.
  2. **Then:** make the declarations a `Vec`, all run under the lock. Alternatively, cheaper and avoiding extra reads on every lock: in `apply_grants`, `grant` and `beyond`, resolve ids with a configuration-derived prefix (`stage_move.`, the translate prefix) against the documents read on `g.db()` at that point. Only the changes that name such ids pay for it.
  3. `on_lock_declare` must not drop silently: make a second registration a start-up error (`debug_assert` is not enough), or accept a list.
  4. Optional hardening: declare stage moves before `lock.release()` in `stages::config::save`, `delete` and the import, from the lock's database. The same for languages.
- **Exploit tests (`crates/corlith-kernel/tests/stages.rs`, using the existing two-instance helper of `sixth_review`), on every database:**
  - `attack_a_limited_actor_cannot_revoke_a_move_declared_elsewhere`:
    1. Instances A and B share one database. B has started.
    2. On A, create set `news` with move `publish`, and grant `stage_move.news.publish` to `reviewer`.
    3. On B, which has not read the sets since, a limited actor holding only `role.administer` saves `reviewer`'s grants without the move. Expect a 422 (`REVOKE_NOT_HELD`), with the grant still stored.
  - `a_move_created_elsewhere_can_be_granted_here`: an administrator on B grants the new move. Expect success.
  - `a_move_removed_elsewhere_cannot_be_granted_here`: A removes the move; an administrator on B grants it. Expect a 422, and no dead grant.
  - The same three for a language's translate permission.
  - Mutation check: restore the `continue` and confirm the first test fails.

### G9 (Low; confirmed by reading). F11 bypass through deleting a role.

- **What:** `delete_role` (`governance/mod.rs:2382-2433`) checks only `beyond` for a limited actor. The role's two-step mark is deleted with it, so the administrators who hold the role are no longer required to use two-step sign-in. That is the unmark F11 forbids.
- **Exploit:** a `role.administer` holder deletes a marked role `editor` that an administrator holds and whose permissions the actor holds.
- **Fix:** route every change to a role's mark or existence through one check that refuses a limited actor when `administrator_holds`.
- **Exploit test:** `attack_a_limited_actor_cannot_delete_a_marked_role_administrators_hold`. Expect a 403, and the administrator is still required to use two-step sign-in.

### G10 (Low; code path confirmed, the verification step suspected). F2 residual: getting an enrolment code by changing the email.

- **What:** issuing a code needs `user.two_step.reset` and a step-up (`governance/two_step.rs:349-372`). A limited `user.administer` actor who covers a required, un-enrolled target's roles can instead:
  1. set the target's email and password, which takes no step-up (G4);
  2. confirm the new address;
  3. sign in as the target, receive the mailed code, and enrol.

  Enrolled targets stay protected.
- **Fix:** while an account must enrol, a change of its email or password by anyone else voids pending codes and requires `user.two_step.reset`. Or mail enrolment codes only to an address the account confirmed itself.
- **Exploit test:** `attack_a_user_administrator_cannot_mail_itself_an_enrolment_code`.

### G11 (Low; confirmed by reading). Confirming a new authenticator is not throttled.

- **What:** a wrong code at confirmation returns `INVALID_CODE` with no throttle record (`governance/two_step.rs:221-264`, `auth/two_step.rs:640-661`). A correct password step-up clears its own failure count.
- **Exploit:** someone with the password and a copy of the session, while the victim has a replacement in progress (`SETUP_KEY` lives in the shared session), guesses codes. Three of 10⁶ codes are valid in any 30 seconds, for ten minutes, limited only by the password hash's cost. Success hands over new recovery codes.
- **Fix:** run confirmation codes through the second-step budget, and void the setup after N wrong codes.
- **Exploit test:** `attack_a_copied_session_cannot_guess_the_new_authenticators_code`. After five wrong codes, the right code is refused and the setup is gone.

### G12 (Low; server side confirmed, browser behaviour suspected). F5 residual.

- **What:** `clear_history` is set only in `session::login` and `logout` (`corlith-http/src/session.rs:274-288`).
- **Exploit:** a session ended by a password change elsewhere, a two-step change or the idle timeout leaves the tab's history key in place. On a shared computer, Back restores the recovery codes or the secret.
- **Fix:** when a request's session names an account whose epoch moved, or the session has expired, set `clear_history` on the response.
- **Exploit test:** `secret_pages_are_cleared_when_the_session_ends_elsewhere`.

### G13 (Low; confirmed by reading). `pending_chain` fails open.

- **What:** the walk stops after `MAX_WALK` (1000) revisions (`stages/items.rs:264-281`, `:272`). Older pending revisions then drop out of `hidden_revisions`, and become visible to editors without `view_unpublished` through:
  - the admin revision list (`admin/content.rs:755-761`);
  - the API's revision list and revision get (`api/handlers.rs:1477-1528`);
  - `stage_revert`.

  `content_authors` fails closed in the same situation.
- **Fix:** hide every revision that is not an ancestor of the current row, or hide all non-current revisions when the walk overflows.
- **Exploit test:** `hidden_revisions_fail_closed_on_long_chains`, with 1002 pending saves.

### G14 (Low; confirmed by reading). Editing a move widens its existing grants.

- **What:**
  - `retired_moves` (`stages/config.rs:172-182`) retires grants only when a move's name disappears. Changing `submit` from `draft→in_review` to `draft→published`, or clearing `not_by_author`, turns every holder into a publisher. No grant changes, and nothing is audited on the role; only `stage_set.update` records the documents.
  - Move permissions are never `restricted` (`stages/mod.rs:376-386`), although a move into a live stage is publishing authority.
- **Fix:** retire grants, or version the permission id, when a move's `from`, its target's liveness or `not_by_author` changes. Consider making moves into live stages restricted.
- **Exploit test:** `changing_a_moves_target_to_live_retires_its_grants`.

### G15 (Low; confirmed by reading). Pending references are invisible to reference integrity.

- **What:** `insert_pending` writes no reference rows, but `delete_inner`'s `restrict` and `set_null` read `references_to` (`entity/service.rs:551`).
- **Effect:**
  - An item named only by a pending version is deleted even under `restrict`.
  - Its reference is never detached.
  - Promoting the version then fails validation, or keeps a dangling embedded reference.
- **Fix:** as G3.
- **Exploit test:** `crates/corlith-entity/tests/stages.rs` `restrict_counts_pending_references`.

### G16 (Low; confirmed by reading). Search's window is filled before the decisions.

- **What:** rows are ordered newest change first, and the 500-row window is filled *before* `allows` runs (`search.rs:986-1059`, `:1113`). This matters only for rows the database restriction lets through and an access hook then denies, that is, access modules with no `restrict_query`.
- **Exploit:** someone who knows a visible older item matching T searches for T. If the item is missing and the total is below 500, at least 500 − total newer hook-hidden rows match T. The timing grows with them. The roadmap acknowledges this as "bounded but not zero".
- **Fix:** fill the window with decided rows up to a hard cap. Or require `restrict_query` from access modules and warn when only `access` is subscribed.
- **Exploit test:** `hook_hidden_matches_do_not_displace_visible_results`.

### G17 (Low; suspected). Symbol letters fail native full-text queries.

- **What:** `text.rs:35-52` accepts `char::is_alphanumeric`, which includes Other_Alphabetic symbols such as U+1F150–1F169 (🅐). InnoDB and FTS5 `unicode61` treat these as separators, so `index.rs:400-416` builds `+*` or `""*`, which those parsers may reject. Postgres only raises a notice.
- **Effect:** a 500, which also feeds G6.
- **Fix:** accept only general categories L* and N* after folding, and treat a backend full-text syntax error as "no candidates".
- **Exploit test:** `crates/corlith-search/tests/index.rs` `symbol_letters_never_fail_a_query`, on all four databases.

### G18 (Low, latent; confirmed by reading). Event redaction misses shapes.

`events.rs:286-405`, `OPAQUE_RUN = 24` (`:268`). No current call site was found that emits these shapes; the risk is plugin log text and future error values.

- **Gaps:**
  - `name:value` with no space, and compact JSON (`"password":"x"`).
  - `password = x` with spaces around `=`.
  - A quoted multi-word value: only its first word is hidden.
  - Short or single-class secrets:
    - session ids (22 base64 characters);
    - recovery codes `XXXX-XXXX-XXXX-XXXX`;
    - six-digit TOTP codes;
    - bare passwords.
  - UUID-shaped values are always kept.
  - `recovery_codes=` is not a secret name.
  - A URL password containing `/`, `?` or `#` is cut at that character, so its first part survives.
  - Scheme-less `user:pass@host`.
- **What is caught:** API tokens (`crlt_…`, 97 mixed characters) are caught by the opaque rule.
- **Fix:**
  - Redact the token after a secret name whatever the separator.
  - Treat runs of 16+ characters from a token alphabet as opaque.
  - Match the recovery-code and session-id shapes explicitly.
  - Store free-form plugin text only after this stricter pass.
- **Exploit test:** extend `secrets_never_survive_redaction` with each of the cases above.

### G19 (Low; suspected, browser). F3 residual: a misplaced ring.

- **What:** an ordinary rule such as `nav a { display: contents }` (allowed outside focus rules) gives the target a 0×0 `getBoundingClientRect` at (0,0), so the ring draws in the top-left corner. Off-screen placement has the same effect.
- **Fix:** when the target has no box, or is outside the viewport, ring the nearest ancestor with a box. Or refuse `display: contents` on focusable selectors.
- **Exploit test:** Playwright `themes.spec.ts`. Inject the rule, tab to a link, and assert the ring intersects the link's line box.

### G20 (Low; confirmed by reading; needs an owner decision under rule 11). Voluntary enrolment takes the password only.

- **What:** `step_up` skips the code when the account is not enrolled (`governance/two_step.rs:133-135`). Whoever holds the password of a not-yet-required account can therefore enrol first and lock the owner out. The owner does get the "turned on" mail.
- **Fix:** require a mailed confirmation for a first enrolment, the same as for a required one, or record the owner's acceptance of this design.

### G21 (Low; confirmed by reading). Whether a pending version exists leaks.

- **What:**
  - `stage_save` answers 409 or 412 on the current revision before checking `may_view_unpublished` (`stages/items.rs:612-622`).
  - `load_latest` says "has a newer version you may not see".
  - The admin list's pending-stage filter is gated by the role permission `<type>.view_unpublished` (`admin/content.rs:259-263`), not by the per-item decision.
- **Exploit:** someone whose access module hides certain items still learns that "published item X has a pending version in `legal_review`".
- **Fix:** answer the same way for every case, and apply the per-item decision as unpublished to the filter's pending branch.

### Info

- **G22 (confirmed).** The mailed enrolment code is composed with `sensitive = false` (`kernel/mail.rs:374`), so it stays in plaintext in the `jobs` payload and in backups. Send it as sensitive (erased once delivered) or deliver it inside the job.
- **G23 (confirmed).** `stages/config.rs:102` tells the administrator to "publish or discard" pending versions, but no discard exists. Taking a type out of a set forces embargoed content live, or deleting the item. Add an audited discard.
- **G24 (confirmed).** `same_values` (`stages/items.rs:231-260`, `b809f8b`) drops empty items from a list. A reviewer can insert or reorder empty items under `not_by_author` without that counting as a change. Real changes, from non-empty to empty, new values, `false` or `0`, are still detected. Compare after the save's own normalisation instead.
- **G25 (confirmed).** `StageService::declare` does `remove_provider` and then registers one permission at a time (`stages/mod.rs:497-503`). A concurrent check can see no moves at all, and `declared` is recorded even when a registration failed. Use the atomic `replace_provider`.
- **G26 (confirmed).** Another instance's stage sets follow a change within `sync_interval_ms` of its next read (chain cache). The routing of staged types is safe within that bound; the stale registry is G8.
- **G27 (confirmed).** Listing continuations never expire, and every anonymous visitor shares one. The cost per request stays bounded.
- **G28 (confirmed).** `search::check_import(&documents.0, …)` (`governance/mod.rs:2708`) checks the archive, not what is staged: the E6 and F14 pattern. `438e132` made it accept settings that name a content type the import removes. It fails safe.
- **G29 (confirmed).** Legacy shadowed paths adopted at start make every config import fail until they are fixed by hand (from F7).
- **G30 (confirmed).** `site-key-reset` and two-step resets send no notice mail.
- **G31 (confirmed).** Event capture sits behind the global `EnvFilter`, so `RUST_LOG=error` hides warnings. The plugin log records two `message` fields (`host.rs:224-228`), and the last one visited wins.
- **G32 (confirmed).** A theme can draw a decoy two-tone ring with an allowed `box-shadow`. This imitates the ring without hiding it.

---

## Part 3 — what holds (confirmed by reading)

- **Review stages:**
  - **The guard:**
    - Every save of a staged item through `EntityService` passes the `entity.validate` guard, after presave, so a presave reply that changes `status` is caught.
    - Hook replies cannot change `stage` or `pending` (`hook_policy.rs` frozen keys), and `EntityData` has no `stage`.
  - **Tickets:**
    - They are task-local and `pub(crate)`, so they cannot be forged.
    - Each is bound to the entity id and to whether an original exists, and is valid only at its issuing depth + 1, so nested saves from hooks get none.
    - They are not inherited by spawned tasks, and they unwind on a panic or early return.
    - Each scoped future holds exactly one entity operation.
  - **Writers:**
    - The content form, the API (create, `PATCH`, moves), translations, `stage_revert` (it checks hidden revisions) and schedules (rechecked as the account when they run) all go through the moves.
    - Autosave and preview write nothing. A config import's `settle` changes only `stage`, never `status`. The command line writes no content.
  - **Concurrency:** `promote`, `save_pending` and `update_in_stage` compare-and-swap on the row revision and the pending id.
  - **The own-work rule:**
    - It walks back to the last revision that was both live and published.
    - It fails closed for account-less principals, for walks over 1000, and for create-with-move.
    - A revert counts as a change.
  - **Readers:**
    - Pages, listings, feeds, search and API lists read the row.
    - API single items show `pending` only to someone who may view the item unpublished.
    - Revision lists and diffs hide the pending chain (within G13's bound), and the queue re-checks each item.
    - `updated_at` and the ETag are untouched by a pending save.
  - **Since `3d68435`:** generated aliases follow the current row.
- **Search:**
  - **Injection:** terms are letters and digits only (at most 8 × 64 characters within 200), bound as one value, with static SQL. `TermIndex`'s `LIKE` cannot contain `%`, `_` or `\`, and Postgres `to_tsquery` gets no operators.
  - **Hidden text:**
    - Guarded types (field access or load hooks) match and score on titles only, and their snippets come from `visible_fields`.
    - Pending versions are never indexed.
    - `rows_at` requires (id, current revision), so stale entries cannot match.
    - Unpublishing, deleting, settings changes and access changes all take effect on the next query.
    - Translations need their original to pass.
  - **Cache and budgets:**
    - Signed-in users, plugins and untrusted read hooks bypass the page cache.
    - The key carries the page, language and decision epoch.
    - Every search with terms is charged before the cache.
    - Forwarded headers are honoured only from trusted proxies.
    - The API is strict about its input, and token scopes only narrow access.
- **Events:**
  - Reading them needs the restricted `events.view` behind `admin()`, and there is no API.
  - Pages render text only, with control and bidirectional characters removed, and the text filter's `LIKE` is escaped.
  - Only Corlith targets and an allow-list of fields are captured. `key`, `ip`, `path` and `alias` are dropped, and sign-in events keep only the /24 or /48.
- **Two-step:**
  - Enrolment codes are 80-bit, kept as keyed digests, single use, expire, are throttled, and appear in no audit entry or log.
  - The continuation key and the two-step key are separate.
  - `site_key` fails closed.

---

## Go / no-go

**(a) Review stages for embargoed content: no-go until G2, G1 and G5 are fixed.**

- G2 publishes an author's manual alias and meta description immediately. That is exactly the embargoed text review stages exist to hold.
- G1 lets a structure administrator silently turn the workflow off, and opens a revert into pending content.
- G5 lets plugin writes bypass review.
- G3 makes the review of any item with a new upload fail in practice.
- **Interim:** go only on sites where contributors cannot set manual aliases or metadata (or where those changes are not sensitive), where no one renames staged types, and where no installed plugin holds `entity:write:content`.

**(b) Public search on a site with access or field-access modules:**

- **Confidentiality: go.** No hidden item, translation, pending version or hidden field text leaked by reading. Only the weak G16 window oracle remains.
- **Availability: no-go on public sites whose access decisions come from a plugin, until G7 is bounded.** With in-process modules only, go: the cost is bounded and budgeted.

**(c) Two-step sign-in protecting administrators: conditional go.**

- **Go:** sign-in itself holds. F2 is fixed at sign-in: un-enrolled required accounts now need an out-of-band code. F4 and F6 are fixed.
- **Before relying on it against a stolen administrator session:** fix G4. A session alone still mints a lasting, enrolled administrator.
- **Should follow:** G9, G10 and G11.
- **Guides:** on a site with no mail, the operator must issue codes from the command line.

**(d) The events page: go as an operational convenience; no-go as security evidence.**

- Anonymous requests can displace and evict real warnings (G6), so it must not be used for incident response until G6 is fixed. The audit log and standard-error logs remain the record.
- G18's gaps are latent.

---

## Status

"Fix written" means written by the fixing agent and awaiting independent verification (rule 11);
test names are in `docs/ROADMAP.md` "Open items" and below.

| ID | Title | Severity | Status |
|---|---|---|---|
| G1 | Bundle rename unstages a type | Medium | fix written, awaiting independent verification (`ConfigSchema::rename_bundle`, required; fail closed on pending versions). Kernel `sixteenth_review.rs` `g1_renaming_a_staged_type_keeps_its_stages`, `g1_an_item_with_a_pending_version_is_never_saved_as_unstaged`, `g1_a_rename_leaves_no_configuration_naming_the_old_bundle` |
| G2 | Pending save applies alias, metadata and menu at once | Medium | fix written, awaiting independent verification (refused unless the same save publishes; holding them with the version is not built). Admin `sixteenth_review.rs` `g2_a_pending_save_changes_no_public_address_or_metadata` |
| G3 | Pending-only files block review and are collected | Medium | fix written, awaiting independent verification. Kernel `g3_a_reviewer_promotes_a_pending_version_with_the_authors_upload` |
| G4 | Stolen session mints a lasting administrator (F10 bypass) | Low-Medium | fix written, awaiting independent verification (session step-up window, enforced in the gate). Admin `g4_attack_a_session_alone_cannot_create_a_lasting_administrator` |
| G5 | Plugin host writes bypass review; promote reverts them | Low-Medium | fix written, awaiting independent verification. Kernel `g5_*` (three tests) |
| G6 | Events displaced and evicted by anonymous volume | Low-Medium | fix written, awaiting independent verification. Kernel `events` unit tests, `g6_prune_keeps_security_events_under_anonymous_volume` |
| G7 | Search cost per request; plugin budget exhaustion | Low-Medium | fix written, awaiting independent verification (one 300-row budget per search; anonymous hooked-search share). Admin `g7_one_search_makes_bounded_access_decisions_and_never_starves_page_views` |
| G8 | Gate lock declarations; limited revocation of undeclared grants | Low / Info | minimal fix written (limited revocation of an undeclared permission needs holding it), **needs human review before release**; separate commit. Kernel `sixteenth_review_gate.rs` |
| G9 | Delete a marked role (F11 bypass) | Low | fix written, awaiting independent verification. Kernel `g9_attack_a_limited_actor_cannot_delete_a_marked_role_administrators_hold` |
| G10 | Email change obtains an enrolment code | Low | fix written, awaiting independent verification (needs `user.two_step.reset`; codes voided on address change); notice to the old address not built. Kernel `g10_attack_a_user_administrator_cannot_mail_itself_an_enrolment_code` |
| G11 | Confirmation not throttled | Low | fix written, awaiting independent verification. Kernel `g11_attack_a_copied_session_cannot_guess_the_new_authenticators_code` |
| G12 | History not cleared on epoch move or expiry | Low | epoch move: not reproduced (the next request signs the session out, which clears the history; test `g12_secret_pages_are_cleared_when_the_session_ends_elsewhere` holds without a change); idle expiry open |
| G13 | `pending_chain` fails open | Low | fix written, awaiting independent verification. Kernel unit `hidden_revisions_fail_closed_on_long_chains` |
| G14 | Move edits widen grants; moves not restricted | Low | fix written, awaiting independent verification. Kernel `g14_changing_a_moves_target_to_live_retires_its_grants` |
| G15 | Pending references invisible to `restrict` | Low | fix written, awaiting independent verification. Entity `sixteenth_review.rs` `g15_restrict_and_set_null_count_pending_references` |
| G16 | Search window oracle | Low | partly: the window is one 300-row budget; hook-hidden rows still fill it (open) |
| G17 | Symbol letters break native full-text queries | Low | not reproduced on any of the four databases (`g17_symbol_letters_never_fail_a_query` passes with and without the change); defensive change written (symbol letters are not word characters) |
| G18 | Redaction gaps | Low | fix written, awaiting independent verification. Kernel `secrets_never_survive_redaction` (extended), `g18_no_generated_secret_survives_a_record` |
| G19 | Ring misplaced by `display: contents` | Low | open (browser behaviour; needs a Playwright spec) |
| G20 | Voluntary enrolment by password only | Low | owner decision (not decided) |
| G21 | Pending existence leaks | Low | open (inherent while editors who may not view unpublished may edit) |
| G22 | Enrolment code in plaintext job payload | Info | fix written (sent as sensitive) |
| G23–G32 | See Info | Info | G25 fixed (atomic `replace_provider`); G31 recorded; others open, see ROADMAP |

Fifteenth-review items:

- **Fixed (by reading):** F1, F3 (CSS), F6, F7, F8, F9, F12, F13, F14, F15, F16, F17, F19, F20 (never-published translations) and F24.
- **Fixed with residuals:**
  - F2: G10, G20, G22.
  - F4: G11.
- **Reported path only:**
  - F5: G12.
  - F10: G4.
  - F11: G9.

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review16`, and run each database-backed test on every backend.

```
cargo test -p corlith-kernel --test fifteenth_review --test stages --test api_stages
cargo test -p corlith-admin  --test fifteenth_review --test two_step --test listings --test stages --test search --test events --test features_together
cargo test -p corlith-entity --test stages
cargo test -p corlith-search
cargo test -p corlith-cli    --test fifteenth_review --test search_cli
cargo test -p corlith-paths  --test fifteenth_review
cargo test -p corlith-theme  --test fifteenth_review
npm --prefix frontend test
cargo xtask e2e     # themes, two-step, stages, search, events specs
```

**Mutation checks** (rule 11). Revert each guard alone and confirm its test fails:

- the continuation's associated data and `scan_budget`;
- `Need::Proof`;
- the enrolment code's conditional `DELETE`;
- `REQUIRED_STAYS`;
- `site_key`'s refusal to replace;
- the claims check in `taken`;
- the slot redirect's `slot_shown`;
- `administrator_holds`;
- the ticket's depth check;
- the own-work walk;
- `hidden_revisions` in the revision list;
- `rows_at`'s revision match;
- title-only matching for guarded types.

**Exploit tests to write first:** G2, G1, G5, G3, G4, then G8 (two instances), G6, G7, G9 and G11.
