# Tenth-pass security review — 2026-12-14

**Nothing was executed.** No cargo, npm, docker or test command was run for this review. Every claim below comes from reading the committed tree at `045d55a` (files read with `git show 045d55a:<path>`, because other agents were editing the working copy). The reviewer wrote none of this code.

**Scope.** Branch `foundation` at `045d55a`:

1. The ninth review's fixes (`44bf02c`): Z1–Z8, and Z11 in part. The eighth-review items the ninth called "partly" are re-checked here too: Y1, Y4, Y7, Y9 and Y11.
2. Media wiring (`95b3d4f`):
   - `crates/corlith-kernel/src/media.rs`;
   - `crates/corlith-admin/src/media.rs`;
   - `crates/corlith-media/**`;
   - the `/files/{id}` routes.
3. URL paths, redirects, menus and the sitemap (`95b3d4f`):
   - `crates/corlith-paths/**`;
   - `crates/corlith-kernel/src/paths/**`;
   - `crates/corlith-admin/src/{paths,redirects,menus,content_paths}.rs`.
4. The `menu_definition` prop rename and the page-test guard (`045d55a`).

Labels:

- **Traced:** I followed the code path in the source.
- **Suspected:** plausible from the code, but a link was not followed, or it depends on runtime behaviour.
- Comments, docs, test names and the ROADMAP were treated as claims, not evidence.

The commit message for `045d55a` says the full pipeline is green on all four databases. I did not see that run. "Fixed" below means "fixed by reading".

---

## Summary

- **Ninth-review fixes.**
  - **Fixed by reading:** Z3, Z6, Z8.
  - **Largely fixed:** Z2 and Z7.
  - **Z1:** fixed for raw markup. The frontend never renders a field value as markup, and load replies are typed. A typed residual remains: a load hook can still swap in valid formatted text in any format (A4), and can add file ids that the page describes and signs (A3).
  - **Z4:** fixed as reported, but its invariant fails (A1).
  - **Z5:** partly fixed (A5).
- **A1 (Medium) — the main finding.** A *successful* login or step-up clears its own throttle rows. So one account on one IP can loop the correct password and keep every hashing permit busy. Every other user's login, step-up and token redemption then answers "busy". This blocks open sign-up.
- **Media.** The upload gate, serving headers, private-file checks, storage keys, signing and image limits hold by reading. The main gap is **A2 (Medium-Low)**: the attach check compares the file's owner with the *entity's* owner, not the writer's. An editor or plugin can attach another user's private file to a published item, and `/files/{id}` then serves it to everyone.
- **Paths, redirects and menus.** No open redirect, no shadowing of real routes, and no disclosure to anonymous visitors were found. The issues are:
  - cost (A11: an uncached sitemap of up to 50k URLs);
  - a redirect-loop check that encoded spelling defeats (A12);
  - alias squatting and a suffix oracle open to ordinary editors (A13);
  - an unreserved `/.well-known` (A14);
  - unreachable aliases (A15);
  - unnormalised config imports (A16).
- **Item 4.** The `menu_definition` rename fixes the crash. The guard checks one key on `Admin/` pages only. `Admin/Config/Index` still overrides `site`, and plugins can still inject page-contract keys such as `layout` on pages that omit them (A17).

Counts: 1 Medium, 1 Medium-Low, 1 Low-Medium, 14 Low, 7 Info.

The media and paths parts were read by two delegated reading passes of this same review, each reading the committed tree independently. I spot-checked A2 (`hooks.rs:90-92`, `media.rs:615-633`) and A12 (`store.rs:840-865`, `target.rs:108-120`) myself.

## Part 1 — ninth-review fixes: verdicts

