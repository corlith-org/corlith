# Fuzzing the import crate

A [`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) target for what reads a file another
site exported. It checks invariants, not only "does not crash":

| Target             | Input                     | Invariant                                                                                      |
|--------------------|---------------------------|------------------------------------------------------------------------------------------------|
| `wordpress_export` | the bytes of an export file | never panics; reads within the limits; the site comes first; every foreign key is short plain text; what is shown holds no control character; every body that reads becomes parts the composition's own check takes, whose links lead to web, mail, telephone or local addresses, and markup with no script, form, embedded thing or handler (`invariants.rs`, which the unit tests assert too) |

## Running

libFuzzer runs on Linux and macOS only (not on Windows). By hand:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked
cd crates/corlith-import/fuzz
cargo +nightly fuzz run wordpress_export -- -max_total_time=300 -max_len=65536
```

`../tests/fixtures/` holds a sample to start from: copy it into `corpus/wordpress_export/`
(not committed). Crashes are written to `artifacts/wordpress_export/`; add the case as a unit
test before fixing it.

On any platform with a stable toolchain, `cargo check --bins` in this directory checks that the
target still compiles. `cargo xtask fuzz` and the CI fuzz workflow run it with every other
crate's.
