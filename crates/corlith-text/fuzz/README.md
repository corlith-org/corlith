# Fuzzing the text crate

[`cargo-fuzz`](https://github.com/rust-fuzz/cargo-fuzz) targets for the sanitiser and the
built-in text formats. Each target checks an invariant, not only "does not crash":

| Target     | Input                    | Invariant                                                                                                       |
|------------|--------------------------|-----------------------------------------------------------------------------------------------------------------|
| `render`   | text in any built-in format | never panics; failures are input errors; output is a fixed point of its format, has no script, foreign or embedding element, no event handler and no script URL; summary, plain text and headings can be read |
| `sanitise` | markup for each built-in policy | never panics; failures are input errors; sanitising is idempotent; output stays within the output budget |

The tests (`cargo test -p corlith-text`) check stronger properties on every run: the XSS
corpus and the property tests parse each output with an independent tree and check every
element, attribute and URL against the policy (`tests/common/mod.rs`). The fuzzers explore
raw bytes for longer.

## Running

libFuzzer runs on Linux and macOS only (not on Windows). By hand:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz --locked
cd crates/corlith-text/fuzz
cargo +nightly fuzz run render -- -max_total_time=300 -max_len=65536
cargo +nightly fuzz run sanitise -- -max_total_time=300 -max_len=65536
```

Crashes are written to `artifacts/<target>/`; reproduce one with
`cargo +nightly fuzz run <target> artifacts/<target>/<file>`, then add the case to the
corpus in `tests/xss_corpus.rs` (or as a unit test) before fixing it. `corpus/` is not
committed.

On any platform with a stable toolchain, `cargo check --bins` in this directory (with
`CARGO_TARGET_DIR` set to the repository's `target/`) checks that the targets still compile
against the crate. `cargo xtask fuzz` and the CI fuzz workflow do not run these targets yet
(see the roadmap's open items).