| ID | Verdict | Evidence | Remains |
|---|---|---|---|
| Z1 | **Fixed for raw markup (traced); a typed residual (A4)** | `entity/src/service.rs` `load_round` now passes the reply's fields through `typed_load_fields`. A value equal to the stored one is kept. A changed value is kept only when `check_field` (normalise + `validate_value` + cardinality) finds no problem. Unknown keys and invalid values are dropped, never replaced by the stored value. In `FieldValue.tsx`, `SingleValue` no longer has an `isSafeHtml(value)` branch: a `formatted_text` value is shown as text, or as JSON. Markup reaches `FormattedText` only through `renderedOf`, which reads `formatted` as an own property and keeps only `isSafeHtml` items. `Home.tsx` reads `teasers` the same way. The server's `rendered_fields` emits an entry for every formatted field that has a value. The only remaining `dangerouslySetInnerHTML` is `FormattedText.tsx:23`, reached from `FieldValue` (server prop), `Home` (server prop) and `FormattedTextInput` (preview answer). Page props override shared props, so `page.props` handlers cannot supply `formatted` or `teasers`. | A load hook may still replace a formatted value with another *valid* `{value, format}` in any format the field offers. The default is any format, including `rich` or a site's widest. That text is then rendered as if an author had written it, which the save path forbids to plugins (`text.rs`, no author → refused). The ROADMAP notes this residual. See **A4** below. References that a load hook rewrites are not checked against storage: `check_field`'s `references` are discarded. |
| Z2 | **Largely fixed (traced); residual Low** | When the overflow bucket itself blocks, `delivery.rs` charges `recipient + group + shares` instead. `group` = `OVERFLOW_GROUP_PER_MINUTE` (2) per IPv4 /16 or IPv6 /32 (`limits.rs` `prefix_group`). The `ClientKey` text is built from explicit segments (`{a:x}:{b:x}:…`) and IPv4-mapped addresses are folded to IPv4, so a /32 always maps to one group string. Group rows are touched at cost 0 like the shares. `mail_resets` now runs 4 at once (`settings.rs:842`), each send capped at `RESET_SEND_DEADLINE` = 15 s, and `/healthz` reports resets waiting over 5 minutes. | (a) **Same-group denial.** An attacker who fills the overflow (about 6 networks) and also sends 2 requests a minute from the victim's /16 or /32 denies that whole group. One IPv6 /32 or one CGNAT /16 is often a whole mobile carrier or ISP, so one prepaid SIM on the victim's carrier is enough. Groups are also only 2 per minute for *legitimate* bursts while the overflow is full. (b) **Lane (suspected).** 4 lanes × 60 s / 15 s gives 16 stalled sends a minute per process. Accounts on an attacker-controlled domain whose recipient verification stalls the relay can still keep the lane behind, because admission counts requests, not lane time. This depends on the relay verifying synchronously. |
| Z3 | **Fixed (traced)** | `invoker.rs` calls `probation_tripped.notify_one()` on a trip. `spawn_watch` wakes on that signal as well as on its tick, and the builder starts it in every process by default (`app.rs:277`; only `testing()` turns it off), independent of `jobs.workers`. `Plugins::failed` keeps `FailedProbation`s across `rebuild_with`. `maintain` calls `enforce_failed(remembered)` under the gate and forgets them only after `settle` commits. If the version is no longer the active one, the failure is skipped. | As the ROADMAP says: a crash between the trip and the gated step forgets it. After a reopen the stored, failed version serves until the watch records it (moments). Not a trust issue: veto hooks fail closed. |
| Z4 | **Fixed as reported (traced); the invariant is not met (A1)** | `claim_and_hash` forgets the redemption attempt when hashing is busy. Login failures are also admitted per IPv4 /24 or IPv6 /48 (`max_failures_per_network` 500 per 15 min), and that attempt is forgotten on busy or success. | **A1:** a *successful* login or step-up clears its own attempt rows. So repeating a correct password costs a full hash and leaves no count, and one account on one IP can keep every hashing permit busy. The distributed form also remains: at 500 per 15 min per /48 or /24, saturating 8 permits at 100 ms takes about 150 networks. |
| Z5 | **Partly fixed (traced); bypass (A5)** | `TextFormat::widening` now flags reordering, added or duplicated filters, and Markdown `tables`/`strikethrough`. `check_import` judges a new or recreated name against `plain` with the full `widening`. `import_config` retires `text.format.<name>.use` grants of deleted formats. | **A5:** "leaving filters out" is always treated as narrowing, but removing a `Markdown { raw_html: Escape }` filter turns the author's raw HTML from escaped into live. Neither the `escape_text` check nor the `raw_html` check sees it, because the new format has no Markdown filter at all. |
| Z6 | **Fixed (traced)** | `Governance::lock()` runs the `on_lock_declare` hook (`text.declare_from(db)`) inside the lock's transaction before anything is checked, so `grant_refusal` sees the shared configuration. `table()` re-declares when it sees new documents. `save_format` and `import_config` call `revoke_forbidden_locked` in the change's own transaction. | Reads outside the gate (the permissions page) can be stale until that process takes a lock or rebuilds its table. That is display only. |
| Z7 | **Fixed for the executor and hit cost (traced); a per-page cap is not done** | Every render, restore and summary goes through `sanitise` → `spawn_blocking` behind a 4-permit semaphore. Restored or rendered `SafeHtml` is kept in a 32 MiB in-process LRU keyed by `cache_key:sha256(text)` and returned without another pass. That is sound: it never crosses a trust boundary, and the key changes with the format. | No cap on formatted bytes per page. A cold flood across many items queues behind 4 permits, so formatted pages are slow but the executor is free. `Memory::put` evicts with an O(n) `min_by_key` scan under a `std::sync::Mutex` on the async thread. With entries as small as about 200 bytes, n can reach about 160k, so each eviction costs milliseconds while the lock is held (Info). |
| Z8 | **Fixed (traced)** | `SelfServiceAudit::count` writes records about an *active* account one by one, up to 10 per account, action and hour, apart from the per-action cap. The summary names up to 20 account ids. Per-recipient mail admission (3 per hour) keeps a victim below 10. | Counts are per process and in memory (documented). |
| Z11 | **Display part fixed; caching part documented, not fixed** | `Object.hasOwn` is used in `FieldValue`, `Home` and `lib/fields`. A format change bumps the authority epoch, so cached pages are invalidated. | With `page_http_max_age_secs > 0`, browser and proxy copies are still not covered (ROADMAP:248). |

**Eighth-review items the ninth called "partly":**

- **Y1:** see Z2. Largely fixed, with a same-group residual.
- **Y4:** the Rust side holds, and the frontend undermining (Z1) is removed.
- **Y7:** see Z4. Busy redemptions are now forgotten, but A1 shows that hashing can still be saturated cheaply.
- **Y9:** fixed by Z8.
- **Y11:** fixed by Z3.

## New findings

### A1 (Medium, traced). Successful logins and step-ups are uncounted: one account keeps password hashing saturated.

