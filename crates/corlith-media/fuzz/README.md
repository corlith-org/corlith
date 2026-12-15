# Fuzzing the media crate

[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) targets for the code that reads
untrusted uploads. Each target checks an invariant, not only "does not crash":

| Target           | Input                     | Invariant                                                                                                   |
|------------------|---------------------------|-------------------------------------------------------------------------------------------------------------|
| `sniff`          | the first bytes of a file | never panics; "plain text" never contains markup a browser renders; a known type is a supported type         |
| `svg`            | an SVG document           | never panics; an accepted document, re-read by an independent namespace-unaware reader, holds only allow-listed elements, no `on…` attribute, no document type, instruction or CDATA |
| `image_metadata` | image file bytes          | never panics; the structure walks report at least one frame; inspection accepts only dimensions within the limits; normalisation ends within its deadline |

The property tests (`cargo test -p corlith-media`) check related invariants with generated
inputs on every run (`src/image.rs`, `src/key.rs`, `src/signing.rs`, `src/filename.rs`),
and `tests/hostile_images.rs` measures the memory of a hostile-image corpus at the
allocator; the fuzzers explore raw bytes for longer.

## Running

libFuzzer runs on Linux and macOS only (not on Windows). By hand:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked
cd crates/corlith-media/fuzz
cargo +nightly fuzz run svg -- -max_total_time=300 -max_len=65536
cargo +nightly fuzz run image_metadata -- -max_total_time=300 -max_len=262144 -rss_limit_mb=1024
```

`image_metadata` runs the real decoders under a 32 MiB allocation limit; libFuzzer's
`-rss_limit_mb` is an independent memory bound on top of it.

Crashes are written to `artifacts/<target>/`; reproduce one with
`cargo +nightly fuzz run <target> artifacts/<target>/<file>`, then add the case as a test
beside the code (or to the hostile-image corpus) before fixing it. `corpus/` is not
committed.

On any platform with a stable toolchain, `cargo check --bins` in this directory checks that
the targets still compile against the crate. `cargo xtask fuzz` and the CI fuzz workflow
run the plugin crate's targets only so far (see the roadmap's open items).
