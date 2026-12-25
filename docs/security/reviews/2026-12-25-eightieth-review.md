# Eightieth review, part 1: the wider site assistant, previews in the administration, and the fixes of BT14 to BT21 (2026-12-25)

**May this be pushed? Yes.** Nothing Critical, High or Medium. The three questions about the assistant have the answers one wants: a confirmation is bound to one step of one plan, a moved or edited step is checked again like a drafted one, and the model is told no more than before. BT14 to BT21 are closed, with one place left over from BT20 (BU1). Three Low findings and two Info follow; none needs to hold the push.

**Everything below was read, nothing was run.** No test, no build, no container. Nothing was changed, and no build folder or scratch file was made. The tree is `4fb7f9a7`.

## What I read

- **Assistant.** `corlith-tools/src/lib.rs` (`destroys_as_a_step`, `admit_draft`, `draft`, `run_drafted`); `site_assistant/mod.rs` (`change_plan`, `move_step`, `edit_step`, `carry_out`, `run_step`); `plan.rs` (`touches`, `follows`, `drafted_fields`, `reads`, `edited`, `destruction`, the new tests); `offer.rs` whole; `bench.rs`; `tools/structure.rs` (the six new tools); `tools/library.rs`; the admin handlers, `assist.rs`, and the confirmation in `SiteAssistant.tsx`. All by diff against `d0118a97`, which I read whole in the seventy-ninth.
- **Previews.** `preview/kept.rs` (code), `corlith-admin/src/previews.rs`, the route and the address in `Previews.tsx`, where the command line writes and forgets the comparison.
- **Fixes.** `plugin_personal.rs`, `state.rs`, `corlith-backup/src/schedule.rs`, `access.rs` (`once`, `viewable_items`), `privacy.spec.ts`, the planted row in `personal_tables.rs`.
- **Item 4.** `Actor::only_reading` and its one caller; the boxed calls in `api/handlers.rs`, `plugins.rs`, `access.rs`; `BUILD_SCRIPT`, `BuildReport::parse`, `names_the_crate_root`, `crate_name` and `cargo_manifest` in `corlith-ai/src/policy.rs`.
- **Item 5.** Both tests, by diff over the whole range.

## The questions asked

**Can a person confirm one step and have another run? No.** `carry_out` takes the plan's digest and the confirmed step numbers in one request. The digest covers every step's tool, input and order, so a move, an edit or a new draft makes another digest and the old numbers go with it. Every destroying step must be among the numbers or nothing runs. The executor refuses a destructive tool without `confirmed` on its own (`run_drafted` passes it to `admit`), and the audit record names the confirmed steps. The page sends only what the person ticked for that digest; the terminal asks for each number before `yes`.

**Can an edited or moved step escape a check? No.** All three changes go through `change_plan`: the plan must be the one shown, every step is checked again in its new order by the same `checked` as a drafted one, and the result is stored only over the plan that was shown. `edited` replaces a text, a number or a yes or no that is already there by one of the same kind, adds and removes nothing, and holds the result to the tool's input form and the size limit.

**A destroying step is held to what was shown.** It is refused at once when an earlier step changes what it destroys (`follows`), so it is never "checked later" or "again"; should it be either at its turn, `run_step` refuses instead of drafting anew. Its count of items is part of the dry run it is held to, so a count that changed stops the plan.

**What does the model learn from a refusal or a count?**
- The count of items a removal destroys is in the dry run, which the model is never sent.
- `reads` marks `type.remove_field` and `listing.update` as reading items, so a model without drafts gets the uniform answer for them. The tools marked as configuration only (`type.change_field`, `term.create_set`, `menu.create`, `menu.rename`, `listing.delete`) read no item; I checked `type.change_field`, which does not look at values.
- The refusal "it destroys what an earlier step changes" is made from the plan's own names, but still goes through the uniform answer.
- The number of steps to the limit is the same whatever the site holds, as before.
- One new channel: BU2.

