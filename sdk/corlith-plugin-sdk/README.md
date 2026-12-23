# corlith-plugin-sdk

Write Corlith plugins in Rust. A plugin is a WebAssembly component built for
`wasm32-wasip2`; this crate generates the bindings for the plugin interface
(`wit/plugin.wit`, `corlith:plugin@0.3.0`, shipped inside the crate) and wraps them in
ordinary Rust: implement `Plugin`, call `register_plugin!`, and declare everything the
plugin does in its `plugin.toml` (`api_version = "0.3"`).

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
corlith-plugin-sdk = "0.3"
```

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

The plugin's logic can be tested without WebAssembly: built for any other target, the SDK's
functions talk to an in-memory host (`corlith_plugin_sdk::mock`), so plain `cargo test` runs
them and coverage tools measure them. Add `rlib` to `crate-type` for tests outside `src/`.

Host functions are gated by capabilities the site administrator grants (a few, such as the
site's name and address, need none); without one a call returns an error with code `capability_denied`. The interface stability promise
(what counts as a breaking change, how long the previous interface version keeps working)
is in the Corlith repository at `docs/plugins/interface-stability.md`.

Licensed under the Apache License, Version 2.0.
