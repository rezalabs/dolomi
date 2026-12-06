# Dolomi

<p align="center">
  <a href="https://github.com/rezalabs/dolomi/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/rezalabs/dolomi/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-blue.svg"></a>
  <a href="https://www.rust-lang.org"><img alt="Rust 1.88 or newer" src="https://img.shields.io/badge/rust-1.88%2B-orange.svg?logo=rust&amp;logoColor=white"></a>
  <a href="https://svelte.dev"><img alt="Interface: Svelte 5" src="https://img.shields.io/badge/interface-Svelte%205-ff3e00.svg?logo=svelte&amp;logoColor=white"></a>
  <img alt="Analytics: none" src="https://img.shields.io/badge/analytics-none-7ccf73.svg">
</p>

A lightweight, web-based log viewer for containerized applications. Dolomi streams container logs and live resource usage to the browser in real time. It stores nothing: there is no database, no log file, and no analytics.

The backend is written in Rust and the interface is a small TypeScript application. Both ship as a single binary with the interface embedded.

![Two containers streaming logs side by side, dark theme](docs/screenshot-dark.png)

![The same view in the light theme](docs/screenshot-light.png)

## Features

- Live log streaming from the local container runtime, with `stdout` and `stderr` kept separate
- Pause and resume without discarding the lines already on screen
- Text and regular expression search, with case sensitivity and stream toggles
- A severity rail on every line so errors and warnings are visible while scanning
- Split view for watching up to four containers at once, with an undo when a pane is displaced
- Live CPU, memory, and process counts per container
- Timestamps with milliseconds, a filtered log download of the last 10,000 matching lines, and a bounded in-memory buffer
- Dark and light themes
- Container list that updates as containers start and stop
- Optional authentication: a built-in shared password, or trust of an identity header set by a forward proxy such as Authelia, Authentik, or oauth2-proxy
- No analytics and no telemetry. The server connects only to the container runtime you configure, and the interface makes no requests to other hosts

## Quick start

Each tagged release publishes an image for `linux/amd64` to the GitHub Container Registry.

```bash
docker pull ghcr.io/rezalabs/dolomi:latest
```

Run it against the local Docker daemon:

```bash
docker run --rm \
  --read-only \
  --cap-drop=ALL \
  --security-opt no-new-privileges:true \
  --group-add "$(stat -c '%g' /var/run/docker.sock)" \
  --volume=/var/run/docker.sock:/var/run/docker.sock \
  --publish=127.0.0.1:8080:8080 \
  ghcr.io/rezalabs/dolomi:latest --allow-unauthenticated
```

`stat -c` reads the socket's group id on Linux; macOS spells it `stat -f '%g'`.

The `--allow-unauthenticated` flag is required because the container binds `0.0.0.0` and authentication is off by default. Bind the published port to the loopback interface as above, or configure an authentication provider. The image runs as an unprivileged user (uid 65532), so `--group-add` grants it the Docker socket's group; without that the runtime socket is unreadable and startup fails.

Then open <http://localhost:8080>.

The image defines a health check that runs `dolomi --healthcheck`, which requests the server's own `/api/health` endpoint. The check reads `DOLOMI_HOST` and `DOLOMI_PORT`, so change the port with `DOLOMI_PORT` and not with the `--port` flag.

To run the working tree instead of a release, build the image with `docker build -t dolomi .` and use `dolomi` as the image name.

With Docker Compose:

```yaml
services:
  dolomi:
    image: ghcr.io/rezalabs/dolomi:latest
    restart: unless-stopped
    command: ["--allow-unauthenticated"]
    read_only: true
    cap_drop:
      - ALL
    security_opt:
      - no-new-privileges:true
    # The image runs unprivileged; grant the Docker socket's group, for example
    # with DOCKER_GID=$(stat -c '%g' /var/run/docker.sock) in the environment.
    group_add:
      - "${DOCKER_GID:?set DOCKER_GID to the Docker socket's group id}"
    ports:
      - "127.0.0.1:8080:8080"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock
```

## Configuration

Every option can be given as a command line flag, and every option except `--healthcheck` can also be set as an environment variable.