- **Where:**
  - `crates/corlith-auth/src/user.rs:1208` admits the attempt by identifier and IP.
  - `:1272` `throttle::clear(LOGIN, &key)` deletes every row of that identifier on success, including this attempt (it carries the IP), and `forget_network()` deletes the network row.
  - `confirm_password` (`:460-493`) clears `STEP_UP` on success, has no IP or network budget, and is keyed only by account.
  - The hashing semaphore has `available_parallelism()` permits (`password.rs:89-140`).
  - No HTTP-level rate limit exists on `/login` (grep for limiter or governor: none).
- **Attack:**
  1. The attacker holds any one account: self-registered once sign-up opens, or any real low-privilege account.
  2. They open 5 concurrent loops of `POST /login` with the correct password. That is the identifier budget of attempts in flight, each recorded before the count is read.
  3. Every request costs one Argon2 verify, then deletes its own rows.
  4. A second account or a second IP doubles the load. Two accounts cover 10 permits, more than a typical 2–8-core host has.
- **Effect:**
  - Every other user's login, step-up and token redemption waits 5 s and answers "busy", indefinitely.
  - It costs about 10 requests in flight, from a single IP.
  - Each success also writes a session row, so the session store grows (suspected; session pruning not traced).
- **Fix (invariant: "no client can consume more than its share of hashing, whatever the outcome"):**
  - Charge *every* computed hash, success or failure, to a per-IP and per-network *rate* budget (for example, hashes per minute) that is separate from the failure counters, and that a success never clears.
  - Or give the semaphore per-network fairness: at most k permits held by one /24 or /48 at a time.
  - Apply the same budget to `confirm_password`, `claim_and_hash`, registration and password change.
- **Test sketch** (`crates/corlith-auth/tests/tenth_review.rs`):

```rust
#[tokio::test]
async fn a1_correct_password_loop_cannot_hold_every_hashing_permit() {
    let service = service_with_hashing(PasswordHashing::new().with_concurrency(2).with_max_wait(Duration::from_millis(200)));
    let me = create_active(&service, "attacker", "correct horse battery").await;
    let victim = create_active(&service, "victim", "victim password!!").await;
    let attacker_ip: IpAddr = "198.51.100.7".parse().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let mut loops = Vec::new();
    for _ in 0..5 {
        let (s, stop) = (service.clone(), stop.clone());
        loops.push(tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                let _ = s.authenticate_detailed("attacker", "correct horse battery", Some(attacker_ip)).await;
            }
        }));
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let outcome = service.authenticate_detailed("victim", "victim password!!", Some("203.0.113.9".parse().unwrap())).await.unwrap();
    stop.store(true, Ordering::Relaxed);
    assert!(matches!(outcome, LoginOutcome::Success { .. }), "victim was answered {outcome:?}");
}
```

### A2 (Medium-Low, traced). An editor or plugin can publish another user's private file by attaching it.

- **Where:**
  - `crates/corlith-media/src/hooks.rs:90-92`: `foreign = file.owner_id.is_some() && file.owner_id != owner`, where `owner` is `payload["owner_id"]` (`:138`). That is the *entity's* owner, not the principal who is writing.
  - `crates/corlith-kernel/src/media.rs:615-633`: `may_view` grants a private file to anyone who may view *any* entity that references it (up to `ACCESS_REFERENCES`).
- **Attack:**
  1. The actor has "update any content" but no media permission, or is a plugin with `entity:read:content` and `entity:write:content`.
  2. They read V's unpublished draft, whose image field names V's private file F.
  3. They update V's *published* item P with `attachment = {"file_id": F}`. Validation passes, because P's owner is F's owner. `entity.saved` records `file_references(F, P)`.
  4. Anonymous `GET /files/F` now passes `may_view` through P, and the original is served.
- **Why it matters:**
  - Plugins never get file bytes (`file.scan` gets metadata only), yet this makes them public.
  - It is the media analogue of the formatted-text rule that a writer with no author may only keep stored values.
- **Fix (invariant):** a *new* reference must be authorised for the writing principal. That means the writer owns the file and holds `media.upload`, or holds `media.administer`. Saves with no author (plugin host writes, nested saves) may only keep references the stored entity already had. Use the same `current_author()` at depth+1 test as `text.rs`.
- **Test sketch** (`crates/corlith-kernel/tests/media.rs`):

```rust
#[tokio::test]
async fn a2_an_editor_cannot_publish_another_users_private_file() {
    let (ctx, app) = app().await;
    let alice = user_with(&ctx, &["admin.access", "media.upload", "content.create"]).await;
    let f = upload_as(&ctx, &alice, Visibility::Private, png()).await;
    let p = create_published(&ctx, &alice, json!({})).await;
    let editor = user_with(&ctx, &["content.update.any"]).await; // no media permission
    let result = ctx.entity_access.update(&editor, p.id, json!({"fields": {"attachment": {"file_id": f.id}}})).await;
    assert!(result.is_err(), "editor attached a file they cannot manage");
    // The same through a plugin host write (no author): refused too.
    assert_eq!(get_anonymous(&app, &format!("/files/{}", f.id)).await.status(), 404);
}
```

### A3 (Low, traced). Load-hook file references are described and signed on the public page.

- **Where:**
  - `entity/src/service.rs` `typed_load_fields` checks the file field's shape only.
  - `kernel/src/media.rs:731-749` `page_media` and `:688-726` `view` describe every file id in the loaded fields. For images they sign one-hour derivative URLs, private ones included.
