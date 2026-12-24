# syntax=docker/dockerfile:1.7@sha256:a57df69d0ea827fb7266491f2813635de6f17269be881f696fbfdf2d83dda33e
#
# Developer workspace: the Rust toolchain with the `wasm32-wasip2` target, rustfmt and
# clippy, plus Node.js. Plugin authors (and site owners customizing packages) build guest
# components here without installing toolchains locally:
#
#     docker compose --profile tools run --rm workspace \
#         cargo build --release --target wasm32-wasip2 --manifest-path examples/plugins/Cargo.toml
#
# The same image is the locked-down build sandbox for model-written plugin drafts
# (`corlith ai build`, `corlith ai qualify`; see `corlith_kernel::assistant`). Builds there
# never touch the network: everything a draft can depend on is vendored below, read-only.

# The base images are pinned by digest (the tag beside it says what it stood for); the update
# tool moves both. Every file naming an image names the same digest (`cargo test -p xtask`).

FROM node:24-trixie-slim@sha256:fc3d17e5f2086c620cceb5410af6a7b1e44e6e3079865fbd991101784c896fe6 AS node

FROM rust:1.100-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS workspace
RUN rustup target add wasm32-wasip2 \
    && rustup component add rustfmt clippy
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && node --version && npm --version && cargo --version \
    && rustup target list --installed | grep -qx wasm32-wasip2

# ---- The draft build sandbox ---------------------------------------------------------------
#
# /opt/corlith/sdk        the plugin SDK (drafts' generated manifests name this path)
# /opt/corlith/snapshot   the snapshot package generated from `corlith_ai::policy`: the SDK plus
#                         every dependency a draft may declare, with its Cargo.lock
# /opt/corlith/vendor     every crate of that lockfile, vendored (`cargo vendor --locked`): the
#                         only registry a draft build can see; checksums are verified by Cargo
# /opt/corlith/cargo-home CARGO_HOME for draft builds: offline, crates.io replaced by the vendor
#                         directory
# /opt/corlith/target-seed the snapshot built once, so a draft build compiles only the draft;
#                         copied into the build's own size-limited tmpfs, never shared
# /opt/corlith/toolchain  the toolchain name, so a draft can never select another
#
# All of it is owned by root and read-only to the unprivileged `builder` user (uid 10001) the
# sandbox runs as, with a read-only root file system and no network.
#
# The image holds no secrets: nothing from the operator is copied in (only the SDK and the
# generated snapshot package), no credentials, keys or tokens, no `ENV` with secrets and no
# `VOLUME` (a sandbox image that declares one is refused). World-readable system files such
# as /etc/passwd exist, so the build path also refuses any build that read a file outside the
# draft and never passes raw compiler output on (see crates/corlith-ai/SECURITY.md).
#
# Draft builds never use the `workspace` compose service (it mounts the repository): they run
# a plain `docker run` from this image's id (`sha256:…`), which Docker records when the image
# is built. Corlith self-tests an id before its first build and pins it; a tag later moved to
# another image is refused.
COPY sdk/corlith-plugin-sdk /opt/corlith/sdk
COPY crates/corlith-ai/plugin-build /opt/corlith/snapshot
RUN set -eu; \
    cd /opt/corlith/snapshot; \
    cargo vendor --locked --versioned-dirs /opt/corlith/vendor > /dev/null; \
    mkdir -p /opt/corlith/cargo-home; \
    printf '%s\n' \
        '[source.crates-io]' 'replace-with = "corlith-snapshot"' '' \
        '[source.corlith-snapshot]' 'directory = "/opt/corlith/vendor"' '' \
        '[net]' 'offline = true' \
        > /opt/corlith/cargo-home/config.toml; \
    # An allowed dependency must never carry a build script or a procedural macro: only the
    # SDK's own dependency tree may (it is part of the trusted SDK).
    for crate in base64 hex percent-encoding form_urlencoded itoa; do \
        for dir in /opt/corlith/vendor/"$crate"-*; do \
            if [ -e "$dir/build.rs" ] || grep -Eq '^\s*(build\s*=\s*"|proc-macro\s*=\s*true)' "$dir/Cargo.toml"; then \
                echo "$dir runs code at build time; it may not be an allowed dependency" >&2; exit 1; \
            fi; \
        done; \
    done; \
    rustup show active-toolchain | cut -d' ' -f1 > /opt/corlith/toolchain; \
    env CARGO_HOME=/opt/corlith/cargo-home CARGO_TARGET_DIR=/build/target \
        RUSTUP_TOOLCHAIN="$(cat /opt/corlith/toolchain)" \
        cargo build --release --locked --offline --lib --target wasm32-wasip2; \
    rm -f /build/target/wasm32-wasip2/release/corlith_draft_snapshot.wasm; \
    mv /build/target /opt/corlith/target-seed; \
    rmdir /build; \
    chmod -R a+rX,go-w /opt/corlith

RUN groupadd --system --gid 10001 builder \
    && useradd --system --uid 10001 --gid builder --home-dir /tmp --shell /usr/sbin/nologin builder
WORKDIR /workspace
CMD ["bash"]
