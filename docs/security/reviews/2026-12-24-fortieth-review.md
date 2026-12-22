# Fortieth security review — 2026-12-24

**Nothing was executed.** No cargo, test, build or migration command was run, no branch or commit was checked out, and no file but this one was written. Everything below comes from reading `foundation` at `85839f9` with `git show`, `git log`, `grep` and file reads. The reviewer wrote none of this code.

**Scope.** A narrow check of three fixes and one clock change:

- `591de4d` (AF1, AF2): `crates/corlith-kernel/src/governance/audit.rs` — `Content::fits`, `hash_as`, the third form, `verify_on`, `testing::restate_newest`.
- `ac86bb8` (AF3): `Invoker::person_present` in `crates/corlith-kernel/src/tools/mod.rs`.
- `c79d70d`: the request budgets read `AppContext::clock.monotonic()` (`corlith-api/src/limits.rs`, `kernel/src/{search,cards,text,api/mod,editorial/working,governance/mod,app}.rs`).

The commit messages, the status table of the thirty-ninth review and code comments were treated as claims. Paths are relative to `crates/` unless they start with `docs/`. Not read: the test files of the three commits beyond the two test diffs quoted below, and every caller of the changed functions outside the files named.

---

## Summary

- **AF1: closed.** A stored first- or second-form name is held to the record's columns (`audit.rs:289`–`:291`, `:830`); every record is written in the third form (`:426`), which hashes the token and the front whatever they hold. No column a reader depends on is outside the hash in any form a record is allowed to be in.
- **AF2: closed as reported.** An unknown form is a break at that record, the records after it are still linked against stored hashes, the report always fails. The evidence for "a newer version" is forgeable by the same attacker (AG2).
- **AF3: closed.** An exhaustive match with no wildcard; a token request that also sends a session cookie is a token request.
- **Clock: no limit is weakened.** The settable clock is not reachable in a release build; every failure mode found is fail-closed.
- **Downgrade of new records:** no monotonic rule exists (AG1). Nothing is gained by it today; it is latent.

**Counts:** 0 High, 0 Medium, 2 Low (AG1, AG2), 3 Info (AG3–AG5).

---

## What was checked and found as claimed

### Columns by form

The table has eighteen columns (`COLUMNS`, `audit.rs:214`). `hash_as` (`:296`–`:324`) serialises a JSON array: the form's name, then the fields in a fixed order.

| Column | First form | Second form | Third form |
|---|---|---|---|
| `seq`, `id`, `at`, `source`, `actor_kind`, `actor_id`, `actor_name`, `action`, `target_kind`, `target`, `summary`, `ip`, `session`, `prev_hash` | hashed | hashed | hashed |
| `token`, `front` | not hashed; `fits` requires both to be NULL | hashed; `fits` requires at least one to be set | hashed, whatever they hold |
| `form` | the name is element 0 of the array | element 0 | element 0 |
| `hash` | the result | the result | the result |

No stored column is outside the hash in the third form. In the first form `token` and `front` are outside the hash but pinned to NULL by `fits`, which is checked together with the hash (`:830`). A record with no stored form is hashed in the form its columns derive (`:800`), so adding a token to it changes the form and the hash.

### Encoding and separation

The hash input is `serde_json` text of an array: strings are quoted and escaped, an absent value is `null` and an empty string is `""`, so no two different field sequences produce the same text. The first form has fifteen elements, the other two seventeen, and the second and third differ in element 0. Two records cannot share an input across forms or within one. `ip`, `session`, `actor_name` and `target` are truncated before they are hashed and stored, so the stored value is the hashed one.

### What the chain protects against

The chain has no key. Whoever can write the table and recompute every later hash is detected only by comparing the head with one kept outside the database. The module documentation says exactly this (`audit.rs:13`–`:15`) and `corlith audit verify` prints the head for that purpose. The claim is honest. Removing records from the tail is likewise visible only against the outside head.

### The unknown form

