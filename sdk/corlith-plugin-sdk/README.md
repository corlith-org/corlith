# corlith-plugin-sdk

Write Corlith plugins in Rust. A plugin is a WebAssembly component built for
`wasm32-wasip2`; this crate generates the bindings for the plugin interface
(`wit/plugin.wit`, `corlith:plugin@0.2.0`, shipped inside the crate) and wraps them in
ordinary Rust: implement `Plugin`, call `register_plugin!`, and declare everything the
plugin does in its `plugin.toml` (`api_version = "0.2"`).

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
corlith-plugin-sdk = "0.2"
```

```sh
rustup target add wasm32-wasip2
cargo build --release --target wasm32-wasip2
```

Every host function is gated by a capability the site administrator grants; without it a
call returns an error with code `capability_denied`. The interface stability promise
(what counts as a breaking change, how long the previous interface version keeps working)
is in the Corlith repository at `docs/plugins/interface-stability.md`.

Licensed under MIT or Apache-2.0, at your option.