- **Attack:** a plugin holding `entity:write:content` rewrites an image field in its `entity.load` reply to `{"file_id": <victim's private image>, "alt": "x"}`. When `[media] styles` are configured, every visitor's `Site/Entity` props then carry:
  - the private file's filename, size and dimensions;
  - valid signed style URLs.
  So the private image is readable by anyone who views the page source. `/files/<id>` itself stays protected, because `may_view` reads `file_references`.
- **Fix:** `page_media` describes only files recorded in `file_references` for that entity id, intersected with the field values. Better still, `typed_load_fields` keeps stored values for `file`/`image` fields: the same rule as A4.
- **Test:** a non-reserved test module whose `entity.load` injects a private file id. The `GET /content/<id>` props `media` must not contain that id or any `/files/styles/` URL.

### A4 (Low, traced). A load hook can still author formatted text in any format the field offers.

- **Where:** `entity/src/service.rs` `typed_load_fields` accepts any value that passes `FormattedTextField::validate_value` (`field_type.rs:540-560`). That checks only the shape and `allowed_formats`, which by default allows any format. `text.rs` `rendered_fields` then renders it with that format.
- **Attack:**
  1. A plugin holding `entity:write:article` replies to `entity.load` with `body = {"value": "<img src=/… ><table>…", "format": "rich"}`.
  2. The format may be one no author of the item could use: a restricted format, or a site's `full_html` format.
  3. The visitor sees it rendered under that format's policy.
- **Why it matters:** the save path refuses any *new* formatted value without an author (`text.rs`, "no author"). Load is a second write channel into the same sink, with weaker rules. The output is still sanitised and the CSP still holds, so the impact is bounded by the widest format the site defines.
- **Fix:** in `typed_load_fields`, a changed `formatted_text` value must keep the stored `format` and the stored `value` (that is, a load hook may hide formatted text but not change it). Alternatively, re-validate through the text module's `entity.validate` rules with no author, which already refuse new values.
- **Test:** a test plugin changes `body` to `{"value":"<b>x</b>","format":"rich"}` on an item stored as `plain`. The page must not contain `<b>x</b>` as markup.

### A5 (Low, traced). Removing an escaping Markdown filter is not flagged as widening.

- **Where:** `crates/corlith-text/src/format.rs` `widening`, `filter_steps` and `same_or_fewer_steps`.
- **Attack:**
  1. A limited `text.administer` actor saves the built-in `markdown` format with `filters = [AutoLink, HeadingIds]`, leaving out `Markdown { raw_html: Escape, … }`.
  2. Nothing is flagged:
     - `same_or_fewer_steps` accepts any subsequence.
     - The "no longer escapes markup" check looks only for `EscapeText`.
     - The `raw_html` check requires a Markdown filter in the *new* format.
  3. Every stored Markdown text now goes to the sanitiser as HTML. Authors and visitors see `<a>`, `<img>` (listed hosts), tables and so on that the author wrote literally and expected escaped, up to `Policy::rich` minus `h1`.
- **Bound:** the policy is unchanged. It does make "escaping authors relied on" removable without full authority, the same class as Z5.
- **Fix:** model "escapes raw markup" as a property of the whole pipeline. The first filter either is `EscapeText`, or is `Markdown { raw_html: Escape }`. Flag any change that turns that property from true to false, whatever the filter list becomes.
- **Test:** `markdown` with its Markdown filter removed → `widening(&markdown)` is not empty, and `save_format` as a limited actor is refused.

### A6 (Low, traced). Usage tracks only the current revision, so files of older revisions are collected.

- **Where:**
  - `corlith-media/src/files.rs` `sync_references` replaces an entity's references with those of its *current* fields only (from `entity.saved`).
  - A released file becomes `Temporary`.
  - `collect_garbage` deletes it after `gc_grace_secs` (6 h).
- **Attack:** an editor with update rights removes another user's image from an item, then waits 6 h. The original and its derivatives are deleted for good. A revert then fails with "references a file that does not exist". The owner can also delete the file at once, because nothing tracks it.
- **Fix:** keep a file permanent while *any* stored revision references it. Release it only when revisions are purged.
- **Test:** save with F, then save without F. Advance past grace and run `collect_garbage`. A revert to revision 1 must succeed, and `/files/F` must still serve.

### A7 (Low, suspected). Refused or slow derivatives are retried on every request.

- **Where:**
  - `corlith-media/src/derivatives.rs:203-233` copies the whole original from storage to temp disk *before* `image::derive` applies its limits.
  - Refusals are not recorded: only the `media.derive` job swallows `Validation` (`kernel/src/media.rs:568-571`).
  - `ImageWorkLimits::default().derivatives = 1`, with `max_millis` = 20 s.
- **Attack:** an anonymous client loops on a public style URL of an image whose style is refused, or that times out after decode. Each request:
  - re-reads up to `max_bytes` (20 MiB; an S3 GET with egress);
  - in the timeout case, holds the only derivative slot for up to 20 s, starving every other new derivative.
- **Fix:**
  - A negative cache keyed by file, style and digest.
  - A ranged header read before the full copy.
  - A per-client generation rate.
- **Test:** pick a style whose working set exceeds the limit. Request its URL 5 times; storage `get` is called at most once (counting storage double).

### A8 (Low, traced). Any plugin can subscribe to `file.scan` without a grant.

