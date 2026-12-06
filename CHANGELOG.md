# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-06

### Added

- Live log streaming from the local Docker daemon to the browser over server-sent events, with `stdout` and `stderr` kept separate.
- Up to four log panes at once, with an undo when opening a fifth pane displaces one.
- Text and regular expression search, with case sensitivity and per-stream toggles, matched on the server so the browser only buffers lines it shows.
- A severity rail on every line, derived from the markers operators already write.
- Pause and resume that keeps the lines on screen, and a clear action that can be undone.
- Live CPU, memory, and process counts per container, and a container list that follows start and stop events.
- A download of the last 10,000 filtered lines as a text file, and a bounded in-memory line buffer.
- Dark and light themes, both asserted for WCAG contrast.
- Three authentication modes: none, a shared password, and an identity header from a forward proxy with a shared secret.
- Login throttling with a per-address escalating lockout, an address-independent failure cap, and a bound on concurrent password verifications.
- Sessions signed with HMAC-SHA256 and revocable on logout, double-submit CSRF tokens, a strict Content Security Policy, HSTS, and the other defensive response headers.
- A single static binary with the interface embedded, an unprivileged container image, and a Host allowlist that rejects DNS rebinding.
- A `--healthcheck` flag that probes the server's own health endpoint, used by the health check of the container image.

[Unreleased]: https://github.com/rezalabs/dolomi/compare/v0.1.0...HEAD

[0.1.0]: https://github.com/rezalabs/dolomi/tree/v0.1.0