`verify_on` (`:799`–`:825`): an unknown form with no stored hash is "changed"; with one, the record is counted as unvouched, the next record must name its stored hash, and sequence gaps are still reported. A record in a known form after it sets `followed`, and then no newer version is named. Every exit from the unknown branch sets `intact: false`. The command line turns any problem into an error that begins "the audit log was tampered with" (`corlith-cli/src/audit.rs:12`–`:15`), so the exit status fails in every case.

### The test hook

`audit::testing` is under `#[cfg(feature = "testing")]` (`audit.rs:918`). The kernel's `testing` feature is enabled only from `[dev-dependencies]` (admin, cli, the kernel itself); the workspace uses resolver 3, so `cargo build --release -p corlith-cli` does not unify it in. A build that includes test targets does. That is the open item AE9 (`cargo xtask release-features` is not a CI step yet), unchanged by these commits.

### AF3

`person_present` (`kernel/src/tools/mod.rs`, the `impl corlith_tools::Invoker` block, about `:151`–`:163`): the operator, or `Bearer::Session` with a signed-in principal whose id is the actor's; `Unstated`, `Token` and `Unattended` are listed and false. No wildcard arm, so a new variant does not compile until it is classed.

How the session is established: `authenticate` (`kernel/src/api/auth.rs:98`–`:186`) reads the `Authorization` header first and returns `Bearer::Token` with `session: None`; the cookie is never consulted in that branch. Without the header the bearer is `Session` only when the request carries a session object, the principal is resolved from that same session (`principal.rs:158`), and a state-changing request must pass the CSRF check. A session object with no one signed in gives an anonymous principal, which `person_present` refuses. `Invoker::caller` is `pub(crate)` and `Invoker::of` is `testing` only.

### The clock

- **Release builds.** `AppBuilder::clock` is `#[cfg(feature = "testing")]` (`kernel/src/app.rs:415`); without it the builder's clock is always `SystemClock` (`:868`–`:871`). `ManualClock` is exported by `corlith-cache` unconditionally, but nothing outside the gated setter can hand it to the builder.
- **Starting value.** `SystemClock::monotonic` is the time elapsed since a process-wide `Instant` taken at first use (`corlith-cache/src/clock.rs:36`–`:39`): it starts near zero and cannot go back. Buckets are per process and in memory, so a restart starts every bucket full, as before the change.
- **A clock that stands still.** `saturating_sub` gives no refill: a bucket empties after its burst and stays empty. That refuses requests; it does not admit them. No path leaves a bucket permanently full: a new key starts full (as before), and refill is capped at capacity.
- **One clock.** The gate, the text service, the API middleware, search, cards and the editorial budgets all read the one `Arc` built in `app.rs`.
- **Sign-in and two-step.** `c79d70d` changes no file of `corlith-auth`. The roadmap line it adds records that those throttles still read the system clock.
- **The changed test.** `sixteenth_review.rs` now asserts the exact count at which the anonymous share refuses, which is stricter than "refused at some point".

---

## Findings

### AG1 (Low, latent; confirmed by reading). Older forms are accepted after the chain's first third-form record

`verify_on` decides each record's form on its own: the stored name must be known and must fit the record's columns (`audit.rs:799`–`:802`, `:830`). Nothing remembers that a third-form record was already seen. A record at a later position stored in the first form (no token, no front) or the second (either set) verifies.

What this allows today: nothing an attacker could not already do. Restating a third-form record in an older form changes its hash, so it breaks the next link unless every later record is rewritten too, and someone who can do that can rewrite the records in the third form just as well. `fits` keeps the token and the front covered in whichever form is named.

Why it is still a finding. The fix's stated invariant is "no column's coverage depends on another column or on the stored form". The verifier enforces it per record, not for the chain. Two cases follow:

