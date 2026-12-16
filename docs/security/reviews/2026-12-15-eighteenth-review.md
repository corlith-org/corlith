# Eighteenth-pass security review — 2026-12-15

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading `foundation` at `41dd1da` with `git show`, `git diff cd40598..84da67e`, `git grep` and file reads. The reviewer wrote none of this code.

**Scope.** The merge `41dd1da` ("Merge account cards"): commits `2f3a70a`, `fb69321` and `84da67e`.

- `crates/corlith-kernel/src/cards.rs`, the migration `cards/0001_account_cards` and the table `account_cards`;
- `EntityTypeDef::single_bundle` and `reserved_fields` and the shared bundle check (`corlith-entity` `bundle.rs`, `entity_type.rs`);
- the card refusal in `Grants::permitted` and `view_restriction` (`access.rs`);
- `governance::run_account_action` and the hooks into `update_user`, `set_user_status` and `delete_user`;
- the admin `cards.rs` routes, `view.rs` `public_entity_views`, `site.rs`, `terms.rs`, `listings.rs`;
- the web API's `getCard` and the owner naming in `present`;
- the frontend `Admin/People/Card.tsx`, `CardSettings.tsx`, `Site/Card.tsx`, `Site/Entity.tsx`, `cards.test.tsx` and `e2e/cards.spec.ts` (never run);
- the changed existing tests and the roadmap lines written in `fb69321` and `84da67e`.

Line numbers are at `41dd1da`.

**Labels.**

- **Confirmed by reading:** I followed the code path in the source.
- **Suspected:** plausible from the code, but it depends on runtime, browser, database or concurrency behaviour that was not observed.
- Comments, docs, test names and commit messages were treated as claims, not evidence.

Under `docs/AGENTS.md` rule 11, nothing here is "fixed" until an exploit test is seen to fail with the guard reverted.

The seventeenth review's H-findings are not reported again. Where account cards interact with one of them, that is stated in Part 2.

---

## Summary

- **What holds (confirmed by reading):**
  - `Grants::permitted` returns `false` for every operation on a card, for every principal, the administrator flag included (`access.rs:337-339`). `view_restriction` returns `AnyOf([])` (`:406-409`). The deny-wins hooks cannot turn that refusal into an allow (`access.rs:1009-1045`, `:1119-1137`). So every `EntityAccess` path refuses a card: listings (`LISTED_TYPES`), search (`SEARCHED_TYPES`), sitemap and feeds (content only), references and composition embeds (the author must be able to view the target), translations, revisions and revert, working copies, preview, schedules, the API's generic routes (content type only), and the admin content routes.
  - Audiences are decided on the server for every output: the card page props, the API and the admin form. Only anonymous pages are cached (`pages.rs:459-466`). Every entity write and every gate change moves the shared decision epoch (`app.rs:804`, `storage.rs:155`), so a card page cached for anonymous visitors never outlives a card save, a block or a settings change.
  - Usernames are gone from the public `Site/*` pages and from the API's item answers for callers without `admin.access` and `user.view`.
  - URL fields are http(s) only (`field_type.rs:1063-1081`), and rendered links carry `rel="noopener noreferrer nofollow"`.
  - The takeover rule and the session step-up apply to someone else's card. The audit records field names only, never values.
  - The link table is unique on both columns on every backend.
- **Where it does not hold:**
  - **The invariant "only the `cards` module reads and writes cards" is enforced at `EntityAccess`, not at the entity layer.**
    - The plugin host reads, lists, creates, rewrites and deletes cards through the raw `EntityService` under `entity:read:card` and `entity:write:card`, and typed `entity.card.*` hooks see full cards (J1).
    - `cards::stored`/`seen` trust the card's `owner_id` rather than the link table, so a forged or reassigned card is treated as the account's.
  - **Consent:**
    - In `chosen` mode, "turned on" is supposed to be the account's choice, but any covering people administrator can turn someone else's card on (J2). The admin test sets `published: true` on another account's card and treats it as intended.
    - Switching the site to `authors`, or widening a field's audience, publishes display names and values written under the form's own "Cards are private on this site" notice (J3).
  - **Any account can flush the anonymous page cache:** each card save is an entity write that moves the shared epoch, and revisions grow without bound (J4).
  - **A configuration import can delete the "fixed" card bundle** (J6).

**Counts (new findings):** 0 High, 0 Medium, 4 Low-Medium, 8 Low, Info as listed (J13).

---

## Part 1 — findings