| Flag | Environment variable | Default | Purpose |
| --- | --- | --- | --- |
| `--host` | `DOLOMI_HOST` | `0.0.0.0` | Address the HTTP server binds to |
| `--port` | `DOLOMI_PORT` | `8080` | Port the server listens on |
| `--docker-host` | `DOLOMI_DOCKER_HOST` | local socket | Runtime endpoint (`unix://`, `npipe://`, `tcp://`, `http://`) |
| `--docker-timeout` | `DOLOMI_DOCKER_TIMEOUT` | `30` | Seconds to wait for a runtime response |
| `--log-level` | `DOLOMI_LOG_LEVEL` | `info` | `trace`, `debug`, `info`, `warn`, or `error` |
| `--static-dir` | `DOLOMI_STATIC_DIR` | embedded | Serve the interface from disk instead |
| `--auth-provider` | `DOLOMI_AUTH_PROVIDER` | `none` | `none`, `simple`, or `proxy` |
| `--allow-unauthenticated` | `DOLOMI_ALLOW_UNAUTHENTICATED` | `false` | Serve without authentication on a non-loopback bind |
| `--auth-password` | `DOLOMI_AUTH_PASSWORD` | none | Shared password for `simple` |
| `--auth-password-file` | `DOLOMI_AUTH_PASSWORD_FILE` | none | Read the shared password from a file |
| `--session-secret` | `DOLOMI_SESSION_SECRET` | random | Signs session cookies (at least 32 bytes, 8 distinct characters) |
| `--session-secret-file` | `DOLOMI_SESSION_SECRET_FILE` | none | Read the session secret from a file instead |
| `--auth-ttl-hours` | `DOLOMI_AUTH_TTL_HOURS` | `24` | How long a login stays valid |
| `--auth-proxy-header` | `DOLOMI_AUTH_PROXY_HEADER` | `Remote-User` | Identity header for `proxy` |
| `--auth-proxy-secret` | `DOLOMI_AUTH_PROXY_SECRET` | none | Shared secret the proxy must send for `proxy` |
| `--auth-proxy-secret-file` | `DOLOMI_AUTH_PROXY_SECRET_FILE` | none | Read the proxy secret from a file instead |
| `--auth-proxy-logout-url` | `DOLOMI_AUTH_PROXY_LOGOUT_URL` | none | Logout link shown to the user |
| `--allowed-hosts` | `DOLOMI_ALLOWED_HOSTS` | loopback | Host names the server answers for |
| `--healthcheck` | none | off | Probe the health endpoint of a running server on this host and port, then exit with status 0 when it is healthy and 1 when it is not |

## Security

Container logs routinely contain secrets, tokens, and personal data, so treat the port as sensitive and do not assume the network is friendly.

Report vulnerabilities privately as described in [`SECURITY.md`](./SECURITY.md).

### Do not publish the port to the internet

`-p 8080:8080` binds the server to every network interface. On a VPS with a public address, that makes the interface and every container log reachable by anyone who finds the port. Bind the published port to the loopback interface and reach it over an SSH tunnel or a reverse proxy:

```yaml
ports:
  - "127.0.0.1:8080:8080"
```

The published host binding is what decides who can connect. Setting `--host 127.0.0.1` inside the container does not restrict exposure on the host. It makes the published port unreachable, because the runtime forwards connections to the container's own address and not to its loopback interface. If you must expose Dolomi on a network, put authentication in front.

### Choose an authentication mode

- `none` is the default and trusts anyone who can reach the port. It is refused unless the bind address is loopback; to serve it on a non-loopback address, pass `--allow-unauthenticated`. Use it only for a loopback binding or a private, trusted network.
- `simple` requires a shared password of at least 12 characters. Sessions are signed with a secret generated at startup, so set `--session-secret` to a long random value (at least 32 bytes with at least 8 distinct characters) to keep logins across restarts. Repeated failed logins are rate limited per client address with an escalating lockout and bounded to a couple of concurrent password verifications; more than 30 failed logins per minute across all clients pause logins for a minute, so rotating source addresses does not give unlimited attempts.
- `proxy` trusts an identity header plus a shared `--auth-proxy-secret` sent by a forward proxy. Use it when you already run an identity provider and want single sign-on, MFA, and rate limiting handled there.

Prefer the file options (`--auth-password-file`, `--session-secret-file`, `--auth-proxy-secret-file`) over their command-line counterparts. A value passed as a flag is exposed in the process list, in the shell history, and in `docker inspect`; a secret mounted as a file is not.