- **Where:** `kernel/src/plugins.rs:1568-1574` classifies `file.scan` as `Data::Open`; see also `corlith-media/src/scan.rs:86-115`.
- **Effect:** a plugin with no capability receives the sha256, MIME type and size of every upload, private ones included. That is a confirmation oracle for known documents. Any failure of that plugin refuses every upload site-wide: suspension, busy, timeout or trap.
- **What holds:** the veto can only refuse; no plugin can approve anything, and plugins never see the bytes (traced).
- **Fix:** an admin-granted `media:scan` capability for subscription, with scan subscribers listed on the media settings page.
- **Test:** a plugin with no grants that subscribes to `file.scan` is refused at install or activation.

### A9 (Low, traced). Upload slots have no body-read deadline.

- **Where:** the router has no body or idle timeout (grep). The slot is held across `StreamReader` reads (`admin/src/media.rs:208-218`, `corlith-media/src/admission.rs:150-173`). Slots are counted per process.
- **Attack:** a compromised trusted account trickles bodies and holds its 2 slots indefinitely. Four such accounts hold all 7 open slots (defaults: total 8, reserved 1).
- **Fix:** an idle timeout per read (for example 30 s) and an overall deadline proportional to `max_bytes`.
- **Test:** a body reader that stalls after 1 KiB. The upload fails within the deadline, and `slots().in_use()` returns to 0.

### A10 (Low, traced). Private-file access checks amplify load.

- **Where:** `kernel/src/media.rs:622-633`. Each non-owner request runs up to 50 `entity_access.load` calls, load hooks included, on a `no-store` response.
- **Effect:** anyone who knows a private file id can loop on it. Ids appear in item fields.
- **Fix:** answer the reference/access question in one query, or have `page_media` issue short-lived signed URLs for private originals.
- **Test:** a counting load hook fires at most once per `/files/<id>` request.

### A11 (Low-Medium, traced). The sitemap and the public layout are uncached database amplifiers.

- **Where:**
  - `crates/corlith-kernel/src/paths/resolve.rs:270-339`. `/sitemap/1.xml` builds up to 50,000 URLs per request: about 250 OFFSET batches of 200, each with a noindex query and an alias query, so row scans grow as O(n²).
  - It has no server-side cache. `public, max-age=300` (`:215-226`) helps only behind a CDN.
  - The layout is built *after* the page cache on every anonymous hit:
    - up to 9 negative `alias_at` lookups for breadcrumbs (`layout.rs:250-255`);
    - the epoch, site and bundle reads;
    - `path.resolved` dispatched inline before the response (`resolve.rs:150-165`; suspected cost).
- **Attack:** a few anonymous clients looping `GET /sitemap/1.xml` on a site with about 50k items saturate the database.
- **Fix (invariant: an anonymous public endpoint costs O(1) database work on a warm cache):**
  - Cache sitemap pages in the `paths` bin, tagged with the content list, aliases, metadata and authority.
  - Use keyset pagination on `(created_at, id)`.
  - Cache breadcrumbs per item.
  - Dispatch `path.resolved` off the request path, bounded.
- **Test:** seed 5,000 published items. A second `GET /sitemap/1.xml` must issue at most 3 statements (statement-counting test database).

### A12 (Low, traced). Redirect loop and chain checks are bypassed by spelling and by mid-chain insertion.

- **Where:**
  - Sources are stored canonical and decoded (`changes.rs:129-147`).
  - Path targets are stored in their `encode`d spelling (`target.rs:114-118`), for example `/a%5B1%5D` or `/caf%C3%A9`.
  - `check_chain` (`store.rs:840-865`) looks each hop up by that encoded string, so it never finds a next hop whose source has a non-ASCII character or one of `[ ] % ^ | { } "`.
- **Attack:** with the *unrestricted* `redirects.administer`:
  1. Create `/a[1]` → `/b`.
  2. Create `/b` → `/a[1]`. It is accepted.
  3. Visitors and crawlers loop, and every hop calls `count_hit`.
- **Also:**
  - The walk goes forward only. Linking `a4 → b1` between two existing 4-hop chains makes a 7-hop chain, past `MAX_HOPS`.
  - An own-origin URL with the other scheme (`http://` on an https site) is stored as external, so its chain is never checked. This needs `redirects.external`.
- **Fix:** store and look up targets by canonical path in both the column and `check_chain`, and check the whole chain through the new edge, backward and forward.
- **Test:**

```rust
save_redirect(&ctx, &admin, None, "/a[1]", "/b", 301).await.unwrap();
assert!(save_redirect(&ctx, &admin, None, "/b", "/a[1]", 301).await.is_err());
save_redirect(&ctx, &admin, None, "/b2", "/caf\u{e9}", 301).await.unwrap();
assert!(save_redirect(&ctx, &admin, None, "/caf%C3%A9", "/b2", 301).await.is_err());
```

### A13 (Low, traced). Content editors can squat old URLs, and alias suffixes leak hidden aliases.

- **Where:**
  - A manual alias needs no `paths.administer` (`changes.rs:749-763`).
  - `taken()` ignores *automatic* redirects (`store.rs:535-545`), and `assign_alias` deletes the redirect at the chosen path (`:698-706`).
  - The flash message names the suffix that was assigned (`admin/src/content_paths.rs:102-113`).
- **Attacks:**
  1. **Squatting.** Page A moved from `/pricing` to `/plans`, which left an automatic redirect at `/pricing`. An author sets their own item's alias to `pricing`. Every inbound link now shows the author's page, and A's redirect is gone.
  2. **Oracle.** An author tries alias `q3-layoffs`. An answer of "address is `/q3-layoffs-2`" proves that an item they cannot view holds that alias. Aliases are generated from titles, so this lets them guess titles of unpublished or forbidden items.