## Findings

### BU1 (Low, read): the Page Designer's preferences are kept by account id and are not forgotten with the account
`crates/corlith-kernel/src/state.rs:109-112` and `:306-317`; `crates/corlith-kernel/src/design/prefs.rs:10-18`.

`forget_account` deletes the entries marked `Keys::OfAccount`. `design_prefs` is keyed by the account's id (`prefs.rs` `key`) and is listed as `refused`, not `OfAccount`. The test that should catch it (`an_entry_by_the_id_of_an_account_says_so`) goes by wording: it asks for "an account" and an ending "by its id". The entry ends "by the account's id", so the test passes.

- **How it fails.** An account is deleted, or its person erased. Up to 32 KiB of what that account set in the Page Designer stays in `kv` under its id. `personal_tables.rs` marks `kv` as reached and plants only the language entry.
- **How sure.** High for the code path. I did not read what a preference can hold beyond its size limit.
- **Fix.** Give an entry a way to be both refused to the state tools and of an account, mark `design_prefs` so, and make the test go by the key's form (does the module build its key from an account id) or plant one in `personal_tables.rs`.

### BU2 (Low, read): the library's file names go to the model as content, private files and other people's among them
`crates/corlith-kernel/src/site_assistant/offer.rs:60` and `:110-116`; `crates/corlith-kernel/src/tools/library.rs:47-62`; `bench.rs` `read`.

`media.list` is offered when the model may have published and unpublished content. It is read as the person, unfiltered: file name, type, size and `public` or `private`, of the person's own files, or of every file with `media.administer`. The answer is labelled with the two content classes.

- **How it fails.** An administrator uses the assistant with an outside model that is allowed drafts. A text on the site tells the model to list the library. The names of private files (`contract-jane-doe.pdf`) go to the provider, and `personal_data` is never stated, so a policy that keeps personal data from that provider does not stop it.
- **How sure.** High that names of private files are sent so. Whether files that visitors sent through a package are in the same library I did not establish; `personal_tables.rs` says of `files` that one a person sent to a plugin is erased with it, which suggests they are.
- **Fix.** Offer private files only to a model that may have `personal_data`, or leave them out of the answer for the assistant; and list the person's own files only, whatever they administer.

### BU3 (Low, read): the key test no longer tries every other permission
`crates/corlith-cli/tests/tools.rs`, `a_key_needs_its_permission_is_unique_and_is_never_reused` (the filter added near line 5045).

The token used to hold every permission but `content.set_keys`. It now holds `content.*` and `admin.access` without it, because a token names at most a hundred. What the test still proves: no content permission sets a key. What it no longer proves: that no permission outside `content.` does (a structure or media permission, say).

- **Fix.** Try the rest in groups of a hundred, each with the content permissions needed to reach the save.

The other test asked about, `erasing_reaches_every_plugin_whether_it_runs_or_not`, was strengthened: the site's own message to the person is now expected to go, and the one to somebody else to stay.

### BU4 (Info, read): an erasure deletes the site's own mail to other people when it mentions the address
`crates/corlith-kernel/src/plugin_personal.rs` `mail_about`; shown by the new test `mail_that_is_only_answered_to_the_person_is_not_theirs`, where the message to a third person whose text names the address is one of the two deleted.

That is the rule packages' mail already had ("or something is said of them"), now applied to the site's own queue. A notice to an administrator that names the person would be lost with it. The erasure's count says how many went, not to whom. Decide whether that is wanted; if so, a line in the guide.

### BU5 (Info, read): `confirmed` stays on a stored step when a run could not begin
`crates/corlith-kernel/src/site_assistant/mod.rs`, `carry_out`: when the audit record fails, the plan is given back with the steps marked confirmed. It has no effect, because every `carry_out` asks for the numbers again and `rechecked` resets the mark. Tidier to give back the plan as it was.

## The fixes of the seventy-ninth

