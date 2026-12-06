# AGENTS.md

Project-local guidance for working on Dolomi. Global instructions take precedence.

## What this is

A lightweight, web-based log viewer for containers. A Rust backend talks to the container runtime and streams data to a TypeScript interface over server-sent events. The whole interface is embedded in the binary.

## Build and run

The interface is embedded into the binary via `rust-embed`, so the frontend must be built before `cargo build`, or the embedded assets will be stale.

```bash
cd web && npm ci && npm run build   # produces web/dist, embedded by cargo
cd .. && cargo build                  # or: cargo run -- --port 8080
```

`web/dist/.gitkeep` keeps the embed directory present so `cargo check` works before the first frontend build. The interface build deletes it, because Vite empties `dist`; restore it with `git checkout -- web/dist/.gitkeep`.

`Cargo.toml` declares Rust 1.88 as the floor and `web/package.json` declares Node.js 22.22.2, the floor that the `jsdom` test dependency requires.

## Checks

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cd web && npm test && npm run check && npm run build
```

`.github/workflows/ci.yml` runs the same commands, plus workflow linting (actionlint and zizmor), `cargo audit`, `npm audit`, an MSRV check with Rust 1.88, `cargo udeps`, the interface tests on Node 22 and the latest LTS, and an image build with a Trivy scan. `.github/workflows/security.yml` repeats the advisory scans every Monday. Pushing a `vX.Y.Z` tag runs `.github/workflows/release.yml`, which checks that the tag, `Cargo.toml`, `web/package.json`, and `CHANGELOG.md` agree, reruns CI, and publishes `ghcr.io/rezalabs/dolomi` for `linux/amd64` only; an arm64 image would need a cross toolchain in the Dockerfile.

Every `uses:` reference in a workflow is pinned to a full commit SHA with its release tag in a same-line comment, and the base images in the `Dockerfile` are pinned by digest. Refresh the SHA and the tag together, and the image tag and digest together.

On Windows, `cargo test` can intermittently fail at link with `LNK1104: cannot open file ...exe` when the previous test binary is still held; rerunning the command succeeds.

## Development

Run the backend and the Vite dev server together. Vite proxies `/api` to the backend on port 8137, so start the backend on that port.

```bash
cargo run -- --port 8137 --host 127.0.0.1   # backend
cd web && npm run dev             # interface at http://localhost:5173
```

Vite binds to IPv6 `localhost`; use `http://localhost:5173`, not `127.0.0.1`.

On Windows Git Bash, mounting the Docker socket needs `MSYS_NO_PATHCONV=1` before `docker run -v /var/run/docker.sock:...`. Without it, MSYS rewrites the path and the container fails with `Socket not found`.

To test the embedded build instead of the dev server, pass `--static-dir web/dist` to serve from disk without rebuilding.

## Conventions

- The container platform is reached only through the `ContainerRuntime` trait in `src/runtime/mod.rs`. Docker is the only implementation; Swarm and Kubernetes are planned additions behind the same trait.
- Only a curated set of Docker labels reaches the browser (`DISPLAY_LABELS` in `src/runtime/docker.rs`). The full label set carries host paths and image metadata that would bloat every streamed update.
- Server-sent event names are `containers`, `stats`, `log`, and `problem`. The in-stream error event is `problem`, not `error`, because `error` collides with the built-in `EventSource` connection-error event.
- A log pane outlives its container (the pane shows a removed state so buffered lines are not lost), and pausing keeps the buffer; resuming requests `tail=0` so only new lines append.
- Log search text is matched exactly as typed. The browser checks regex syntax with JavaScript and the server with the Rust `regex` crate, so `/api/logs/validate` confirms a pattern the browser accepted before a failed stream is treated as a transport error.
- The interface carries no analytics, telemetry, or external network requests of any kind.
- The project accepts no outside contributions, so the repository carries no `CONTRIBUTING.md`, issue or pull request templates, `CODE_OF_CONDUCT.md`, Dependabot configuration, or CodeQL workflow, and `SECURITY.md` and the README policy sections keep their fixed wording.
- Rust tests live in `#[cfg(test)]` modules beside the code. Handler tests build on the shared `FakeRuntime` and `AppState` factories in `src/test_support.rs`, so they need no live daemon.
- Frontend tests use Vitest with a jsdom environment (`web/vitest.config.ts`, run with `npm test` from `web/`); test files are `web/src/lib/*.test.ts`.
- Every color lives in the two `[data-theme]` blocks of `web/src/app.css` (components use `var(--token)` only); `web/src/lib/palette.test.ts` asserts WCAG contrast for each text, boundary, and indicator pairing in both themes and rejects color literals elsewhere, so add a pairing there when you add a color role. Forced colors mode drops gradients, so state marks also have `@media (forced-colors: active)` rules built from borders and system colors.
- Every response passes through the `security_headers` middleware in `src/api/mod.rs`; register mutating routes under the CSRF-protected router, and configure a `--session-secret` (or `--session-secret-file`) of at least 32 bytes with at least 8 distinct characters.
- `Config` and `AuthService` have hand-written `Debug` implementations that redact every secret; add new configuration fields to the `Config` implementation so a diagnostic cannot print a credential.
- Login throttling in `src/auth.rs` has three layers that must stay in sync: a per-address escalating lockout, an address-independent failure cap that defeats source rotation, and a semaphore bounding concurrent Argon2 verifications.
- Proxy mode requires `--auth-proxy-secret` (or `--auth-proxy-secret-file`), checked in constant time in addition to the identity header. Every request's Host must be in `--allowed-hosts` or a loopback name (`src/api/mod.rs`), so a header alone never authenticates and a foreign Host is rejected.
- The runtime image (`Dockerfile`) runs as uid 65532; the Docker socket's group must be added at run time (`--group-add`) or the socket is unreadable. Logout revokes the session token server-side (`AuthService::revoke_token`), so a replayed cookie is rejected.
- The image has no shell, so its `HEALTHCHECK` runs `dolomi --healthcheck` (`src/healthcheck.rs`), which requests `/api/health` on `DOLOMI_HOST` and `DOLOMI_PORT` with `Host: localhost`. A port set only through the `--port` flag is invisible to the probe, so deployments change it with `DOLOMI_PORT`.
- Unauthenticated serving is refused when the bind address is not loopback unless `--allow-unauthenticated` is passed; the Docker image binds `0.0.0.0`, so the documented `docker run` either passes the flag or configures an auth provider.
- The server is served through `hyper`'s HTTP/1 builder in `src/main.rs` (not `axum::serve`) so a `TokioTimer` and a header read timeout can be installed; `ConnectInfo` is injected per request. Keep that injection if the bootstrap changes, or the login throttle loses the peer address.
- `bollard` is built with its default features only (`http`, `pipe`), so `--docker-host` accepts `unix://`, `npipe://`, `tcp://`, and `http://` and rejects `https://` and `ssh://` at startup; do not advertise or emit those two schemes without enabling the matching bollard features.