| ID | Title | Severity | Basis |
|---|---|---|---|
| J1 | The plugin host reads, lists, forges, rewrites and deletes cards; typed `entity.card.*` hooks see every field; `stored()` trusts `owner_id` | Low-Medium | confirmed by reading |
| J2 | A people administrator turns another account's card public (`chosen`) and rewrites its byline name; the account's consent is not required | Low-Medium | confirmed by reading |
| J3 | Switching to `authors` or widening an audience retroactively publishes values written under a "private" notice; `authors` has no opt-out | Low-Medium | confirmed by reading (design/privacy) |
| J4 | Any account moves the shared decision epoch on every card save (site-wide anonymous cache flush) and grows card revisions without bound | Low-Medium | confirmed by reading (load impact suspected) |
| J5 | Self-published pages on the site's origin: open registration plus `chosen`; display names are unvalidated and not unique; the API's `owner` changes meaning by caller | Low | confirmed by reading |
| J6 | A configuration import deletes the fixed card bundle (`is_fixed` is not checked on the import deletion path) | Low | confirmed by reading |
| J7 | Orphan cards outlive their accounts (best-effort deletion, link written after the card, no sweep) and are still served by id | Low | confirmed by reading (races suspected) |
| J8 | `run_account_action` decides under the lock but writes after releasing it; the kernel test's "stepped up" save is really a step-up-exempt sessionless actor | Low | confirmed by reading |
| J9 | Any API token of the account, whatever its scope, reads every `own` field and the formatted sources of its card | Low | confirmed by reading |
| J10 | Audiences are keyed by field name and outlive the field: a recreated or imported field inherits `public`; an import can pre-seed audiences | Low | confirmed by reading |
| J11 | Entry forms are not access controls: an account picks any card entry form and sets fields meant for administrators | Low | confirmed by reading |
| J12 | Bylines and `authors` mode cost one anonymous, hook-restricted query per author on every uncached read (API lists, query variants, signed-in pages) | Low | confirmed by reading (cost suspected) |
| J13 | Info items (wording, residual username surfaces, timing, error mapping, terminology) | Info | see each |

### J1 (Low-Medium; confirmed by reading). The plugin host is a second reader and writer of cards.

**What.**

1. **Reads and lists.**
   - `KernelHost::find` (`host.rs:196-215`), `entity_get` (`:280-290`) and `entity_query` (`:292-320`) use the raw `EntityService`, gated only by the plugin's `entity:read:<type>` capability. "The plugin's capability is its access" (`:317`).
   - Nothing refuses `card`:
     - `capability.rs` accepts any machine name;
     - `hook_policy.rs:875-884` classifies `entity.card.<event>` like any typed hook;
     - there is no `card` check anywhere in `corlith-plugin` or `host.rs` (`git grep '"card"'`).
   - A plugin granted `entity:read:card` therefore reads every card with every field, `own` audiences included, and lists them all with their `owner_id`. That links each card id to an account id, which the design keeps apart ("card ids are not the accounts' ids").
2. **Writes.**
   - `entity_save` (`host.rs:322-380`) creates and updates cards through `entities.create` and `entities.update`. It takes `owner_id` from the plugin's input (`:347`).
   - `entity_delete` (`:385-398`) deletes them.
   - None of this passes `run_account_action`: there is no takeover rule, no step-up, no `user.card` audit, and no notice to the account.
