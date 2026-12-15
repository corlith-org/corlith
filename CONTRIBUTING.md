# Contributing to Corlith

Thank you for wanting to help. Corlith is pre-release, so things move quickly; opening an
issue to talk through a change before writing it will usually save you time.

## Licence of contributions

Corlith is licensed under the [Apache License, Version 2.0](LICENSE). By contributing you
agree that your contribution is provided under that same licence. There is no separate
contributor agreement to sign.

## Sign your commits off

Every commit must carry a `Signed-off-by` line. It certifies the
[Developer Certificate of Origin](https://developercertificate.org/): in short, that you
wrote the change or otherwise have the right to submit it under the project's licence.

```sh
git commit -s -m "Describe the change"
```

That adds a line like this, using the name and email from your git settings:

```
Signed-off-by: Your Name <you@example.com>
```

Use your real name. If you forgot, `git commit --amend -s` fixes the last commit.

## Before you open a pull request

- Read the [working agreement](docs/AGENTS.md). It applies to everyone who changes the
  code, people and AI agents alike.
- Run `cargo xtask ci`. It checks formatting and lints and runs every test suite. Changes
  that touch the database should also pass `cargo xtask test-db`.
- Add tests for what you change. A security fix starts with a test that fails without it.
- Leave no `TODO` or `FIXME`. Finish the gap, or record it under "Open items" in
  [docs/ROADMAP.md](docs/ROADMAP.md).
- Keep each commit to one topic, with a message that says what changed and why.

[Running from source](docs/guide/from-source.md) explains how to build and run everything.

## Changes that need extra review

Changes to the kernel's security boundaries (permissions, the authority gate, the plugin
sandbox, signing, sanitising, authentication) are reviewed by a maintainer before they are
merged, however small they look.

## Reporting a vulnerability

Please do not open a public issue. [SECURITY.md](SECURITY.md) explains how to report it
privately.