```bash
# The password file holds the shared password. The session file holds a random
# secret, which keeps it out of the process list and out of `docker inspect`.
dolomi --auth-provider simple \
  --auth-password-file /run/secrets/dolomi-password \
  --session-secret-file /run/secrets/dolomi-session
```

Every response carries a strict Content Security Policy, HSTS, `X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`, `Cross-Origin-Opener-Policy`, and `Cross-Origin-Resource-Policy` headers. Responses that carry logs or session state are marked `Cache-Control: no-store`. Mutating endpoints require a double-submit CSRF token in addition to the `SameSite=Lax` session cookie. A client has 10 seconds to send its complete request headers before the connection is closed. Logging out revokes the session token on the server, so a captured cookie stops working immediately.

### Put an authenticating proxy in front

This is the recommended way to expose Dolomi. The proxy authenticates the user and passes an identity header plus the shared `--auth-proxy-secret`; Dolomi checks both, so a request that reaches the application directly cannot authenticate by forging the identity header alone. The secret must match in both places, and the application should still never be reachable without passing through the proxy. Every request's Host must also be listed in `--allowed-hosts` (or be a loopback name), so a DNS-rebinding page cannot reach the application under its own host name.

The proxy must overwrite `X-Forwarded-Proto` (`proxy_set_header X-Forwarded-Proto $scheme`) rather than append a client-supplied value. Dolomi reads the first hop of that header to decide the `Secure` flag on the session and CSRF cookies, so a value the client controls would let it influence how those cookies are marked.

The Compose file below assumes an Authelia instance already runs on the same Docker network. Authentik works the same way through its proxy outpost or an nginx `auth_request` endpoint; set `DOLOMI_AUTH_PROXY_HEADER` to whatever header it forwards.

```yaml
services:
  dolomi:
    image: ghcr.io/rezalabs/dolomi:latest
    restart: unless-stopped
    command:
      - --auth-provider=proxy
      - --auth-proxy-header=Remote-User
      - --auth-proxy-secret=CHANGE_ME_TO_A_LONG_RANDOM_VALUE
      - --auth-proxy-logout-url=https://auth.example.com/logout
      - --allowed-hosts=dolomi.example.com
    read_only: true
    cap_drop:
      - ALL
    security_opt:
      - no-new-privileges:true
    # The image runs unprivileged; grant the Docker socket's group, for example
    # with DOCKER_GID=$(stat -c '%g' /var/run/docker.sock) in the environment.
    group_add:
      - "${DOCKER_GID:?set DOCKER_GID to the Docker socket's group id}"
    # No published ports: only the gateway can reach it.
    expose:
      - "8080"
    volumes:
      - /var/run/docker.sock:/var/run/docker.sock

  gateway:
    image: nginx:alpine
    restart: unless-stopped
    depends_on:
      - dolomi
    ports:
      # Loopback only. Put TLS and the public hostname on your edge proxy.
      - "127.0.0.1:8080:80"
    volumes:
      - ./nginx.conf:/etc/nginx/conf.d/default.conf:ro
```

```nginx
server {
    listen 80;

    location / {
        auth_request /authelia;
        auth_request_set $user $upstream_http_remote_user;
        proxy_set_header Remote-User $user;
        proxy_set_header X-Dolomi-Proxy-Secret CHANGE_ME_TO_A_LONG_RANDOM_VALUE;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_pass http://dolomi:8080;
    }

    location = /authelia {
        internal;
        proxy_pass http://authelia:9091/api/verify?rd=https://auth.example.com/;
        proxy_set_header Host $host;
        proxy_set_header X-Original-URL $scheme://$http_host$request_uri;
        proxy_set_header X-Forwarded-Method $request_method;
    }
}
```

### Reach it over an SSH tunnel

If you would rather not run a forward proxy, keep the port on the loopback interface and forward it over SSH. The tunnel authenticates you with your SSH key and encrypts the traffic, and Dolomi never listens on a public address.

On the host, publish the port to the loopback interface only:

```yaml
ports:
  - "127.0.0.1:8080:8080"
```

From your machine, open the tunnel and leave it running:

```bash
ssh -N -L 8080:127.0.0.1:8080 you@your-server
```

