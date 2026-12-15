FROM rust:1.97.0-slim-trixie@sha256:686a437ead83701e8f871e66e838c3ec55f46b5fc235b025756396ac823bdc51 AS build
WORKDIR /build/api
COPY api/Cargo.toml api/Cargo.lock ./
# Keep dependencies in a portable layer. Never carry the temporary executable
# or its Cargo fingerprints into the real application build.
RUN mkdir src && printf 'fn main() {}\n' > src/main.rs && \
    cargo build --release --locked && \
    cargo clean --release --locked --package chrono-app-api && rm src/main.rs
COPY locales.json ../
COPY api/config/app.toml ./config/
COPY api/src ./src
ARG LAB_CA=0
RUN case "$LAB_CA" in 0) set -- ;; 1) set -- --features lab-ca ;; *) exit 2 ;; esac && \
    cargo build --release --locked "$@" && cp target/release/chrono-app-api /out-api

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:cc66d222f0a7ec996b78a99fe76a969bc80b539a5016ad866c14d1949bc6d0ab
LABEL org.lean4human.replay-format=keyed-v2
ENV PORT=8080 APP_CONFIG_PATH=/app/app.config.json
WORKDIR /app
COPY api/config/app.toml ./config/
COPY app.config.json ./
COPY --from=build /out-api /usr/local/bin/chrono-app-api
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/chrono-app-api"]