- **Fix:**
  - A path held by any alias or any redirect is taken unless the actor holds `paths.administer`.
  - A collision with an item the actor cannot view is refused generically (or suffixed randomly), never suffixed deterministically.
- **Test:**
  - An editor sets `/pricing` over an automatic redirect: it is refused, and `/pricing` still redirects to A.
  - An editor setting an unpublished item's alias does not get `-2`.

### A14 (Low, suspected; depends on deployment). `/.well-known/*` is not reserved.

- **Where:** `reserved_prefixes` (`kernel/src/paths/mod.rs:163-173`) contains only module routes, `/build` and `/healthz`. `redirect_source` accepts dotted segments.
- **Attack:**
  - A `redirects.external` holder sets `/.well-known/acme-challenge/<token>` → `https://attacker/…`. ACME HTTP-01 validation follows redirects to other hosts, so the attacker can get a certificate for the site's domain.
  - With only `redirects.administer`, an internal target such as an uploaded text file at `/files/<id>` may serve the same purpose.
  - `/.well-known/change-password` is followed by password managers.
  - This applies only where the application, not a front proxy, answers the challenge path.
- **Fix:** reserve `.well-known`, and any first segment starting with `.`, for aliases and redirect sources unless the actor holds full authority.
- **Test:** a limited actor's `save_redirect(…, "/.well-known/acme-challenge/x", …)` is refused.

### A15 (Low, traced by Unicode property; confirm by test). Aliases can contain characters the resolver refuses.

- **Where:**
  - `slug.rs:166-200` `clean_once` keeps `is_alphanumeric` characters and combining marks: Hangul fillers U+3164, U+115F, U+1160 and U+FFA0 (Lo), and variation selectors U+FE00–FE0F and U+E0100–E01EF (Mn).
  - `canonical.rs:31-48` and `:96` refuse those characters as invisible.
  - The property-test alphabet (`tests/properties.rs:15-62`) includes none of them.
- **Attack:** a title such as `aㅤb`, with a `[title]` pattern, yields an alias nobody can reach.
  - `/content/<id>` 301s to it (`resolve.rs:204-213`), so the item 404s everywhere, and the sitemap lists a dead URL.
  - Any author can do this to their own item, an editor to items they may edit, and a plugin through `path_alias.generate`.
- **Fix:** `clean_alias` refuses whenever `canonicalise(encode(alias)) != Some(alias)`, and `clean_once` drops `is_forbidden` characters. Add these characters to the hostile alphabet.
- **Test:**

```rust
for t in ["a\u{3164}b", "a\u{fe0f}", "\u{115f}x", "a\u{e0100}"] {
    if let Ok(a) = clean_alias(t, false) { assert_eq!(canonicalise(&encode(&a)), Some(a)); }
}
```

### A16 (Low, traced). A configuration import stores menus and path settings without normalising them.

- **Where:** `MenuSchema::validate` and `PathsSchema::validate` only report (`kernel/src/paths/mod.rs:969-1039`), and `ConfigSchema` has no normalise step, so the raw document is stored. As a result:
  - link titles are not cleaned (bidi overrides, zero-width characters, unbounded length);
  - `MAX_MENUS` is not enforced;
  - links are not sorted.
  `resolve_links` serves titles as stored, and every menu is sent on every public page (`layout.rs:89-103`, `:391-397`).
- **Attack:** a `menus.administer` import gives a link the title `"a\u{202e}moc.live"`: spoofed link text on every page. Hundreds of menus inflate every response.
- **Fix:** imports store the `normalised()` document (add a normalise step to `ConfigSchema`, or route imports through `save_menu`). Enforce `MAX_MENUS` in the schema, and send only the menus the layout renders.
- **Test:**
  - After importing `menu.x` with a U+202E title and a 2,000-character label, `ctx.paths.menu("x")` holds the cleaned values.
  - Importing 21 menus is refused.

### A17 (Low, traced). Shared-prop ownership is not enforced; the new guard covers one key.

- **Shared keys:**
  - `site`, `auth` and `menu` come from the kernel (`kernel/src/shared.rs:20`).
  - `errors` and `old` are added by the HTTP layer only when absent.
  - A plugin's `page.props` can add *any other key*.
  - Page props override shared props (`http/src/inertia/props.rs:295-309`).
- **Holes:**
  - **(a) An override the guard misses.** `Admin/Config/Index` overrides `site` with the full `SiteConfig` (`admin/src/config.rs:65`). It works only because that struct has a `name`. The guard (`admin/tests/common/mod.rs:118-127`) checks only `menu`, only on `Admin/` components, only through `page()`, and only for array shape, so it misses this.
  - **(b) A plugin-supplied `layout`.** A `page.props` plugin can supply `layout` on every page whose handler does not set it, notably `Error`.
    - `SiteLayout` and `useLayout` trust it (`SiteLayout.tsx:23,42`, `useLayout.ts:5-9`).
    - The plugin can place arbitrary external navigation links on 404 and 500 pages. `layout: {}` crashes `layout.menus.main` and breaks the error page, SSR included.
    - The same applies to `formatted`, `teasers`, `urls` and `media` on any future page that omits them. Script stays blocked by the CSP, and `FormattedText` is reached only with `isSafeHtml` items, but a plugin `formatted` on a page that omits it would be a Z1-class sink.
