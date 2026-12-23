# Plugin supply chain: reproducible builds, SBOMs and publisher keys

A site administrator who installs a plugin trusts three things: that the signed package is
what the publisher built, that it was built from the source the publisher says, and that the
dependencies inside it are the ones listed. This page describes how a package build is made
reproducible, how its dependency manifest (SBOM) is produced and carried in the signed
package, and how a publisher changes signing keys. What the host enforces today is marked
**enforced**; the rest is the procedure publishers follow.

## Reproducible package builds

Goal: anyone with the source can rebuild `plugin.wasm` bit for bit and check its SHA-256
against the signed package (`component_sha256` in the site's plugin state, or
`Package::digests` on the package).

1. **Pin the toolchain.** Commit a `rust-toolchain.toml` naming an exact release
   (`channel = "1.90.0"`, `targets = ["wasm32-wasip2"]`), and commit `Cargo.lock`.
2. **Build locked and offline from vendored sources:** `cargo vendor` once, then
   `cargo build --release --target wasm32-wasip2 --locked --offline`.
3. **Make the output independent of the machine:** in the release profile use
   `codegen-units = 1`, `lto = true`, `debug = false`, `strip = true` (as
   `examples/plugins/Cargo.toml` does), and pass
   `RUSTFLAGS="--remap-path-prefix=$PWD=/build --remap-path-prefix=$HOME/.cargo=/cargo"`
   so no local path ends up in the binary. Set `SOURCE_DATE_EPOCH` to the commit time.
4. **Build in a pinned container** (an image referenced by digest, not by tag), so the
   linker and system tools are the same for everyone.
5. **Package deterministically.** **Enforced:** `Package::to_archive` (and so
   `corlith plugin pack`) writes entries in sorted order with zero timestamps and fixed
   modes, so the same files always give the same archive bytes; the signature covers the
   manifest, the component, every asset and the SBOM by digest, not the archive bytes.
6. **Verify:** rebuild from the tagged source, compare the SHA-256 of `plugin.wasm` with the
   one in the package, and publish the build recipe (toolchain, image digest, command) next
   to the package.

## The SBOM in the package

**Enforced (plugin crate):** a package may carry one software bill of materials,
`sbom.cdx.json`, in CycloneDX JSON (spec 1.4, 1.5 or 1.6):

- It is covered by the package signature. A package with an SBOM is signed with signature
  version 2, whose message also binds the SBOM's SHA-256 (a different domain prefix than
  version 1). Adding, removing or changing the SBOM therefore makes the signature invalid,
  and the package is refused like any other tampered package.
- A package may also carry a signed publication time (`Package::sign_published`):
  signature version 3, another domain prefix (`corlith-plugin-signature-v3`), whose message
  binds the manifest, component and asset digests, a marker byte and the SBOM digest when
  there is one, and the publication time (Unix seconds, 8 bytes big-endian). Sites with a
  minimum release age measure it from this time (see "Upgrades and review" in
  [authoring.md](authoring.md)). Versions 1 and 2 stay valid.
- A package may carry a registry release attestation, `plugin.attestation`
  (`ReleaseAttestation`), self-authenticating and not covered by the package signature:
  `{plugin, version, contents_sha256, urgent, issued_at, registry_key, signature}`, signed
  with ed25519 by the registry over `corlith-plugin-release-attestation-v1\0`, the id,
  version, contents digest (`Package::contents_digest`) and `urgent` as `0`/`1`, each
  followed by `\0`, then `issued_at` as 8 bytes big-endian. It only counts when signed by a
  key the site lists in `ReleaseAgePolicy::registry_keys` and when it names exactly this
  package.
- It is validated when the package is read: at most 2 MiB and 10,000 components;
  `bomFormat` must be `CycloneDX`; every component needs a plain-text `name` (no control or
  bidirectional-override characters, at most 512 bytes); `purl`, if present, must be a
  package URL (`pkg:`); `licenses` hold at most 16 entries. If the document names the
  component it describes (`metadata.component`), its `name` and `version` must be this
  package's `id` and `version`. Unknown CycloneDX keys are ignored.
- It is surfaced as metadata: `Package::sbom()` returns the validated summary (spec
  version, and per component name, version, purl and licences); after install,
  `PluginManager::sbom(id)` returns it, read from disk and checked against the package
  digest recorded at install, so a file changed on disk is never shown.

Producing it (publisher side):

```sh
cargo install cargo-cyclonedx --locked
cargo cyclonedx --format json --target wasm32-wasip2 --spec-version 1.5
# then set metadata.component.name / version to the plugin's id and version
cp my_plugin.cdx.json package-dir/sbom.cdx.json
```

Attach it with `Package::set_sbom(Some(bytes))` before `Package::sign`, or place
`sbom.cdx.json` beside `plugin.toml` in the directory given to `corlith_plugin::pack`
(`Package::from_dir` picks it up). Teaching `corlith plugin pack` a `--sbom` option is an
open item (the CLI is outside the plugin crate).

What the host does **not** do: it does not check the SBOM against the component (it cannot
see which crates a wasm binary was built from); the SBOM is the publisher's signed
statement, and reproducible builds are how anyone checks it.

## The catalogue a site browses

Plugins can be found through a signed list ([Browse plugins](../design/browse-plugins.md)). It adds checks
and replaces none. **Enforced:** the list is signed by a key of its own, never a publisher's; the size and
SHA-256 of a file must be the listed ones before the package is opened; its id, version, publisher and
capabilities must be what the list says; and then the package goes through every check on this page as an
uploaded one does. A list older than one the site has seen is refused.

