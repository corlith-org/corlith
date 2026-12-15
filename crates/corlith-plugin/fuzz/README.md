# Fuzzing the plugin crate

[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) targets for the code that reads
untrusted package input. Each target checks an invariant, not only "does not crash":

| Target      | Input                                  | Invariant                                                                 |
|-------------|----------------------------------------|---------------------------------------------------------------------------|
| `manifest`  | `plugin.toml` bytes                    | never panics; an accepted manifest round-trips through TOML unchanged      |
| `unpack`    | `.tar.gz` package bytes                | never panics; an accepted package writes only regular files, all inside the destination |
| `signature` | byte edits applied to a signed archive | an edited archive that still verifies as trusted has exactly the signed contents |
| `archive`   | `.tar.gz` bytes, read by the shared reader (`corlith_plugin::archive`) under a flat policy, every file then parsed as an SBOM | never panics; anything accepted satisfies every limit and path rule of the policy |

The property tests (`cargo test -p corlith-plugin --all-features`, `tests/properties.rs`
and `src/package.rs`) check the same invariants with structured, generated inputs on every
test run; the fuzzers explore raw bytes for longer.

## Running

`cargo xtask fuzz [target] [--seconds N]` runs every target (or one) for `N` seconds each
(default 60) on Linux and macOS. On Windows it says why it cannot (libFuzzer is not
supported there) and only checks that the targets compile. By hand:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked
cd crates/corlith-plugin/fuzz
cargo +nightly fuzz run unpack -- -max_total_time=300 -max_len=262144
```

Crashes are written to `artifacts/<target>/`; reproduce one with
`cargo +nightly fuzz run <target> artifacts/<target>/<file>`, then add the case as a unit
test beside the code before fixing it. `corpus/` grows as the fuzzer finds new paths; it is
not committed.

On any platform with a stable toolchain, `cargo check --bins` in this directory checks that
the targets still compile against the crate.

## In CI

`.github/workflows/fuzz.yml` runs every target on Linux with a nightly toolchain and
`cargo-fuzz`: one minute per target on every pull request, thirty minutes per target every
night (and as long as asked when started by hand). Each target's corpus is restored from
the cache (by key prefix) before the run and saved under a new key after it, so it keeps
growing; a crash fails the job and its input is uploaded as the `fuzz-artifacts-<target>`
artefact (kept 90 days).
