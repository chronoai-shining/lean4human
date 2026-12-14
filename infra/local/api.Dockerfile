FROM rust:1.97.0-slim-trixie@sha256:686a437ead83701e8f871e66e838c3ec55f46b5fc235b025756396ac823bdc51 AS build
WORKDIR /build/api
COPY locales.json ../
COPY api/Cargo.toml api/Cargo.lock ./
COPY api/config/app.toml ./config/
COPY api/src ./src
# Files from a different worktree can predate the cached Cargo executable.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/build/api/target,sharing=locked \
    touch src/main.rs && \
    CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked --features local-cluster && \
    cp target/debug/chrono-app-api /out-api

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && \
    rm -rf /var/lib/apt/lists/*
WORKDIR /app
ENV APP_CONFIG_PATH=/app/app.config.json
COPY api/config/app.toml ./config/
COPY app.config.json ./
COPY --from=build /out-api /usr/local/bin/chrono-app-api
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/chrono-app-api"]