- **What holds:** user data never chooses a top-level key. All page `Props` keys are static strings, and no plugin can set `site`, `auth`, `menu`, `errors`, `old` or `flash`.
- **Fix (invariant: a top-level prop has exactly one owner):**
  - The merge refuses a page prop that collides with a core or framework key.
  - Plugin additions go under `plugins.<id>`, or an allowlist that excludes every key in the `docs/PAGES.md` page contracts.
  - Rename `site` on `Admin/Config/Index`.
  - Widen the guard to every component and to every key in `CORE_KEYS ∪ FRAMEWORK_KEYS`.
- **Test:**

```rust
for key in ["site", "auth", "menu", "errors", "old"] {
    assert_eq!(page.props[key], shared_reference[key], "{component} overrides `{key}`");
}
// A test module whose page.props returns {"layout": {}}: GET /nope renders Error with no plugin layout.
```

### Info

- **A18.** The `purpose=file` signed path on `/files` is verified but never issued (`kernel/src/media.rs:653-655`; nothing calls `signed_query`). The signing key lives in KV namespace `media`, so read access to a database backup yields every private file, and there is no key rotation. Refuse `sig=` on originals until it is used, and add rotation.
- **A19.** `Quotas` default to unlimited, and there is no per-account upload rate. Every upload, refused ones included, writes two hash-chained audit rows under the gate lock.
- **A20.**
  - Text sniffing reads the first 8 KiB only. That is harmless as served (`text/plain`, `nosniff`, `sandbox`), but CSV formula injection on download remains.
  - `S3Storage::put` sets no `Content-Type` or `Content-Disposition`. A bucket served directly loses every serving defence; document that buckets must be private, or set metadata.
- **A21.** Public files are `public, max-age=86400`, so a deletion is not effective in shared caches for a day. Admin uploads default to `Public` (`admin/src/media.rs:186`), so images attached to drafts are public by URL. UUIDv7 ids are not guessable.
- **A22.** The admin alias and redirect lists show title-derived paths of items the actor may not view (`admin/src/paths.rs:79-111`), and `paths.administer` and `redirects.administer` are unrestricted. Filter the rows, or document that these permissions reveal those paths.
- **A23 (suspected).** The anonymous menu cache key `menus:anonymous:e{epoch}` (`layout.rs:208-222`) leaves one stale entry per entity write, in an `UNLIMITED` bin with no TTL.
- **A24.**
  - Breadcrumbs from the menu trail can include external, `mailto:` or `tel:` links, rendered through Inertia `<Link>` (`layout.rs:310-312`, `Breadcrumbs.tsx:19`). Use `<a>` for external links.
  - `menus.administer` (unrestricted) may link to other sites, while redirects to other sites need a restricted permission. This needs an owner decision.
  - The layout is not covered by page cache tags (as in Z11).

## Part 2 — media: what holds (traced)

- **Who may upload.**
  - `media.upload` is restricted. `grant_refusal` (`governance/mod.rs:517-524`) is enforced in `apply_grants`, `grant` and `revoke_forbidden_locked`, so `anonymous`/`authenticated` can never hold it, and sign-up has no default role.
  - The admin upload requires `admin.access` and `media.upload` *before* the multipart body is read (`admin/src/media.rs:178-179`). The kernel checks again, and once more under the gate (`kernel/src/media.rs:482`, `governance/mod.rs:452-453`).
  - CSRF is global.
- **Serving.**
  - Every `/files` response has `nosniff` and `default-src 'none'; sandbox` (`corlith-media/src/serve.rs:295-302`).
  - `Content-Disposition` is inline only for raster images, audio, video and `text/plain`. SVG and PDF are attachments, and the filename is ASCII-safe (`filename.rs:77-97`).
  - SVG is off by default, and when enabled it goes through an allow-list parser.
  - The sniffer refuses markup and executables. Raster re-encoding (on by default) removes JPEG/ZIP polyglots.
- **Private files.**
  - They are served `private, no-store`, and access is checked before conditional and range handling, so there is no ETag oracle.
  - A page with any private file is not page-cached.
  - Visibility is immutable.
- **Storage keys.** They are generated only, with a strict alphabet in `StorageKey::parse`, so there is no traversal. Local storage re-checks the canonical parent. Temp staging uses `tempfile`. `plan()` refuses storage directories inside the build directory.
- **Signing.**
  - HMAC-SHA256 with keys derived per purpose, verified in constant time over the canonical query only.
  - Expiry is bounded at signing and at verification. Private derivatives need an expiry.
  - The key is 32 random bytes, and plugins cannot read the `media` KV namespace.
- **Decompression bombs.** Header, structure, working-set and time checks run before decode, plus decoder `Limits`.
- **S3.** The endpoint comes only from operator settings, so there is no user SSRF. `Debug` omits the secret.

## Part 3 — paths, redirects, menus: what holds (traced)

