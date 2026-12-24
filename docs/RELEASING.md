# Releasing Corlith

For the owner of the repository. A release is a tag `vX.Y.Z` on a commit of `main`. The workflow
`.github/workflows/release.yml` builds it, waits for your approval and publishes:

| What | Where |
|---|---|
| Archives for Linux x86-64 and arm64, macOS arm64 and x86-64, Windows x86-64 | the GitHub release |
| A CycloneDX bill of materials beside each | the GitHub release |
| `SHA256SUMS`, and its cosign signature `SHA256SUMS.sigstore.json` | the GitHub release |
| The image for amd64 and arm64, tagged `X.Y.Z` (and `latest` for the highest version) | `ghcr.io/corlith-org/corlith` |
| Build provenance of every file and of the image; an attestation of each bill | GitHub's attestations |

No signing key is stored anywhere. cosign and GitHub sign with a certificate that lives a few
minutes and names the workflow and the tag; both record it in the public Sigstore log. So what is
published names `corlith-org/corlith` for good.

## Set up once, before the first release

None of this can be done from the sources. Do all of it before you push the first tag.

1. **The environment `release`** (Settings, Environments, New environment).
   - *Required reviewers*: yourself. Without this nobody is asked: GitHub creates a missing
     environment by itself, with no rules.
   - Leave *Prevent self-review* off while you are the only reviewer, or nobody can approve.
   - Turn off *Allow administrators to bypass configured protection rules*.
   - *Deployment branches and tags*: selected, with one rule of type **tag**, `v*`.
   - Last, when the rules above are there: *Environment variables*, add `RELEASE_ENVIRONMENT` with
     the value `protected`. Without it `publish` stops before it does anything, so an environment
     GitHub made by itself releases nothing. Set it only here, never for the whole repository or
     the organisation.
2. **A ruleset for tags** (Settings, Rules, Rulesets, New tag ruleset): target `v*`, restrict
   creations, updates and deletions, and let only yourself bypass it. **This is the control that
   everything else rests on.** The approval, the rights and the check of the environment stand in the
   workflow file of the commit that is tagged: whoever may push a `v…` tag can tag a commit whose
   workflow asks for none of them, and what it signs carries the name of this workflow and that tag.
3. **A ruleset for `main`** that blocks force pushes and deletion, if there is none.
4. **Actions** (Settings, Actions, General): workflow permissions "Read repository contents";
   require approval for workflows of outside contributors.
5. **Immutable releases** (Settings, General, Releases): turn on. A published release's files and
   tag then cannot be changed, and GitHub attests the release.
6. **Private vulnerability reporting** (Settings, Security), which [SECURITY.md](../SECURITY.md)
   relies on.
7. **Your account**: two-step sign-in with a security key. Whoever holds it can release. So can
   whoever holds an access token of it that may write to this repository: it can push the tag and
   approve the environment, without a second step. Make none, or one that expires soon.

After the first release, once: open the package `corlith` of the organisation (Packages), set its
visibility to **public** and check that it is linked to the repository. Until then
`docker pull` without signing in fails.

## Decide before the first release

- **The release keys.** `crates/corlith-core/src/official.rs` holds the public keys every release
  carries: the catalogue's working key, its reserve and the publisher's. `cargo xtask release-keys`
  fails while one is missing, and a release is not built without them. They are filled in; confirm
  that you hold each private half, that the reserve is kept offline, away from the others, and that
  none of them was made on a shared machine. A key in a release is trusted by every site that runs
  it. [Running a catalogue](guide/running-a-catalogue.md) says how to make and change them.
- **The catalogue's address** in the same file (`CATALOGUE_ADDRESS`): the site asks it. Publish a
  list there, or accept that the catalogue page stays empty.
- **The version.** The workspace says `0.1.0`. A version with a hyphen (`0.1.0-rc.1`) is published
  as a pre-release and does not move `latest`: a good first run of the whole path.
- **The warning in the README** ("Do not run a real site on it yet"), and the open items of the
  [roadmap](ROADMAP.md), among them the security reviews still waiting.
- **Signing by Apple and Microsoft.** The programs carry no code signature of theirs, so macOS
  refuses a downloaded one until its mark is removed, and Windows may warn (the
  [installing guide](guide/installing.md) says so). Removing that needs an Apple Developer account
  (notarisation) and a Windows code-signing service, both paid and in your name.

## Every release

1. On your machine, on an up-to-date `main`, with a clean tree:
   - Set `version` under `[workspace.package]` in `Cargo.toml`, run `cargo check --workspace`, so
     that `Cargo.lock` follows, and set the version of `frontend/package.json` if you keep the two
     in step.
   - In `CHANGELOG.md`, turn what stands under `## [Unreleased]` into `## [X.Y.Z] - YYYY-MM-DD`,
     and leave an empty `## [Unreleased]` above it. Write what an operator must know before
     upgrading.
   - `cargo xtask release-check X.Y.Z` and `cargo xtask release-keys`.
   - `cargo xtask dist` builds the archive of your own system, in `target/dist/`, as the workflow
     will (it needs Node and takes 20 to 30 minutes).
     `bash .github/try-release.sh target/dist windows-x86_64` (your system) starts it in an empty
     folder.
2. Commit with a sign-off, push to `main`.
3. **Run the whole of CI** on that commit (Actions, CI, Run workflow) and wait for it to pass: a
   push runs only the quick jobs, and the release workflow runs no tests.