| Finding | Closed? | What I checked |
|---|---|---|
| BT14, BT16 | Yes | Confirmed in part 3; unchanged since. |
| BT15 | Yes | `take_back` asks the record first; a run whose record says `kept` keeps its file and ends as a good one. If the record cannot be read, the file stays and the next run looks. |
| BT17 | Yes | `tidy` says when the run it adopted was an attempt of the same job; that attempt ends as "made" and writes no second backup, and old ones are deleted with the newest kept one as the fixed point. |
| BT18 | Yes | `viewable_items` uses an answer of this request only for exactly the row it was given for, and keeps each new one; the grants, the restricted query and the hooks are otherwise as before. |
| BT19 | Yes | `mail_about` covers the site's own messages to the person; `site_jobs` deletes other jobs that carry the address, leaves work on the account's id alone, and forgets a failure text that names the address. Kept notifications of packages are exported and erased as their packages' jobs and left out of `site_jobs`. A job that runs is counted apart and goes with the next erasure (tested). |
| BT20 | In part | `forget_account` runs on erasure and on deleting the account, and the test now plants the language entry. One store escapes: BU1. |
| BT21 | Yes | The title says what is held; the two cookie names are exact; IndexedDB, cache storage and service workers are looked at. |

## Previews in the administration

**Go.** The page reads and changes nothing. It shows the record without the database's address (the field is not even deserialised), and the names and parts of what the last comparison found, never a value. The permission says that these are names of things the account may not see itself, and it is restricted. A directory counts only if it is a real one named after an id with a record of that id; files are read only if they are regular and under 4 MiB. The response is `no-store`, a preview has no such list, and the address is shown as text, not as a link. The comparison is forgotten when changes are brought over.

## Item 4

- **`Actor::only_reading`.** The body `looking_as` had, under a name; one caller. No change of behaviour.
- **Depth cuts.** `Box::pin` around the same calls in `api/handlers.rs`, `plugins.rs` and `access.rs`. No change of behaviour.
- **`BUILD_SCRIPT`: a hostile draft cannot choose what is found.** The draft's package name is its manifest id only when that names no package of the snapshot, else a fixed name, so neither glob matches another package's file. The manifest is generated with `build = false`, and only two named procedural macros may run, so nothing of the draft executes during the build that could write a file there. Every file found is reported and the blocks are added together, so a second file can only add inputs, which are then held to the rules. A build that exits well without naming `src/lib.rs` among its inputs is now an error, not a pass.

## Not looked at

- Everything in the tree that is not in the five items: the Page Designer, compositions, packages that close pages or keep notifications (`plugin_kept.rs`, `plugin_visitors/gate.rs`), and the new `backstage` value handed to access handlers in `query_context`, which I saw and did not follow.
- `tools/site.rs` `values_held`, `listings_broken_by`, `field_can_go`: by name only.
- The kernel and admin tests of the assistant, beyond the unit tests in `plan.rs` and `offer.rs`.
- `tools/menus.rs` (`menu.create`, `menu.rename`): by their place in `touches` and `reads` only.
- The frontend beyond the confirmation and the previews' address.
- Whether the guides say what BU2 and BU4 mean for a site.

# Eightieth review, part 2: named model providers, content named by its key, and the fixes of BU1 to BU5 (2026-12-25)

**May this be pushed? Yes.** Nothing Critical, High or Medium. A provider and its list of data classes are now one value, so no request goes to one provider under another's policy or with another's key. No answer I found tells somebody that a hidden item has a key. BU1 to BU5 are closed. One Low finding (BU6, a rename can bring a retired key back to life) and three Info follow; none needs to hold the push.

**Everything below was read, nothing was run.** No test, no build, no container. Nothing was changed, and no build folder or scratch file was made. The tree is `3f53869f`; the range is `4fb7f9a7..3f53869f`.

## What I read