- A binary from before this commit run against the database (a rollback, a second instance not yet upgraded) appends first- and second-form records after third-form ones, and verification reports the chain intact with no sign that two versions wrote it.
- The next form. When a fourth form adds a column, a record written in it can be restated in the third form with that column outside the hash, in the tail or by anyone rewriting from that point; the per-record `fits` rule has no clause for it unless someone remembers to add one. A monotonic rule closes that for every later form at once.

Fix at the invariant: forms never go back along the chain. Keep the highest form seen (order `FORMS` by age); a record in an older form than one before it is a break ("record N is in an older form than record M before it"). Records with no stored form count as the form they derive. Test: after a third-form record, append a correctly hashed first-form and second-form record with `restate_newest` and expect the break at each.

### AG2 (Low; confirmed by reading). The evidence for "a newer version" is written by the same hand as the record

`verify_on` names a newer version when the unknown-form records are the chain's last and `migration_steps` holds a `system` migration this version does not know (`audit.rs:854`–`:881`). Both facts are rows in the same database.

Scenario. Someone with the database credentials drops the append-only triggers, rewrites every record from position `k` to the end with any content, sets `form = 'corlith-audit-v4'` on each, stores any hashes that link to one another, and inserts one row `('system', '0008_audit_columns', 1)` into `migration_steps`. The report: record `k` "was changed after it was written, or a newer version of Corlith wrote it; this database has applied migrations this version does not know (0008_audit_columns) and the records are the chain's last, as a newer version leaves them: verify the chain with that version". The whole rewritten tail is presented as an upgrade artefact, and the instruction sends the operator to look for a version that does not exist.

What still holds: `intact` is false, the command exits with an error whose first words are "the audit log was tampered with", the count of unvouched records is given, and the head reported is the last verified record's. The alarm fires. Only the wording after it steers.

The evidence is also not necessary: the third form was added without a migration (`system::SCHEMA` ends at `0007_audit_form`), so an honest newer version that adds a form the same way would be reported with "no newer version is known to have written to it". The check is neither sufficient nor necessary; it is a hint.

Fix at the invariant: the report must not conclude from data the attacker controls. Say what was found without advising on its strength: "…and the ledger lists migrations this version does not know (names); the ledger is not protected against the same change, so this is consistent with a newer version and does not show one". Tell the operator the test that cannot be forged from inside the database: compare the last verified head with the one noted outside, and check which versions were deployed. Whether a forged ledger row also stops or alters start-up was not determined.

### AG3 (Info, latent; confirmed by reading). `Bearer::Session` is stated, not proven

`Origin` has public fields and `Actor::from_origin` is public (`kernel/src/governance/mod.rs:1243`–`:1257`, `:1444`). The unit test for AF3 builds a session actor as `Actor::unattended(id).from_origin(Origin { bearer: Bearer::Session, .. })`, with no session anywhere. `person_present` then trusts the label.

Nothing reaches it today, because only `Invoker::caller` builds a non-operator invoker outside tests and it takes its origin from `authenticate`. The next front (a job, the assistant, a plugin host call) that builds an invoker from an actor of its own making can label it a session. `stepped_up` already has the pattern that prevents this: it is set only through `with_step_up(proof)`.

Fix at the invariant: the session bearer is set only by a constructor that takes the session (or a proof type made where the session is read), and `bearer` is not a public field.

### AG4 (Info). The settable clock's absence from a release build rests on how the release is built

`AppBuilder::clock` and `audit::testing` are compiled out only when the kernel's `testing` feature is off, which depends on the release being built for the binary alone, without test targets. This is the open item AE9 and is not new. It now carries more weight: with the feature on, the request budgets, like the cache, follow a clock a caller of the builder can hold still. Holding it still empties buckets and does not fill them, so even then no limit is lifted. No change asked for beyond making `cargo xtask release-features` a release gate, as already recorded.

### AG5 (Info). Record accuracy

- `kernel/src/system.rs:170`–`:172`, the comment on `AUDIT_FORM`: "so a version that does not know a form says the record was written by a newer version instead of calling it changed". Since `591de4d` it says the record was changed or written by a newer version, and fails. The comment states the behaviour AF2 removed.
- `audit.rs:947`, the hook's error: "is not a form this version writes". This version writes only the third form; the check is for a form it verifies.