4. Optional, except before the first real release: Actions, Release, **Run workflow**. It builds
   all five archives and both images and publishes nothing. The files are on the run's page.
   Before the first real release, do this once and then publish one pre-release. In its `publish` job
   read the logs of "An image of this version is the one built here" and "A draft of the release": what
   the registry and GitHub answer to them has never been seen (it may stop there, and that is the safe
   side).
5. Tag and push:

   ```sh
   git tag -s vX.Y.Z -m "Corlith X.Y.Z"     # -a instead of -s without a signing key of Git's
   git push origin vX.Y.Z
   ```

6. The run stops at **publish**, waiting for you. Before approving, look: is it your tag, on the
   commit you meant; did `check`, `build` and `image` pass? You may download an archive from the
   run and try it. Then approve (Review deployments).
7. Afterwards, check as a user would: download one file and follow
   [Check the download](guide/installing.md#check-the-download), pull the image, and on a second
   computer run `corlith --version`.

The workflow refuses a tag that is not on `main`, or whose version the workspace or the changelog
does not name. If it refuses, delete the tag (`git push origin :vX.Y.Z`, `git tag -d vX.Y.Z`; the
ruleset lets you), correct, and tag again.

**That is allowed only until `publish` has begun.** From then on the version is spent, whatever became
of it: signatures of its files may be in the public log, and its image pushed. Another build under the
same tag would verify as well as the first. To correct something, release the next version.

`publish` makes a draft of the release first, then signs, pushes the image and attests, and publishes
the draft last. If it fails half way, use "Re-run failed jobs": it uses what was built, puts a new
draft in the place of the old one, and pushing the image again is harmless. "Re-run all jobs" builds
anew, which gives other files, and is refused.

Before it signs or pushes anything, `publish` looks whether the version is spent, and stops if so:

| It finds | It does |
|---|---|
| A draft of the tag with the same `SHA256SUMS` | Replaces it, with its notes, also if you edited them |
| A draft with another `SHA256SUMS`, or an image of the version that is not the one built | Stops: "is spent". Release the next version |
| A draft without `SHA256SUMS`: one made by hand, or one whose upload broke off | Stops. Nothing was signed for it by this workflow. Look at it, delete it if nothing in it is needed, and re-run |
| More than one release of the tag | Stops. Keep the one whose `SHA256SUMS` belongs to the image or the signatures, if there are any |
| A published release | Stops |
| No answer from GitHub or the registry | Stops. Re-run later |

So **do not delete the draft of a run that failed**, unless the table says so: until the image is pushed
it is all that says that the version is spent. If the run cannot be made to end, leave the tag and the
draft, and move `latest` of the image back if it had been moved ([below](#take-a-bad-release-back)).

## Take a bad release back

What was downloaded cannot be recalled, and the signatures stay in the public log: they say who
built a file, not that it is good. So say clearly what is wrong, and publish a better one.

1. **Release a fixed version** (`X.Y.Z+1`) by the steps above. A version number is never used
   twice.
2. **Warn**: edit the bad release's title and notes (allowed also for an immutable release): what is
   wrong, who is affected, what to do. Mark it as a pre-release, so that it is no longer "Latest".
3. **Move `latest`** of the image if the fix will take a while:

   ```sh
   docker buildx imagetools create --tag ghcr.io/corlith-org/corlith:latest ghcr.io/corlith-org/corlith:GOOD
   ```

4. **Remove the files** only if keeping them is worse than the broken links (a leaked secret,
   malicious code): delete the release (`gh release delete vX.Y.Z`; keep the tag) and the image
   versions (Packages, Manage versions). With immutable releases on, its tag cannot be used again.
5. **For a security fault**, open a security advisory on the repository, naming the versions, and
   request a CVE there.
6. **If someone else published it** (the account or the repository was taken over): revoke sessions
   and tokens, delete the release, the image and the tag, delete the attestations (Actions,
   Attestations), and announce which versions and digests are not yours. If a catalogue or
   publisher key may be affected, follow
   [Changing the working key](guide/running-a-catalogue.md#changing-the-working-key).

There is no downgrade for a site: after a bad upgrade the way back is the backup made before it, with
the version that made it.

## How the workflow is held in

`cargo test -p xtask` fails if the workflow loses one of these: actions pinned to commits; started
by a version tag or by hand only, never by a pull request; no cache from another run; only
`publish` may write, it needs the environment `release` and a tag, and it runs nothing from the
sources; it makes a draft first and publishes it last; a version that is spent stops it (both steps are
run there, with a `gh` and a `docker` that only pretend); builds from the lock files, with the release
keys required. They hold the workflow of this commit in, not one somebody else tags: that is for the
ruleset of the tags.

Pinned by hand, to be moved now and then: the compiler (`RUST_TOOLCHAIN` in the workflow, with the
image of the `Dockerfile`), the AlmaLinux image the Linux programs are built in (it sets the oldest
glibc they run on: 2.34), cosign, and cargo-chef in the `Dockerfile`. Dependabot moves the actions
and the Dockerfile's images; it does not move the AlmaLinux image. Not pinned: the packages AlmaLinux
and Debian serve that day, cargo-deny, and the patch level of Node. They are used only in jobs that
may write nothing.

**Not reproducible yet.** Two builds of one commit give different bytes: the compiler writes paths
into the program, and the system packages (of the image, and of the container the Linux programs are
built in) are whatever Debian and AlmaLinux serve that day. The
provenance says which run built a file; it does not let someone else rebuild it.
