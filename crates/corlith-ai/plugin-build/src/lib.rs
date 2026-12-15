//! The build image's snapshot package: it depends on the plugin SDK and on every dependency a
//! draft may declare, so `cargo vendor` in `docker/dev.Dockerfile` captures exactly what a
//! draft can resolve, and building it once pre-compiles those dependencies for every draft.
//! Generated from `corlith_ai::policy` (see `plugin-build/Cargo.toml`).

use corlith_plugin_sdk::prelude::*;

#[derive(Default)]
struct Snapshot;

impl Plugin for Snapshot {}

register_plugin!(Snapshot);
