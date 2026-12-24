# Changelog

All notable changes to Corlith are written here. The form is that of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/). Before 1.0.0, a new minor version may change how
things work; read its entry before you upgrade. Releases are made as
[docs/RELEASING.md](docs/RELEASING.md) describes.

## [Unreleased]

There has been no release yet. The first one will hold what follows. Several parts are written
and still await independent security review; [docs/ROADMAP.md](docs/ROADMAP.md) says which.

### Added

- One program, `corlith`, with SQLite built in; PostgreSQL, MySQL and MariaDB are supported too.
- Content types and fields defined in the browser, revisions on every save, translations, and
  configuration that can be exported and imported.
- Users, roles and permissions, two-step sign-in, sign-up and password reset, and an audit log.
- Plugins as signed WebAssembly components in a sandbox, with the capabilities an administrator
  grants them, and a catalogue of published ones.
- Themes as signed packages, with zones for pieces of a page.
- Addresses, redirects and menus, categories, search, a sitemap, caching, background jobs, mail
  and media.
- A web API with scoped tokens, and an assistant that drafts plugins with a model you choose.
- A command line for operators, encrypted backup and restore, deploys and maintenance mode,
  copying between environments, previews to try changes in, and an importer for WordPress export
  files.
- Articles and pages of a new site hold formatted text. A site that exists keeps its fields.
- Downloads for Linux, macOS and Windows and a container image, with checksums, signatures,
  build provenance and a software bill of materials.