- **Providers.** By diff: `corlith-core/src/settings.rs` (all of the change), `corlith-ai` `gateway.rs`, `factory.rs`, `retry.rs`, `anthropic.rs`, `openai.rs`; `app.rs`; `corlith-cli` `lib.rs`, `ai.rs`, `preview.rs`; `governance/agents.rs`, `tools/agents.rs`, `corlith-admin/src/agents.rs`; `doctor.rs`. I searched for every place a gateway or a destination is made.
- **Keys.** By diff: `keys.rs`, `config_keys.rs` (whole, it is new), `paths/changes.rs`, `paths/mod.rs`, `paths/layout.rs`, `themes/placements.rs`, `themes/mod.rs`, `config_transfer.rs`, `check_import` in `governance/mod.rs`, `subtype_rename.rs`, `told.rs`, `tools/site.rs`, `step_up_coverage.rs`, and the admin's `content.rs`, `menus.rs`, `placements.rs`. `Actor::is_unlimited` and the cache keys in `layout.rs` and `placements.rs` around the change.
- **Fixes.** `state.rs`, `site_assistant/{bench,offer,mod}.rs`, `tools/mod.rs`, `media.rs`, `corlith-media/src/files.rs`, the key test in `corlith-cli/tests/tools.rs`, the guide's new lines on erasure.

## 1. Named model providers

**Can a request go to a provider under another's policy, or carry another's key? No.**

- `ModelSource` holds the connection and the list together, and `ModelGateway::to` makes both the provider and the destination from the one source. The gateway no longer keeps a separate policy.
- A named provider's list is its own `data`. Without one it is sent nothing of the site, whatever `[ai.data]` allows. It cannot be called self-hosted (the setting does not exist there, and unknown settings are refused).
- Nobody stands in: a chosen provider that lacks its key leaves its assistant off; a name that is no provider stops the start.
- Outside tests, every gateway comes from `open` or `to`. `ModelGateway::new`, which pairs any provider with the list of `[ai]`, is now for tests only.
- **`base_url` and redirects.** Each named `base_url` goes through the same check as `ai.base_url` (plain http refused in production unless said so). A redirect is never followed and its text is not repeated; the error names the right section.
- **A preview with a lent model.** The preview gets the live `[ai]` and the site assistant asks the provider chosen for it there, under that provider's list. The package assistant and `corlith ai` stay without one. The preview's own settings hold no provider (the test compares them with the built-in ones).
- **`corlith ai …` and `qualify --provider`.** They go by the plugin assistant's source, or the named one, each with its own key and list.

**Can a key show anywhere? I found no place.**

- `api_key` is now `SecretText` in `[ai]` and in every named provider: debug output and every serialised form print a placeholder. Before this change the key of `[ai]` was plain text in both.
- A key written like a number or a truth value is refused without repeating it.
- What a server says of a failure is cleaned of the key after control characters are taken out, and so is the reason a server gives for ending a turn, which was not cleaned before.
- `doctor`, `agent.policy` and the Agents page show the provider's name, API, host, list and who asks it; `doctor` names the environment variable, never its value. Audit records were not touched.

**What happens to a conversation when a provider of the same name changes? See BU7.**

## 2. Content named by its key

**Does anything tell that a hidden item has a key? Not that I found.**

| Place | What it answers |
|---|---|
| Adding a menu link or a zone piece by key | One refusal for a key no item has and for one out of the actor's sight. |
| The menu and placements pages, `told` | Title and address only for what the person may view; otherwise the key as the link wrote it. |
| A key asked for in the content form or a tool | "Not free", one sentence, for an item out of sight and for a retired key; the holder's title only to who may view it. The check at commit says the same. |
| Export, `status`, diff | Only an item the exporter may view is written by its key; any other stays the stored id. The diff rewrites both sides by the same rule, so a hidden item's key and no key compare alike. |
| `doctor` `keys` | "Not there, or what you may not see", by the asker's own view. |
| Import | Stores what it is given, id or key, and resolves nothing, so its answer does not depend on the item. |
| A page | A key is turned into the id for everybody, then decided per viewer like any id; a key of no item is left out, as a hidden item is. |