Then open <http://localhost:8080>. To avoid typing the options each time, add a host entry to `~/.ssh/config`:

```sshconfig
Host dolomi
    HostName your-server
    User you
    LocalForward 8080 127.0.0.1:8080
```

Running `ssh dolomi` then opens the tunnel. Combining the tunnel with `--auth-provider simple` adds a password in front of anyone who shares your SSH access.

### Limit what the container can reach

Mounting the Docker socket gives a container the same authority as the Docker CLI, which is effectively root on the host. Where that matters, put a restricting proxy in front of the socket instead of mounting it directly, and give Dolomi only the endpoints it reads. The image already runs as an unprivileged user, so grant the socket's group with `--group-add` rather than running as root. The examples above also drop every capability, mount the root filesystem read-only, and set `no-new-privileges`, which shrinks the blast radius if the process is ever compromised.

### Keep the runtime updated

Logs can contain credentials that were never meant to leave the process. Run Dolomi on a trusted host, keep the image updated, and terminate TLS at the proxy so log traffic is not sent in clear text.

## Building from source

Building needs Rust 1.88 or newer and Node.js 22.22.2 or newer. The interface is embedded into the binary, so build it before the Rust binary.

```bash
cd web && npm ci && npm run build
cd .. && cargo build --release
```

Run `./target/release/dolomi --host 127.0.0.1` and open the address it logs. `dolomi --help` lists every option. The process exits with status 1 when it cannot start and with status 0 after a clean shutdown.

## Development

Run the backend and the Vite dev server together. Vite proxies `/api` to the backend on port 8137.

```bash
cargo run -- --port 8137 --host 127.0.0.1
cd web && npm run dev
```

The interface is then at <http://localhost:5173> and reloads as you edit it. Vite listens on IPv6 `localhost`, so open that address rather than `127.0.0.1`. To check the embedded assets without rebuilding, pass `--static-dir web/dist`.

## Testing

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cd web && npm test && npm run check && npm run build
```

Both test suites run without a container runtime. The backend tests substitute a scripted `ContainerRuntime`, and the interface tests run in a jsdom environment.

## Architecture

The backend is a single Rust binary built on `axum` and `bollard`. Container access goes through a `ContainerRuntime` trait, so the API layer does not depend on Docker directly. Data reaches the browser over server-sent events: `containers` for the container list, `stats` for resource usage, and `log` for log lines, with `problem` for a stream error.

The interface is Svelte and TypeScript, built with Vite and embedded with `rust-embed`. Log lines are held in a bounded ring buffer in the browser (5000 lines per pane) and rendered through a windowed list, so a steady stream stays cheap to display.

- `src/main.rs` starts the server, the container catalog, and the statistics collector.
- `src/api/` holds the HTTP surface: handlers, authentication middleware, security headers, and the session and CSRF rules.
- `src/runtime/` holds the `ContainerRuntime` trait and its Docker implementation; nothing outside this directory talks to the daemon.
- `src/auth.rs` holds the authentication modes, the signed sessions, and the login throttle.
- `src/healthcheck.rs` holds the self-probe behind `--healthcheck`.
- `web/src/` is the Svelte interface; `web/src/lib/` holds the tested modules, and component state lives in `web/src/lib/store.svelte.ts`.

## Roadmap

Docker Swarm and Kubernetes are planned next, behind the same runtime trait. This release targets the local Docker daemon.

## Development Process

This project is built by RezaLabs with heavy assistance from large language models. Architecture, implementation, tests, and documentation are drafted through iterative prompting, and RezaLabs reviews every change before it lands.

- RezaLabs reviews and approves every commit and every release. AI proposes changes, and RezaLabs accepts, rejects, or rewrites them.
- RezaLabs owns every result. A defect is a failure of review, and RezaLabs fixes it as its own.
- The goal is deliberate: to show what AI-assisted engineering produces when it is held to strict standards of correctness, testing, and documentation.

## Contributing

RezaLabs does not accept outside contributions to this project. Pull requests, issues, and discussions are turned off.

Report security vulnerabilities privately as described in [`SECURITY.md`](./SECURITY.md).

## Support

If this project saves you time, you can support its continued development on [Ko-fi](https://ko-fi.com/rezalabs).

## License

MIT License: see [`LICENSE`](./LICENSE).

Copyright (c) 2026 RezaLabs