3. **Hooks.** With `entity:write:card`, `entity.card.presave` can change every card save, its title included. With `entity:read:card`, `entity.card.load` and `view_fields` see full cards.
4. **`owner_id` is trusted.**
   - `cards::stored` (`cards.rs:496-504`) accepts any `card` entity with an `owner_id`.
   - `seen_card` (`:570-608`) decides `reach` and `public` from `card.owner_id`, never from `account_cards`.
   - Two consequences:
     - A forged card (`entity_save` with no id, `owner_id` = an administrator's id, status true) is served at `/cards/<forged id>` as that administrator's public card whenever the administrator is active and the site is in `chosen` mode.
     - A card reassigned by changing its `owner_id` is decided on the new owner's status while it still holds the old account's values.
   - Bylines use the link table, so they are not affected; the card page and the API are.

**Exploit.**

1. A site installs a "directory sync" plugin that asks for `entity:read:card` and `entity:write:card`. The install review shows a generic "read/write card items".
2. The plugin reads every account's private card fields and posts them out (it also has `http:fetch`).
3. It also rewrites the display name of the editor-in-chief to "Editor (new address: …)". Every byline on the site changes, and no audit record and no revision anyone can open (J13) shows it.

**Docs.** `ARCHITECTURE.md:438-440` says "Only the `cards` module reads and writes cards". The same section (`:431`) says "plugin reads hold the card's own fields", which contradicts it. The roadmap line says "no generic entity path reaches a card".

**Fix (invariant: no code outside `corlith_kernel::cards` reads or writes an entity of type `card`, checked at the entity boundary, not at callers):**

- Refuse `entity:read:card` and `entity:write:card` at manifest admission.
- Classify every `entity.card.*` hook (and `field_type.*` events that would fire for cards) as `Refused` for plugins.
- Refuse `card` in `KernelHost::find`, `entity_query`, `entity_save` and `entity_delete`.
- Make `stored()` require that `account_cards` links `card_id` to `owner_id`.
- Better still: give the cards module a capability token that `EntityService` requires for `card` writes, so a future raw caller fails closed.

**Exploit tests (`crates/corlith-kernel/tests/cards.rs`):**

- `attack_a_plugin_cannot_read_or_write_cards` (host calls on `card` are refused; a manifest asking for `entity:read:card` is refused);
- `attack_a_forged_card_is_not_any_accounts` (an unlinked `card` row with `owner_id` set answers 404 on `/cards/<id>` and `getCard`).

### J2 (Low-Medium; confirmed by reading). Others can publish an account's card.

**What.**

- In `chosen` mode a card is public when its published state is on. The docs call that "accounts that turned theirs on" (`cards.rs:30`, `ARCHITECTURE.md:445-447`, the settings label "Accounts that turn theirs on").
- `cards::save` for someone else passes `edit.published` straight to `write`, which applies it on create (`cards.rs:756-761`) and through `merge_edit` on edit (`:740`).
- `Card.tsx` shows the "Show this card publicly" checkbox on the person form as well as on one's own.
- The admin test `attack_a_limited_people_administrator_cannot_rewrite_another_card` (`admin/tests/cards.rs:211`, `:236-245`) saves `"published": true` on `plain`'s card as the manager and expects success.

**Exploit.**

1. A limited people administrator (covering role) opens `/admin/people/<id>/card` for a colleague who chose to stay private.
2. They tick "Show this card publicly", set the display name and a biography, and save.
3. The colleague's card is public under their account, and with bylines it names them on every item they wrote.
4. The audit record says only `fields: [...]`, and the colleague is not told.

**Fix (invariant: only the account itself turns its card on; others may only turn it off):**

- In `save`, when `principal.user_id() != Some(account)`, keep the stored published state if `edit.published` is true and the stored state is false (or the card is new).
- Hide the checkbox on the person form, or show it read-only with an "off" action.
- Add `published` to the audit intent.

**Test:** `attack_an_administrator_cannot_turn_on_someone_elses_card`. Also change the admin test's body to `published: false`, or assert that it stays off.

### J3 (Low-Medium; confirmed by reading; design/privacy). Retroactive exposure.

**What.**

- `is_public` in `authors` mode ignores the card's own state (`cards.rs:531-535`).
- `CardSettings.fields` widens an audience for values already stored (`seen_card` filters on the current settings, `:599-601`).
- While pages are `hidden`, the form tells the account "Cards are private on this site … Nobody but the account and people administrators sees a card" (`people.ftl` `admin-cards-private-body`), and each field says "Seen by: the account and people administrators".
- A `cards.administer` holder, or an import (namespace owner `cards.administer`, `config_transfer.rs:201-206`), can then:
  - switch to `authors` (every author's display name, possibly a full legal name typed under that notice, goes on every byline and on a public page, with no opt-out);
  - set `biography` or `links` to `public`.
- Neither the account's consent nor a notice is involved, and there is no step-up for the settings change (consistent with H3's classification of configuration, but this setting decides disclosure of personal data).

**Exploit.** An organisation's site runs with cards hidden for a year. Staff fill in private notes: a phone number field, links to personal profiles. A new `cards.administer` holder switches to `authors`, with bylines and the phone field public. Every author's details are published at once, and cached by search engines before anyone notices.

**Fix (invariant: a value becomes visible to a wider audience only with its account's consent):**

- `authors` mode also requires the card's own "show publicly" (turning `authors` into "authors who opted in"), or the account must confirm once before its card becomes public.
- Record, per card, the widest audience the account accepted for each field (or the settings version it saved under), and show a value only to `min(accepted, current)`.
- Notify accounts when the settings widen.
- Consider a step-up for settings changes that widen disclosure.

**Tests:**

- `widening_an_audience_does_not_publish_values_saved_before`;
- `authors_mode_does_not_publish_a_card_its_account_kept_private`.

### J4 (Low-Medium; confirmed by reading, impact suspected). Any account flushes the anonymous page cache.

**What.**

- `cards.edit_own` is granted to `authenticated` on install (`cards.rs:208-215`), and self-registration can be opened (`accounts.registration`).
- Each own-card save is an entity write (`ctx.entities.edit`, `cards.rs:735`).
- Entity writes commit with `decision_epoch_bump()` (`app.rs:804`, `corlith-entity/src/storage.rs:155`).
- Every anonymous page is keyed by that epoch (`pages.rs:471-483`), and `evict_superseded` drops older entries.
- There is no rate limit on `PUT /admin/account/card`, and every save adds a revision (`RevisionMeta`, `:738`).
- Card revisions are unreachable through any interface (the generic revision routes refuse cards), so nothing prunes them.

**Exploit.**

1. A signed-in account loops `PUT /admin/account/card` with its own CSRF token and the current revision id.
2. Each save makes every anonymous page on every instance miss: home, items, listings, search, card pages.
3. Every visitor now renders from the database while revisions grow by one row each time (the 2 KiB-capped values times N).
4. Before cards, the same lever needed a content-writing permission.

**Fix (invariant: an account without editorial permissions cannot move site-wide cache state faster than a small budget):**

- Rate-limit own-card saves per account and per client (for example 10 an hour).
- Skip the write, and so the epoch bump, when nothing changed.
- Keep a bounded number of card revisions, or none: cards have no revision UI.

**Tests:**

- `own_card_saves_are_rate_limited`;
- `an_unchanged_card_save_does_not_move_the_epoch`.

### J5 (Low; confirmed by reading). Self-published pages and impersonation.

**What.**

- With `pages = chosen` and open registration, anyone can create an account and publish a page at `/cards/<id>` on the site's origin. It carries a title, a formatted biography (in the formats `authenticated` holds) and links. There is no moderation and no `noindex`.
- The display name (`edit.title`) is free text with no uniqueness or reserved-name check. "Site Administrator", or another author's display name, is accepted.
- In the API, `owner` is a username for callers with `admin.access` and `user.view` (`handlers.rs:354-356`, `:611-628`) and a display name for everyone else, so a display name can masquerade as a username in an integration that reads the field.

**Fix:**

- Make "turn my card on" a separate permission (`cards.publish_own`), not granted to `authenticated` by default.
- Refuse display names equal to another account's display name or username, and reserved words.
- Mark card pages `noindex` until an administrator approves them, or add a site setting for that.
- Give the API a separate `owner_name` and `owner_kind`, or stop sending usernames under `owner`.

**Test:** `a_self_registered_account_cannot_publish_a_card_without_permission`.

### J6 (Low; confirmed by reading). An import deletes the card bundle.

**What.**

- `BundleStore::delete` refuses a fixed bundle (`bundle.rs:379-382`).
- The configuration import deletes bundle documents through `import_problems`/`apply_import` (`bundle.rs:957-1001`). That path refuses only when the bundle still has entities, and never consults `is_fixed`.
- Within a namespace the actor owns, the import makes the store match the archive (`config_transfer.rs:37`).

**Exploit (realistic, no attacker needed).**

1. A site upgrades and has no card saved yet.
2. It re-imports its configuration from the repository it exported *before* the upgrade (no `bundle.card.card`).
3. The card bundle is deleted.
4. `cards::bundle` now fails, so every card form, card page and `getCard` errors until someone recreates `card.card` by hand. `CardsModule::install` runs once, so nothing recreates it.
5. A deliberate importer can do the same, then recreate the bundle with fields of their choosing. The reserved names still apply.

**Fix (invariant: a fixed bundle is never deleted by any path):**

- Check `is_fixed` in `import_problems` and again in `apply_import`.
- Let the cards module recreate its bundle at start when missing.

**Test:** `no_card_field_may_carry_an_authority_name` gains an import that omits `bundle.card.card` and must be refused.

### J7 (Low; confirmed by reading, races suspected). Orphan cards.

**What.**

1. The first save creates the card, then inserts the link outside that transaction (`cards.rs:763-793`). If the losing save's cleanup `entities.delete` fails, an unlinked card with `owner_id` remains (only logged).
2. `account_deleted` (`:801-830`) runs after the gate releases (`governance/mod.rs:2303`) and is best-effort:
   - a failed or vetoed delete (a plugin's `entity.card.predelete` under J1, a database error, a crash between steps) leaves the card;
   - a first save racing the deletion creates a card and link for an account that no longer exists (`save` reads the user before the write, `:688`).
3. Nothing sweeps orphans, so a deleted person's biography and portrait stay in the database. They are hidden by `seen` (`users.get` → not found) but retained, which matters for erasure requests.

**Fix (invariant: no card exists without its link, and none outlives its account):**

- Write the card and the link in one transaction (the link row first, or a deferred check).
- Delete the card inside `delete_user`'s gate transaction, or record an outbox row there that a job completes.
- Add a periodic sweep of `card` rows whose `owner_id` has no account or no link.

**Test:** `a_card_saved_while_its_account_is_deleted_does_not_survive`.

### J8 (Low; confirmed by reading). `run_account_action` checks, then writes outside the lock.

**What.**

- `governance/mod.rs:727-768`: step-up, `user.administer` and `guard_account` are checked, and "attempted" is recorded, under the lock. The lock is released (`:754`) and `operation()` runs unlocked (`:755`).
- In between:
  - the target can be given a role the actor does not cover;
  - the actor can lose `user.administer`.
- The doc comment says so honestly. The brief ("under the gate's lock") and the roadmap read as though the write were covered.
- The kernel test `someone_elses_card_changes_under_the_takeover_rule_and_the_step_up` saves "Covered, stepped up" with `Actor::user(manager.id)` (`kernel/tests/cards.rs:522`, `:553`). That actor has no session, so `require_step_up` (`:1136-1141`) *exempts* it. The test passes through H3's fail-open exemption, not through a step-up.

**Fix:**

- Re-check the takeover rule and the permission in the same transaction as the card write. For example, lock the target's role rows, or re-read under the gate after the write and roll back.
- At least re-check after `operation()` and record "completed (authority changed meanwhile)".
- Make the test use a session origin with `stepped_up: true`.

### J9 (Low; confirmed by reading). Token scope does not narrow the "own" reach.

**What.**

- `reach_of` (`cards.rs:511-519`) gives `Own` to `principal.user_id() == Some(account)`.
- A token principal keeps its owner's identity whatever its scope (`corlith-api/src/token.rs:268-273`).
- `getCard` (`handlers.rs:441-469`) then returns every field and, because `editable`, the formatted sources.
- A token scoped to `content.view_published`, handed to a third-party service, reads its owner's private card fields.
- `may_see_email` has the same pattern (pre-existing).

**Fix (invariant: a scoped token reaches only what its scope names):** `Own` via a token requires `cards.edit_own` in the token's effective permissions; otherwise the token gets the reach of its other permissions.

**Test:** `a_scoped_token_does_not_read_its_owners_private_card_fields`.

### J10 (Low; confirmed by reading). Stale and pre-seeded audiences.

**What.**

- `CardSettings.fields` is keyed by field name.
- Deleting a field does not prune it.
- `SettingsSchema::validate` checks only that names are machine names (`cards.rs:308-319`, `:342-354`). `problems_against` runs only on the admin save.
- So `{"phone": "public"}` can be imported before any `phone` field exists, or survive the deletion of an old public `phone`.
- A `structure.administer` holder who later adds `phone` (meant as private) makes it public at once. The structure page shows no audience, and the card form shows "Seen by: everyone who may see the card" only after the fact.
- The same applies to overlays (H7) on recreated card fields.

**Fix (invariant: a field's audience is set for that field, never inherited by name):**

- Prune audiences when a card field is deleted (in the bundle transaction).
- Make a new field's audience `own` regardless of the settings.
- Refuse unknown field names on import (`problems_against` with the imported or stored bundle).

**Test:** `a_recreated_card_field_starts_private`.

### J11 (Low; confirmed by reading). Entry forms are not access controls.

**What.**

- `requested_form`, `entry_form_prop` and `offered_fields` (`admin/content.rs:99-176`) accept any entry form name the client sends.
- For content that was a convenience for editors. For cards the writer is every account.
- Suppose a site makes a second card entry form ("staff") that offers a `verified` or `job_title` field, and leaves it out of the default form, believing that makes it administrator-only. Any account sends `entry_form: "staff"` and sets it.
- Field access (`view_fields`) is the only real restriction, and the card form gives no hint of that.

**Fix:**

- For cards, accept only the default form for own saves.
- Or add a per-form permission.
- Or document loudly on the card bundle's entry-form page that forms do not restrict who sets a field.

**Test:** `an_account_cannot_choose_a_card_entry_form_to_set_extra_fields`.

### J12 (Low; confirmed by reading, cost suspected). Byline and `authors` cost.

**What.**

- `bylines` (`cards.rs:635-671`) runs, per author: `stored` (a row read), `users.get`, and in `authors` mode `has_public_content`.
- `has_public_content` is an anonymous `EntityAccess::query` (`:540-547`) that runs every plugin `restrict_query` handler.
- Cached anonymous pages pay this once per epoch. The following pay it on every request:
  - API lists;
  - listing pages past `MAX_VARIANTS_PER_PATH`;
  - every signed-in page view.
- With H4, those plugin calls are not charged to any anonymous share. Combined with J4 (any account flushes the cache), an attacker can force the uncached path site-wide.
- The roadmap records the cost as an open item, but not the interaction.

**Fix:**

- Cache "has public content" per account per epoch.
- Batch the card and user reads.
- Count the plugin calls in the anonymous share (H4's fix).

### J13 — Info

- **Usernames still shown beyond `user.view`:**
  - `Site/Preview` uses `entity_view` (`admin/editor.rs:233`), so authors see usernames there.
  - Admin content lists, the dashboard and media lists show usernames to every editor with `admin.access`, whether or not they hold `user.view`.
  - The settings help says "Usernames are never shown". That is true only of public pages. The API's rule (`may_list_users`) and the admin's differ.
- **Wording:**
  - `admin-cards-private-body` says only "the account and people administrators" see a hidden card. Holders of `user.view` also see the display name and the `administrators` fields.
  - The module doc (`admin/cards.rs:175-176`) says an account without `admin.access` "reaches its card from the site's account links". No such link exists, and every admin menu item is forced to require `admin.access` (`admin/lib.rs:259-261`).
- **Limited administrators read every account's `own` fields,** more privileged accounts included. The takeover rule guards writes only. This is consistent with the stated audience, but sites should know.
- **No notice to the account** when an administrator changes its card. Card revisions record the administrator as author, but no page shows them.
- **Error mapping:** `admin/cards.rs:162-165` maps every `Conflict` on an existing card, including "only an active account's card can be changed", to the stale-revision message.
- **MariaDB:** a duplicate primary key reports `primary key`, with a space. `unique_violation` filters names with spaces (`corlith-db/src/error.rs:45-51`, `:106-114`), so a lost first-save race on MariaDB returns the raw conflict instead of `kernel-cards-made-meanwhile`. This is functional, not a leak. Suspected for MySQL 8 only if `constraint()` is empty.
- **Timing:**
  - An unknown card id costs one row read.
  - An existing private card adds `users.get` and, in `authors`, a query.
  - Card ids are UUIDv7: unguessable, but they reveal when the card was first saved.
- **`authority_names`:**
  - It also reserves generic names (`name`, `label`, `weight`, `id`, `status`, `created_at`), so sites cannot call a card field `name`.
  - It is exact-match only, so `email_address` and `phone` are allowed. That is fine: they are the account's own data, not authority. But the check is a naming guard, not a semantic one, and the docs should not suggest more.
  - Authority-adjacent tables outside `corlith_auth::SCHEMA` (kernel `api_tokens`, the session store) are covered only by the hand-written words.
- **Media:** a media administrator saving someone's card can attach any private file, which then becomes viewable through a public field. This is deliberate administrator power, recorded only because it bypasses the account.
- **Terminology (rule 9):** the change adds user-facing text using "bundle":
  - `entity-bundle-single`, `entity-bundle-fixed`;
  - `EntityTypeDef::single_bundle` and "bundle" throughout the docs.
  
  "Bundle" (and the pre-existing "machine name", `presave`, and the "taxonomy, blocks" wording in the roadmap line touched by `84da67e`) is the vocabulary of another CMS. It is pre-existing and project-wide, so it is not attributable to this change. But the new *user-facing* messages spread it to site builders. The owner should decide whether to rename (for example "kind"/"type") before release. No other new term is CMS-specific: "account card", "byline" and "audience" are generic.

---

## Part 2 — interactions with open H-findings

- **H3 (step-up gaps):**
  - `delete_user` still needs no step-up, and now also deletes the account's card and releases its portrait. A stolen session destroys profiles irreversibly.
  - `run_account_action` relies on `require_step_up`, whose sessionless exemption the kernel test itself exercises (J8).
  - `cards::save` takes `principal` and `actor` separately. A future caller passing `Actor::principal(&p)` (no origin) skips the step-up for someone else's card: the H3 fragility, one more entry point.
- **H1/H6 (interface overrides):**
  - The audience labels (`admin-cards-audience-*`), `admin-cards-private-body`, `admin-cards-show-publicly-help` and `admin-cards-settings-description` are consent wording.
  - An `interface.override` holder can tell every account that a public field is private, or that "Show this card publicly" does something else.
  - These ids belong on the protected-wording list proposed in H6.
- **H7/H11 (configuration overlays):**
  - The card bundle's field labels and help texts are translatable through bundle overlays, so a translator can relabel a public field "private" in one language.
  - Overlays of a deleted card field attach to a recreated one (together with J10, the new field inherits both the old audience and the old translated label).
  - `SettingsSchema::translatable` correctly returns nothing.
- **H4 (anonymous share):** `has_public_content` runs plugin `restrict_query` handlers for anonymous visitors on every uncached byline. These calls are not counted (J12).
- **H9/H10:** not reachable for cards. No one can reference or embed a card, because the author must be able to view the target and nobody can view a card.

---

## Part 3 — test quality

**New tests (`kernel/tests/cards.rs`, `admin/tests/cards.rs`, entity unit test, frontend):**

- **`attack_card_pages_do_not_tell_accounts_apart`:**
  - Compares only status codes, not bodies, headers or `Cache-Control`.
  - Probes only `pages = hidden`, not `chosen` with the card off, `authors` without content, or a pending account.
  - Probes only as an anonymous visitor, never as a signed-in stranger.
  - Its doc comment names `/people/<id>`, which is not the route.
  - The blocking half is good: the second request after the block goes through the cache.
- **`attack_a_limited_people_administrator_cannot_rewrite_another_card`:**
  - The takeover refusal (403) and the step-up refusal (`step_up` key) are real.
  - It codifies J2: it saves `"published": true` on another account's card.
  - It never checks the audit records, or that the refused attempts wrote none.
- **`someone_elses_card_changes_under_the_takeover_rule_and_the_step_up`:**
  - The step-up refusal is asserted as any `Error::Validation(_)`, so any validation failure passes.
  - The "Covered, stepped up" save uses a sessionless actor, which is step-up-exempt, not stepped up (J8).
  - It asserts that the audit count is 2, but not that the records hold no field values.
- **`a_card_carries_nothing_of_the_accounts_authority`:**
  - The spy is an in-process handler registered on `ctx.hooks`, not a plugin, so the plugin path (J1) is untested.
  - The assertion is close to tautological: no code ever copies account data into a card.
  - It does not test `EntityAccess::create` of a card, the host calls, or an unlinked card.
- **`no_card_field_may_carry_an_authority_name`:**
  - Covers the structure path and `validate_document`.
  - Asserts that `ctx.bundles.delete` refuses, but never tries an import that omits the bundle (J6).
- **`authors_cards_are_public_through_their_published_content`:** creates the article with the raw `ctx.entities`, which is fine for the decision. It does not cover a published item hidden from anonymous visitors by a `restrict_query` hook.
- **`card_pages_and_bylines_follow_changes_made_on_another_instance`:** good. Two instances share one database, and blocking, the card turned off and bylines turned off are each observed through the cache.
- **`a_deleted_accounts_card_is_deleted`:** does not cover file release or a racing first save (J7).
- **The new `may_list_users` branch:** no test checks that a caller with `admin.access` and `user.view` still gets the username in the API.
- **`frontend/e2e/cards.spec.ts`:** written but never run, as the roadmap says.

**Existing tests changed: none weakened (confirmed by reading).**

- `admin/tests/pages.rs` and `kernel/tests/api.rs`: `owner` goes from the username to `null`. This is the intended behaviour change, and the callers lack `user.view`.
- `admin/tests/structure.rs`: the type list now includes `card`, and the index shifts.
- `kernel/tests/kernel.rs`: `cards.edit_own` appears in the authenticated permissions and `cards` in the installed modules.
- `admin/tests/auth.rs`: two menu entries were added.
- `admin/tests/decision_cache.rs`: `cards.rs` is added to the list of configuration writers that run under the gate lock. That is correct: `save_settings` writes under `governance.lock()` (`cards.rs:418-436`).

---

## Part 4 — roadmap and documentation honesty

- **"no generic entity path reaches a card" / "Only the `cards` module reads and writes cards":** true for `EntityAccess`, false for the plugin host (J1). `ARCHITECTURE.md:431` itself mentions plugin reads.
- **"tested by recording every hook payload, row, revision and the export":** an in-process spy, not a plugin (Part 3).
- **"someone else's card under `user.administer`, the takeover rule and the step-up":** the step-up applies only to session actors (H3, J8). The write happens after the lock (J8).
- **"renaming or deleting the bundle is refused":** not on import (J6).
- **"deleting an account deletes its card":** best-effort, with orphans possible (J7).
- **"chosen: active accounts whose card is turned on":** others can turn it on (J2).
- **"bylines instead of usernames on every public page":** true for `Site/*`. The preview and admin lists still show usernames to editors without `user.view` (J13). The help text "Usernames are never shown" overstates this.
- **`fb69321` (cache line):**
  - The list of cached surfaces, and the statement that a harness exists only for card surfaces, bylines and the settings import, are accurate.
  - "The epoch … makes stale pages impossible on its own" is accurate for the page cache. It is also why J4 is cheap for an attacker. That cost is not mentioned.
- **`84da67e`:** the three remaining items for translations and the three for terms are stated accurately.
- **Admin module doc:** the "site's account links" claim is false (J13).

---

## Go / no-go

**(a) Enabling public card pages on a real site:**

- **`chosen`, registration closed, no plugin holding `entity:*:card`: conditional go.**
  - Audiences, caching, blocking and the 404 behaviour hold.
  - Fix J2 first, so that administrators cannot publish on an account's behalf.
  - Rate-limit own saves (J4) on any site with many accounts.
- **`chosen` with open registration: no-go** until J4 and J5: the cache flush, unmoderated pages on the site's origin, and display-name impersonation.
- **`authors` on an existing site whose accounts already saved cards: no-go** until J3. Display names and fields typed under "Cards are private on this site" are published without consent.
- **Any site with a plugin that may hold `entity:read:card` or `entity:write:card`: no-go** until J1.

**(b) Giving `user.administer` to limited administrators: conditional go.**

- **Holds:** for writes, the takeover rule and the session step-up are enforced on card changes (confirmed by reading and by test), and audits record no values.
- **Before relying on it:**
  - J2: they can publish and rename covered colleagues' cards against their choice.
  - Limited administrators read every account's private card fields, more privileged accounts included (J13). Decide whether that is acceptable.
  - J8's window is small.
  - H3 still lets a stolen session delete accounts, and now their cards, without a step-up.

---

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| J1 | Plugin host reads/writes cards; `owner_id` trusted | Low-Medium | fix written (`a76cb69`; nineteenth review: fixed for every reported path; K3 follow-up written: no reference field targets a card, and the generic entity service refuses card writes), awaiting independent verification |
| J2 | Others turn an account's card public | Low-Medium | fix written, awaiting independent verification (nineteenth review: fixed; K11 owner decision) |
| J3 | Retroactive exposure on settings change; no opt-out in `authors` | Low-Medium | fix written for audiences and pages, awaiting independent verification; rest open (ROADMAP; K7 owner decision) |
| J4 | Any account flushes the anonymous cache; unbounded revisions | Low-Medium | fix written, awaiting independent verification; K4 and K5 follow-ups written (consent, link and trimming in the save's transaction; trimming never deletes the current revision) |
| J5 | Self-published pages, display-name impersonation, `owner` ambiguity | Low | fix written for publication, awaiting independent verification; display names open (ROADMAP) |
| J6 | Import deletes the fixed card bundle | Low | fix written, awaiting independent verification |
| J7 | Orphan cards outlive accounts | Low | fix written, awaiting independent verification (a first save now writes its card and link in one transaction) |
| J8 | Write after lock release; test uses step-up-exempt actor | Low | partly fixed (test steps up for real; authority re-checked after the write); the write after the lock remains (ROADMAP) |
| J9 | Token scope does not narrow "own" reach | Low | fix written, awaiting independent verification |
| J10 | Stale and pre-seeded audiences | Low | open (ROADMAP) |
| J11 | Entry forms are not access controls for cards | Low | fix written, awaiting independent verification |
| J12 | Per-author byline cost, uncounted plugin calls | Low | open (ROADMAP) |
| J13 | Info items, terminology | Info | recorded / owner decision on terminology |

## To run when the machine allows

Use a separate target directory and run each database-backed test on every backend (Postgres, MySQL, MariaDB, SQLite).

```
cargo test -p corlith-kernel --test cards --test api --test kernel
cargo test -p corlith-admin  --test cards --test pages --test structure --test auth --test decision_cache
cargo test -p corlith-entity
npm --prefix frontend test -- cards
cargo xtask e2e     # frontend/e2e/cards.spec.ts has never run
```

**Exploit tests to write first:** J1, J2, J6, J4, then J9, J10, J11 and J7.