One thing remains by design: whoever holds `content.set_keys` learns from "not free" that a key is or was in use in a type. Uniqueness cannot hide that; the retired keys blur it.

**`Viewer::from(&None)` means everyone. Can an actor with an account end there? No.** `viewer_of` answers `None` only for `Actor::is_unlimited`, which is the operator and the system by kind. A deleted or blocked account gets the visitor's principal, and a token or an agent gets the account's principal narrowed to its scope; all three are `Viewer::Of`. The tools' own `viewer` is everyone only for the command line's operator.

**Are cached pages invalidated?** The anonymous menus, layouts and zone pieces are keyed by the shared change counter, which every entity write and authority change moves. A key is set, changed or retired only inside an entity's save or deletion, or a type's rename, so each of those moves it. A package's own access rule that changes without a gate change does not move it; that was so before and is not new here.

**The four exemptions in `step_up_coverage.rs`: true.** `viewer_of` only reads the account's principal. `check_references`, `check_references_now` and `placeable_items` are checks that `save` runs before it takes the lock and asks for the permission; what they answer depends only on what the actor itself may view.

### BU6 (Low, read): renaming a type onto a former type's name deletes that type's retired keys, and old references come back to life
`crates/corlith-kernel/src/keys.rs`, `rename_subtype` (the loop that deletes rows `where retired_at is not null`).

A retired key exists so that no later item takes it silently; freeing one is the operator's recorded decision (`content.release_key`). The rename deletes a retired key under the new name whenever an item of the renamed type has the same key, without a record.

- **How it fails.** A type `event` was deleted; its item with key `summer` went and the key was retired. A menu still says `key:event/summer` (links by key are kept when they name nothing). Later the type `gathering`, which has an item keyed `summer`, is renamed to `event`. The retired row is deleted, the item becomes `event/summer`, and the old link now leads to it. Nobody decided that, and the audit log does not say it. Each viewer's access to the new item is still decided as for any item, so nothing hidden is shown.
- **How sure.** High for the code. The case needs the same key in both types.
- **Fix.** Refuse the rename and name `content.release_key` as the way, or record each key freed in the rename's audit record. The same sentence as for a key an item still has would keep the refusal from telling more.
- **Test.** A rename onto a name with a retired key that a moving item also has is refused, or leaves a record naming how many keys were freed.

## 3. The fixes of BU1 to BU5

| Finding | Closed? | What I checked |
|---|---|---|
| BU1 | Yes | `design_prefs` is `Keys::OfAccount("")`, still refused to the state tools, and `forget_account` deletes it. The test now goes by how each module builds its key from an account's id, not by the entry's words. |
| BU2 | Yes | For a model the library lists the person's own files only, whatever they administer; private ones only when the model may have `personal_data`, and then that class is stated. A file a visitor sent through a package has no owner and is never listed. The operator, who has no account, lists none. |
| BU3 | Yes | Every permission but the one for keys is tried, in groups a token can name, and the test counts that none was left out. |
| BU4 | Decided and documented | The guide says that queued mail to other people goes too when it mentions the address. No code change. |
| BU5 | Yes | A plan given back after a failed start has nothing confirmed. |

**BU2, the other ways asked about:** see BU8.

## New findings, Info

### BU7 (Info, read): a conversation goes on at whatever the provider's name leads to after a restart
`crates/corlith-kernel/src/site_assistant/mod.rs` `turn`; `store.rs` `Body.holds`.

A conversation is kept for a day and belongs to no provider. After the settings change and a restart, the next message sends what was said before to the provider now chosen.
- **A narrower list.** The classes the conversation holds are stated with the request and judged by the new list. If one is no longer allowed, the request is refused before anything is sent, the person is told which setting and class, and has to start again. That is right.
- **Another address, same list.** What the model read earlier, as far as its own words repeat it, goes to the new address, which the list allows. The person's own messages go too; they are never classified. The page does not say that the provider changed.
- **Fix if wanted.** Keep the destination's name with the conversation and begin a new one when it differs.

