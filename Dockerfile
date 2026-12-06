# syntax=docker/dockerfile:1

# The user interface is embedded into the binary at compile time, so it is built
# first and its output is copied into the Rust build stage.
# Node and Rust base images are pinned by tag and digest. Update the digest
# deliberately (for example with `docker buildx imagetools inspect <image>`) so a
# registry tag move cannot change what this build compiles.
FROM node:22-alpine@sha256:4e5e4d771c83a7427bf92fa7706b43a3bb0e0374ff2583319a4af2e46e05e694 AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1.100-slim@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS build
# The Debian archive drops superseded package versions, so an exact pin would
# break the build; this stage never reaches the final image.
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends musl-tools \
    && rm -rf /var/lib/apt/lists/*
RUN rustup target add x86_64-unknown-linux-musl
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
# Compile dependencies against a stub so they are cached independently of the
# application source. The interface directory must exist because it is embedded.
RUN mkdir -p src web/dist \
    && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked --target x86_64-unknown-linux-musl
COPY src ./src
COPY --from=web /web/dist ./web/dist
# BuildKit preserves the copied files' original modification times, which can be
# older than the stub build output. Cargo decides freshness by mtime, so the
# sources are touched to guarantee the real binary replaces the stub.
RUN find src -name '*.rs' -exec touch {} + \
    && cargo build --release --locked --target x86_64-unknown-linux-musl \
    && strip target/x86_64-unknown-linux-musl/release/dolomi

# A statically linked binary needs no runtime libraries.
FROM scratch AS runtime
COPY --from=build /src/target/x86_64-unknown-linux-musl/release/dolomi /dolomi
# The MIT license requires the copyright notice and the permission text to
# travel with every copy, and an image of the binary is a copy.
COPY LICENSE /LICENSE

LABEL org.opencontainers.image.source="https://github.com/rezalabs/dolomi"
LABEL org.opencontainers.image.description="Lightweight web-based log viewer for containerized applications"
LABEL org.opencontainers.image.licenses="MIT"
LABEL org.opencontainers.image.vendor="RezaLabs"
# Run as an unprivileged user. The Docker socket must be readable by this user,
# which usually means adding the host socket's group at run time
# (`--group-add "$(stat -c '%g' /var/run/docker.sock)"`). Ports below 1024 then
# need an explicit capability, so keep the default 8080.
USER 65532:65532
EXPOSE 8080
# The image has no shell or HTTP client, so the binary probes its own health
# endpoint. The probe reads DOLOMI_HOST and DOLOMI_PORT, so a custom port must be
# set through the environment variable rather than a command line flag.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/dolomi", "--healthcheck"]
ENTRYPOINT ["/dolomi"]