- **No open redirect.** `parse_target` (`crates/corlith-paths/src/target.rs:104-207`) refuses all of the following:
  - `//` and `///`;
  - `\` raw or as `%5C`;
  - `%2F`;
  - dot segments, including `%2e%2e`;
  - control, whitespace and invisible characters;
  - every scheme but http and https (`javascript:`, `data:` and `vbscript:` in any case, or with leading space);
  - `https:/x`, `https:x` and user information (`@`, `%40`);
  - bad ports and non-ASCII hosts.

  `%25` is decoded once only. `Location` carries only an encoded canonical path or a checked URL, so there is no header injection. Own-origin URLs are reparsed as internal. External targets need the restricted `redirects.external`, checked under the gate.
- **No shadowing.** Reserved prefixes are compared lower-cased and transliterated (`reserved.rs:76-88`), and real routes always win over the fallback (`app.rs:481-491`). The gap is A14.
- **No disclosure to anonymous visitors.**
  - An alias of an item the visitor cannot view answers like an unknown path (`access.rs:809`, `resolve.rs:147`).
  - Case-variant and item-target redirects check visibility first.
  - Menus drop links to invisible items together with their children.
  - Breadcrumbs and the sitemap are filtered by visibility.
- **Sitemap and robots.** XML is escaped and restricted to valid characters. `robots.txt` refuses control and invisible characters.
- **Caching.** The anonymous menu cache is used only when the request has no bypass reason, and the page cache never holds the layout, so per-visitor menus do not leak.

## Go / no-go

**(a) Media for trusted roles in production: conditional go.**

- The upload gate, serving headers, private-file checks, storage keys, signing and image limits hold by reading.
- **Fix A2 first** if any role has "update any content" without media rights, or any third-party plugin has `entity:write` on a type with file or image fields. Until then, treat that grant as "may publish any private file".
- Fix A3 with A2, under the same invariant: references come from the store, never from load replies.
- Set quotas, and add a body-read deadline (A9).
- Fix A6 if revisions are relied on for media.
- Media stays closed to self-registered accounts (traced).

**(b) Paths, redirects and menus: conditional go.**

- There is no open redirect, no shadowing of real routes, and no anonymous disclosure.
- **Before production traffic:** fix A11 (cache the sitemap; the layout's cost).
- **Before delegating `redirects.administer` or `redirects.external`:** fix A12 and A14.
- **Before untrusted authors may set aliases:** fix A13 and A15.
- **Before installing third-party `page.props` plugins:** fix A17.

**(c) Open sign-up: no-go until A1 is fixed.**

- One self-registered account can keep password hashing saturated, so every other login, step-up and token redemption answers "busy". It costs about 5–10 requests in flight from one IP. This also undoes the point of Z4.
- On confidentiality and integrity, sign-up remains go:
  - Z2 is largely fixed;
  - Z8 is fixed;
  - media stays closed to self-registered accounts.
- With content creation open to sign-ups, A13 and A15 also apply.

## Status

| ID | Title | Severity | Status |
|---|---|---|---|
| A1 | Successful login/step-up uncounted: one account saturates hashing | Medium | open — traced |
| A2 | Attach check uses entity owner, not writer: private files published | Medium-Low | open — traced |
| A3 | Load-hook file ids described and signed in page props | Low | open — traced |
| A4 | Load hook may author formatted text in any offered format | Low | open — traced |
| A5 | Removing an escaping Markdown filter is not widening | Low | open — traced |
| A6 | File usage ignores older revisions; files collected, reverts break | Low | open — traced |
| A7 | Refused/slow derivatives retried per request; single slot | Low | open — suspected |
| A8 | `file.scan` open to plugins without a grant | Low | open — traced |
| A9 | No body-read deadline on upload slots | Low | open — traced |
| A10 | Private-file access check amplifies loads | Low | open — traced |
| A11 | Sitemap and layout uncached database amplifiers | Low-Medium | open — traced |
| A12 | Redirect loop/chain check bypassed by encoded spelling and mid-chain insert | Low | open — traced |
| A13 | Alias squatting over automatic redirects; suffix oracle | Low | open — traced |
| A14 | `/.well-known` not reserved | Low | open — suspected |
| A15 | Aliases with characters the resolver refuses | Low | open — traced (confirm by test) |
| A16 | Config import stores menus/paths unnormalised | Low | open — traced |
| A17 | Shared-prop ownership unenforced; guard covers `menu` only | Low | open — traced |
| A18–A24 | See Info | Info | open |

Ninth-review items:

- **Fixed (by reading):** Z3, Z6, Z8.
- **Largely fixed:** Z2 (same-group residual), Z7 (no per-page cap).
- **Fixed as reported, but the invariant is not met:** Z4 (A1).
- **Fixed for raw markup, with a typed residual:** Z1 (A4, A3).
- **Partly fixed:** Z5 (A5).
- **Z11:** display part fixed; caching part documented.

## To run when the machine allows

Use a separate target directory, `CARGO_TARGET_DIR=target/agents/review10`, and run each database-backed test on every backend.

```
cargo test -p corlith-entity
cargo test -p corlith-kernel --test ninth_review --test media
cargo test -p corlith-admin --test ninth_review --test media --test paths --test pages
cargo test -p corlith-auth --test ninth_review
cargo test -p corlith-mail --test ninth_review
cargo test -p corlith-text
cargo test -p corlith-paths
npm --prefix frontend test
cargo xtask e2e     # includes frontend/e2e/media.spec.ts and paths.spec.ts
```

**Mutation checks.** Revert each guard alone and confirm its test fails:

- `typed_load_fields` → return `returned` unchanged;
- restore the `isSafeHtml(value)` branch in `SingleValue`;
- remove the `group` fallback in `delivery.rs`;
- remove `note_failed_probations` from `rebuild_with`;
- remove `forget` in `claim_and_hash`;
- make `same_or_fewer_steps` return `true`;
- remove the `on_lock_declare` registration;
- make `Memory::get` return `None`;
- remove the `active` branch in `SelfServiceAudit::count`.

**Exploit tests to write first:** the A1, A2, A3, A12 and A15 sketches above, then A5 and A17.