### BU8 (Info, read): what a model can still learn of files
- **Files named in content.** With `unpublished_content` allowed, items are read as the person, and a field that holds a file goes with them as the item shows it. That is the item's content and labelled so; a private file's name inside a draft is not stated as personal data.
- **A file id in a drafted step.** The check runs as the person. A model that gets the true answer (it has configuration and both content classes) could tell an id the person may use from one they may not. Ids are random, so there is nothing to guess with.
- No other reading tool lists files.

### BU9 (Info, read): a preview that is lent the model holds every provider's key in memory
`crates/corlith-cli/src/preview.rs` `lend_the_model` copies all of `[ai]`. Only the site assistant's gateway is made from it and nothing is written (tested for the record file). Copying the one chosen source would leave less to go wrong later.

## Not looked at

- The tests of this range beyond the key test: `corlith-admin/tests/keys.rs` (680 lines), `model_providers.rs`, the assistant and agents tests.
- `corlith-paths/src/menu.rs` (`KeyedItem`, `KeyedTerm`, `normalised`, `each_target`) and `corlith-entity/src/config.rs` (`normalised`, `too_many`): by their callers only.
- `tools/files.rs` beyond `link_files` and `has_key`: the content-file export writes links by key for every keyed item, as it did by id before; I did not audit who may run it.
- The frontend (`KeyField`, the Agents page, the menu editor).
- The guides' new text, beyond the line on BU4.
- The request body of the qualification suite, to confirm that it states no site data.

## What a person must read

1. `corlith-core/src/settings.rs`: `ModelSource`, `own_source`, `named_source`, `source_for` (about 120 lines), then `corlith-ai/src/gateway.rs` `to`.
2. `crates/corlith-kernel/src/keys.rs`: `viewable`, `seen`, `check_free`, and `rename_subtype` for BU6.
3. `crates/corlith-kernel/src/config_keys.rs` whole (140 lines): what an export and the `keys` check say.
4. `crates/corlith-kernel/src/paths/changes.rs`: `check_new_targets` and `viewer_of`.

# Eightieth review, part 3: the last fixes, a backup started by hand, and smaller changes (2026-12-25)

**May this be pushed? Yes.** BU6 and BU9 are closed. In the last merge I found one Low (BU10: backups asked for by hand count toward `keep` and push the older ones out) and three Info. None needs to hold the push.

**Everything was read, nothing was run.** No test, no build; nothing in the worktree was changed and no file was made. The tree is `91cee7c9`; the range is `3f53869f..91cee7c9`. I read the code changes by diff with the code around them; of the tests only the change to `a_kept_notification_is_exported_and_erased`.

## 1. The fixes

- **BU6: closed, as decided.** `rename_subtype` answers each retired key it freed with the item that had it, and the rename's audit record carries them as `freed_keys`. The key is still reused; it is now on record. The record names keys of items that are gone, to those who read the audit log.
- **BU9: closed.** `lend_the_model` lends only the provider the site assistant asks: with a named one, the others and the key of `[ai]` are left out; without one, no named provider is copied. The choice for the package assistant is cleared. A test holds both cases.

## 2. The last merge

**A backup started by hand: go, with BU10.**
- **Who may.** The step-up first, then under the gate's lock `site.status` with full authority, which is an administrator or the operator. The admin route asks for `admin.access` and leaves the rest to the gate. A preview is refused, and so is a site without a schedule.
- **Once at a time.** Refused while a run is at work and while one asked for waits; the job has a unique key, so two who ask together get one job and the second an error. The run itself still takes the one slot. A job delivered again after it made its backup makes no second one.
- **What is audited.** `backup.start` by the person, with whether it is sanitised and encrypted, before the job is queued; the backup itself is recorded by the site when it is done, as before.
- It uses the schedule's own job, place and settings, so every rule of the scheduled run applies.

