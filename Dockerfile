# syntax=docker/dockerfile:1.7@sha256:a57df69d0ea827fb7266491f2813635de6f17269be881f696fbfdf2d83dda33e
#
# The production image: the `corlith` binary and the compiled admin frontend on Debian
# slim, running as an unprivileged user. The optional render service for server-side
# rendering of public pages is a second, separate image (stage `ssr`).
#
#     docker build -t corlith .
#     docker build --target ssr -t corlith-ssr .
#     docker run --rm -p 127.0.0.1:8080:8080 -e CORLITH_APP__BASE_URL=https://... \
#         -e CORLITH_HTTP__BEHIND_PROXY=false -e CORLITH_DATABASE__URL=postgres://... corlith
#
# (Production needs the proxy decision: `CORLITH_HTTP__BEHIND_PROXY=false` when clients reach
# the container directly, or `CORLITH_HTTP__TRUSTED_PROXIES` naming the proxy in front.)
#
# Settings come from `CORLITH_SECTION__KEY` environment variables (see README.md).

# The base images are pinned by digest (the tag beside it says what it stood for); the update
# tool moves both. Every file naming an image names the same digest (`cargo test -p xtask`).

# --- Frontend: `npm ci && npm run build` writes ../public/build and ../public/ssr ---------
FROM node:24-trixie-slim@sha256:fc3d17e5f2086c620cceb5410af6a7b1e44e6e3079865fbd991101784c896fe6 AS frontend
WORKDIR /src/frontend
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund
COPY frontend/ ./
# The Page Designer's table of properties: one file for this compiler and the server's.
COPY crates/corlith-design/properties.json /src/crates/corlith-design/properties.json
RUN npm run build

# --- Rust: dependencies are cooked in their own layer (cargo-chef) -------------------------
FROM rust:1.100-slim-trixie@sha256:ad7ede69a91f2774ba938f9beeb7971568f056854f269b7be7b27cfb4d72062e AS chef
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo install cargo-chef --locked --version 0.1.79
WORKDIR /src

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /src/recipe.json recipe.json
# Rebuilt only when Cargo.toml / Cargo.lock change.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo chef cook --release --locked --package corlith-cli --recipe-path recipe.json
# Only what the Rust build reads, so frontend or documentation changes reuse this layer.
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY crates crates
COPY xtask xtask
COPY wit wit
COPY sdk/corlith-plugin-sdk/src sdk/corlith-plugin-sdk/src
COPY examples/plugins/hello/plugin.toml examples/plugins/hello/plugin.toml
# What `corlith scaffold` starts from.
COPY examples/plugins/hello/src examples/plugins/hello/src
COPY themes/harbour themes/harbour
# The plugin author guide, compiled into the assistant as its reference material.
COPY docs/plugins docs/plugins
# A release is built with `--build-arg CORLITH_RELEASE=1`: it then does not build without the
# public keys that come with Corlith (crates/corlith-core/src/official.rs).
ARG CORLITH_RELEASE=
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    CORLITH_RELEASE="$CORLITH_RELEASE" cargo build --release --locked --package corlith-cli --bin corlith \
    && install -D -m 0755 target/release/corlith /out/corlith

# --- Licences: what the image carries in /usr/share/doc/corlith ----------------------------
# A release puts the list of the licences of others beside them: `--build-context
# notices=<folder>` takes the place of this stage.
FROM scratch AS notices
COPY LICENSE NOTICE /

# --- Render service: server-side rendering of public pages (`--target ssr`) ---------------
# A separate small image rather than Node inside the runtime image: the runtime stays a
# single static-ish binary with no JavaScript engine or second process to supervise (Node
# would add ~150 MB and a much larger attack surface to the process that holds the database
# credentials). The render service is optional — when it is down, slow or
# wrong the server renders pages in the browser — so it can restart and scale on its own.
# The SSR bundle has every dependency inlined, so this image is plain Node plus one
# directory: no npm, no node_modules. It listens on the private network only (never
# publish its port: it is unauthenticated by design).
FROM node:24-trixie-slim@sha256:fc3d17e5f2086c620cceb5410af6a7b1e44e6e3079865fbd991101784c896fe6 AS ssr
WORKDIR /app
COPY --from=frontend /src/public/ssr /app/ssr
ENV NODE_ENV=production \
    SSR_HOST=0.0.0.0 \
    SSR_PORT=13714
USER node:node
EXPOSE 13714
HEALTHCHECK --interval=5s --timeout=3s --start-period=5s --retries=12 \
    CMD ["node", "-e", "fetch('http://127.0.0.1:13714/health').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))"]
CMD ["node", "/app/ssr/ssr.js"]

# --- Runtime (the default target) ----------------------------------------------------------
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 AS runtime
# CA certificates for outbound HTTPS (the AI provider, plugin `http:fetch`).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 corlith \
    && useradd --system --uid 10001 --gid corlith --home-dir /app --shell /usr/sbin/nologin corlith \
    && install -d -o corlith -g corlith /app \
    && install -d -m 0700 -o corlith -g corlith /app/storage /app/storage/plugins /app/storage/files
WORKDIR /app
COPY --from=builder /out/corlith /usr/local/bin/corlith
COPY --from=frontend /src/public/build /app/public/build
COPY --from=notices / /usr/share/doc/corlith/
# Production by default: the server refuses to start until CORLITH_APP__BASE_URL is given,
# and refuses unsafe settings. The database defaults to a SQLite file in the data volume
# (/app/storage/corlith.db), so one container is a complete site; set CORLITH_DATABASE__URL
# for Postgres, MySQL or MariaDB. Development use says so explicitly (compose.yaml sets
# CORLITH_APP__ENVIRONMENT=development). The settings file is in the volume too, so that what
# `corlith setup` writes, the ledger key with it, outlives the container; a site without the file
# runs by its environment, or by /app/corlith.toml if that is there.
ENV CORLITH_APP__ENVIRONMENT=production \
    CORLITH_HTTP__BIND=0.0.0.0:8080 \
    CORLITH_SETTINGS_FILE=/app/storage/corlith.toml \
    CORLITH_ASSETS__BUILD_DIR=/app/public/build \
    CORLITH_PLUGINS__DIR=/app/storage/plugins \
    CORLITH_STORAGE__FILES_DIR=/app/storage/files
# The data volume holds the SQLite database (password hashes, sessions), plugins and
# files: the directory is private to the service user (0700) and the database files are
# created owner-only (0600) by the server itself; a bind-mounted host directory should be
# owned by uid 10001 and not readable by others.
USER corlith:corlith
VOLUME ["/app/storage"]
EXPOSE 8080
HEALTHCHECK --interval=5s --timeout=6s --start-period=20s --retries=12 \
    CMD ["corlith", "healthcheck"]
ENTRYPOINT ["corlith"]
CMD ["serve"]