---

## What could not be determined by reading

- Whether the tests of the three commits pass on any database, and whether each recorded mutation fails as the status table says.
- Whether `Timestamp::to_text` and the JSON `summary` read back from each database exactly as hashed at write time (precision, number formatting). Unchanged by these commits.
- Whether `migration_steps` is protected against inserts under the hardened runtime role, and what start-up does with a ledger row it does not know (AG2).
- Whether release artifacts are built by an invocation that leaves the `testing` feature off (AG4, carried).
- How the admin's audit page words an unknown-form report (`corlith-admin/src/audit.rs` was not read beyond its call of `verify_audit_chain`).
- Whether the system's monotonic source advances while a host is suspended; if it does not, budgets refill late, which refuses and never admits.

---

## Verdict

**Go** for adding this tree to the main branch, with AG1 and AG2 carried as recorded open items.

AF1, AF2 and AF3 are closed where they were reported, and the clock change weakens no limit. Neither Low finding gives an attacker something the unkeyed chain did not already allow, and in both the verification still fails. AG1 should be fixed before a fourth form is designed, since that is when it turns from latent to real; AG2 is a change of one sentence and should go with the next audit change. AG5 is two comment corrections.

## Status of the findings after the fix pass

Written, awaiting independent verification (2026-12-25). Mutations as in the thirty-ninth
review's second table: one guard per build, SQLite.

| Finding | Fix | Test | Mutation |
|---|---|---|---|
| AG1 | Forms never go back along the chain: each form has a generation (the first two 0, the third 1); a record in a form of an earlier generation than one before it is a break ("in an older form than record N before it"), whatever its hash. Records with no stored form count as the form they derive; an unknown form vouches for nothing and moves nothing | kernel `thirty_eighth_review.rs`: `ag1_a_record_after_a_third_form_record_in_an_older_form_is_a_break` (failed before: intact) for a first-form, a second-form and two formless records; `ag1_older_forms_before_the_first_third_form_record_still_verify` (the other direction; a testing hook restates a chain as older versions wrote it) | the generation check disabled: failed |
| AG2 | The unknown-form report lists the ledger's unknown migrations and says the ledger is not protected against the same change, so it is consistent with a newer version and does not show one; it always ends by pointing to the last verified head and the head noted outside the database | `af2_an_unknown_form_is_a_break_and_the_records_after_it_are_still_checked`: the assertion that a forged ledger row makes the report say "verify the chain with that version" is replaced by one that it says neither that nor "as a newer version leaves them", and does say the four phrases above | — (wording) |
| AG3 | `Origin`'s `bearer` and `stepped_up` are private to the gate's module; a session's origin is made only from the session itself (`Origin::of_session`, where the request's session is read: the admin's principal, the web API's caller, the two-step sign-in), a token's from the token found (`Origin::of_token`), one with neither by `Origin::unstated`; an unattended origin only by `Actor::unattended`; tests use `Origin::testing` (`testing` feature) | compile-time: code outside the gate's module that states `Bearer::Session` in an origin does not compile; every test that built origins now goes through the constructor | — (a type property) |
| AG4 | Not acted on (no change asked beyond the carried release gate) | — | — |
| AG5 | The `AUDIT_FORM` comment and the testing hook's error corrected | — | — |

Runs after the last change of this pass: `cargo fmt --all --check` and `cargo clippy --workspace
--all-targets --all-features -- -D warnings` clean; the complete suites of corlith-tools,
corlith-entity, corlith-media, corlith-kernel, corlith-admin, corlith-cli and corlith-api on
SQLite, PostgreSQL, MySQL and MariaDB: 1,616 passed, 0 failed, 0 ignored on each. Not run:
Playwright, fuzz targets, workflows, the other crates' suites (not touched).