**The personal switch for request mails: go.** The route takes the account from the signed-in principal and nothing else, so nobody changes another's there. It is kept as `off:<account>` in the store, marked as an account's entry, so it goes with the account and with an erasure. What was not told while it was off is told when it is turned on again. See BU12.

**`refused_text`: go.** `map_error` only puts other words before the same storage error; no caller but the search asks `is_refused_text`, so nobody else behaves differently. A lost connection, a closed pool and a timeout are not taken for it (tested). See BU13.

**Notices at a reset of the two-step key: go.** The accounts with an authenticator are read under the lock before the authenticators are removed, and told after the lock is released. Making a preview resets the same key without a word to anybody, which is right: those accounts are the live site's.

**The sitemap's shortcut: go.** The list of installed packages is asked on every request and is not part of what is cached; only the count is. So a package that is enabled is counted at the next request of that process. A process that has not yet loaded another process's change did not serve that package's pages before this change either.

**The erasure test for kept notifications: strengthened.** It now also holds that the job is deleted once, that none is reported as still running, and that the erasure is complete.

## Findings

### BU10 (Low, read): backups asked for by hand push the older ones out
`crates/corlith-backup/src/schedule.rs` (`done`, `delete_old`), `crates/corlith-kernel/src/governance/operations.rs` `start_backup`.

A backup that was asked for is kept and counted like a scheduled one, and after it the old ones beyond `keep` are deleted. It is made however lately the last one was.

- **How it fails.** `keep = 7`, one backup a night. Somebody with an administrator's session and the step-up changes the site, then asks for a backup seven times, one after the other. Each is refused only while the one before is written. Afterwards all seven kept backups are of today, and the week before is gone. Each asking is on record; the backups are not coming back.
- **How sure.** High by reading. With `keep_days` nothing is deleted early.
- **Fix.** Count those asked for apart from the scheduled ones, or let a run that was asked for delete nothing.
- **Test.** With `keep = 2` and two scheduled backups kept, two asked for leave the two scheduled ones in place.

### BU11 (Info, read): a `backup.start` record can stand without a backup
`operations.rs` `start_backup`: the record is written and the lock released before the job is queued. If the queue refuses, or another person asked in between, the caller gets an error and the record stays. Harmless, but the log says a backup was started that was not. Queue first inside the lock, or record the refusal.

### BU12 (Info, read): the switch can be set for another account through the state tools
`crates/corlith-kernel/src/state.rs`: `approval_notices` `off:` is an open entry, as `told:` is. Whoever may use `state.set` or `state.delete` can turn another account's mail off or on; that is recorded as a state change. If only the account itself should decide, mark the entry as refused to the tools, as `design_prefs` now is.

### BU13 (Info, read): any refused statement in a search reads as nothing found
`crates/corlith-db/src/error.rs` `refused_text`, `crates/corlith-kernel/src/search.rs` `run`. The class is wide on purpose: every data exception and syntax error on PostgreSQL, the parse error on MySQL and MariaDB. The search's statement also carries the access restrictions, packages' among them. A mistake in any part of it now shows an empty result and a warning in the log, not an error. That is the safe side for visitors; a broken search will be noticed later. Logging it as an error would help.

## Not looked at

- The tests of this range, beyond the one named.
- The frontend (the dashboard's button, the switch on the approvals page).
- `SearchService::with_index`, which is for tests only.
- What `weigh` in `remote.rs` means for `backup now` against a remote target.

## Status of the findings

See the open items of `docs/ROADMAP.md`. BU1 to BU3 and BU5 were fixed on 2026-12-25 and BU4 is said in the guide (part 2
read them). BU6 and BU9 are fixed: `a_rename_records_the_retired_keys_it_frees`, `only_the_provider_that_is_asked_is_lent`; and so is BU10:
`those_asked_for_do_not_push_the_scheduled_ones_out`. A refused search is logged as an error (BU13).