Corlith comes with the publisher key of its own plugins (`crates/corlith-core/src/official.rs`), which counts
as if it stood in `plugins.trusted_keys`; `plugins.trust_official_publisher = false` leaves it out.

## Publisher keys and rotation

**Enforced:** the key that signed the first install of a plugin id is pinned for that id in
an append-only ledger in the plugin state (`PluginState::publishers`), which survives
upgrades, rollbacks and uninstalls. A package signed by any other key — even one the site
trusts — is staged for review beside the running version, which keeps running: it inherits
nothing (no status, no grant), the listing and review show `publisher_change` with the
pinned and new public keys, and it never displaces or blocks the pinned publisher's own
releases. Rolling back or activating a retained version signed by another key, and
reinstalling an uninstalled id under another key, need review the same way. Only an
administrator's approval moves the pin to another key without a rotation statement. So one
trusted publisher can never stop, take over or version-squat another publisher's plugin,
its grants, its role permissions or its data. Trusted keys can also be limited to an id
and the ids continuing it after an underscore (`<hex>@<prefix>` in
`plugins.trusted_keys`; an empty or malformed prefix is refused).

**Ledger storage.** A state store may keep the ledger apart from the state, append-only
(`PluginStateStore::ledger` and `append_ledger`; `JsonFileStateStore` writes
`<state>.ledger`). Its contract: a separate table or file, rows only ever inserted, never
updated or deleted by any code path; the manager replays it at open and it wins over the
state's copy. Deleting the state then resets no pin, and an empty ledger while plugin
files or plugin records exist is treated as tampering: nothing the state says about
publishers is trusted, every plugin found needs review, and those meant to run are held
(their restriction hooks deny). The kernel keeps the ledger in its own `plugin_ledger`
table: the store only ever inserts (in `seq` order) and reads it, and the database refuses
updates and deletes (triggers on every backend; on Postgres `TRUNCATE` too; MySQL and
MariaDB do not fire triggers on `TRUNCATE`, and an account that may drop triggers can still
remove them). The tripwire test `plugin_ledger::only_inserts_reach_the_ledger` fails when
any other statement names the table. Creating triggers on MySQL with binary logging on may
need `log_bin_trust_function_creators` or extra privileges for the migrating account.

**Adopting a key.** A ledger written before `plugins.ledger_key` was set is adopted once,
through the gate: automatically when it is exactly the head last exported, otherwise by the
operator's decision on every entry beyond it (`corlith plugin ledger-adopt`). While that
decision waits, the manager trusts nothing in the ledger and holds every plugin, appends
nothing to it (an entry authenticated under the key would make the adoption impossible), records
no suspension, and the head is not exported (it would anchor the entries beyond it); changes
that would record publisher facts are refused. Whatever a manager appends when it opens
(revocations the ledger lacks, a ledger seeded for state from before ledgers) is appended under
the gate's lock, like every other append, so the ledger stays one chain when several servers
start at once.

**Revocation.** Removing a key from `trusted_keys` stops what it signed at the next start
(boot, enable, approve, activate): such plugins are held, their restriction hooks deny,
and their staged candidates cannot be approved. `PluginManager::revoke_key` is the
permanent, explicit form: the key is recorded in the ledger, everything it signed stops at
once, and nothing it signed installs, starts, is approved or activated again, whatever
`trusted_keys` says. Administrators revoke a key on the plugins page (with their password)
or with `corlith plugin revoke-key <hex> --reason …`; both go through the authority gate
(`corlith_kernel::governance::revoke_publisher_key`, administrators and the operator only)
and are recorded in the audit log as `plugin.key_revoked`. `corlith plugin keys` and the
plugins page list the trusted and revoked keys.

**Recovery.** A plugin held after its key was revoked can be run again from an earlier
installed version by an itemised decision (`corlith plugin recover`, or "Recover an earlier
version" on the plugins page for administrators with their password): the version, its
recorded contents digest and exactly the restrictions running it removes. It goes through the
authority gate and is audited as `plugin.recover` with the manager's `RecoveryRecord`.

**Soak period and probation.** `plugins.release_age` (24 hours by default) stages an upgrade
that would activate on its own until it is old enough, measured from the publication time the
package's signature (version 3) covers; a version that traps repeatedly shortly after it
activates is rolled back and staged for review. The server's background watch performs both
(`governance::plugins::maintain`) and audits them as `plugin.promote_soaked` and
`plugin.probation_failed`. See "Soak period for upgrades" in `authoring.md`.

A publisher who must change keys (lost laptop, new organisation key) ships a **rotation
statement** in the next package, `plugin.rotation`:

```json
{ "plugin": "<id>", "previous_key": "<old hex key>", "next_key": "<new hex key>",
  "signature": "<ed25519 signature by the old key>" }
```

It is made with `RotationStatement::sign(&old_signing_key, &id, &new_public_key)` and signs a
domain-separated message binding the plugin id and both keys, so it hands over exactly one
plugin to exactly one key, and only the holder of the pinned key can make it. The package
itself is signed with the new key as usual (the statement is self-authenticating and not
covered by the package signature; removing it only makes the upgrade need review). When the
statement is valid for the pinned key, the upgrade is treated like one from the same
publisher; the new key is pinned from then on. If the old key is lost, there is no rotation:
the administrator reviews the new publisher deliberately.
