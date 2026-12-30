# Deployment

## Reverse proxy (Caddy)

The backend serves plain HTTP/WS on a private port and generates no
certificates. Caddy terminates HTTPS/WSS publicly and proxies to the backend:

```
chat.example.com {
    reverse_proxy 10.0.0.5:8443
}
```

Set `TRUSTED_PROXIES` to the proxy IPs/CIDRs (never a broad range by default).
In Compose, Docker/Podman networking may present Caddy behind a gateway
address; test what the backend observes as the connecting peer and allowlist
only the specific proxy/gateway address(es) needed by your setup. Forwarded
headers (`X-Forwarded-For`, `-Proto`, `-Host`) are ignored unless the peer is in
`TRUSTED_PROXIES`; in a chain the backend uses the rightmost address that is not
trusted. The `Host` header is not trusted (Caddy 2.11+ rewrites it).

Do **not** publish the backend HTTP port on untrusted networks. Keep the backend
and Caddy on a private network or host-local network; firewall the backend port
so only the reverse proxy can reach it. Clients connect only to Caddy using its
trusted HTTPS certificate. The desktop client never disables TLS certificate
verification.

## Authentication and first admin

roger has no user passwords. Users authenticate with Ed25519 identities
(challenge-response) and optionally a server-wide `SERVER_PASSWORD` shared by
all clients. Registration is invite-only; each Ed25519 public key registers one
name at a time (names are unique case-insensitively). Session and invite tokens
are random and stored only as SHA-256 hashes.

Generate the admin's Ed25519 keypair on the client (the private key stays
there). The server needs only the raw 32-byte public key as 64 hex characters.
Create the first admin server-side; the command runs pending migrations first:

```sh
# outside containers, with DATABASE_URL pointing at PostgreSQL
DATABASE_URL=postgresql://roger:...@127.0.0.1:5432/roger \
  node apps/server/src/admin-cli.ts create-admin \
  --name admin --public-key <64-hex-public-key>

# with Compose (pass the same DATABASE_URL as the backend service)
podman compose exec \
  -e DATABASE_URL=postgres://roger:<password>@postgres:5432/roger \
  backend node apps/server/src/admin-cli.ts create-admin \
  --name admin --public-key <64-hex-public-key>
```

Then log in as that identity over the API (`POST /api/v1/auth/login/challenge`
and `/api/v1/auth/login`; see `docs/API.md`), create an invite with
`POST /api/v1/invites` using the admin bearer token, and give the one-time
invite token to the new user for registration. If `SERVER_PASSWORD` is set in
`.env`, login and registration must also include it; leave it empty to use
Ed25519 only. Never log tokens, keys, or passwords; the backend does not.

## Building from a deployment directory

`scripts/prepare-deploy.sh <dir>` copies `Containerfile` and
`docker-compose.yml` into a staging directory and generates a `.env` with the
required secrets. The `Containerfile` fetches the source from
`https://github.com/horihalds/roger.git` (default ref `main`) during the image
build, so a local source checkout is not required to build the server images.
Override `ROGER_REPO_URL` / `ROGER_REF` as Docker build args to pin a specific
commit or tag.

## Ports, migrations, and private services

Compose publishes the backend plain-HTTP port (`HTTP_PORT`, default 8443/tcp;
intended only for the reverse proxy) and the voice UDP port (`VOICE_PORT`,
default 40000/udp). PostgreSQL and the backend/voice control channel are not
published. Restrict access to the backend HTTP port so only Caddy can reach it. The backend applies numbered
SQL migrations from `apps/server/migrations` on startup (and in `admin-cli`);
do not edit applied migrations. `VOICE_CONTROL_TOKEN` must be exactly 128 hex
characters (64 random bytes via `openssl rand -hex 64`); invalid or all-zero
halves fail startup.

Relevant settings (see `.env.example`): `HTTP_PORT`, `TRUSTED_PROXIES`,
`SERVER_PASSWORD`, `VOICE_PUBLIC_HOST`, `VOICE_PORT`, `VOICE_CONTROL_HOST`,
`VOICE_CONTROL_PORT`,
`VOICE_CONTROL_TOKEN`, `VOICE_WSS_GRACE_MS` (default 30000), and the voice
server tunables `VOICE_SESSION_IDLE_MS`, `VOICE_CONTROL_TIMEOUT_MS`,
`VOICE_RATE_LIMIT_PPS`, `VOICE_RATE_LIMIT_BURST`.

## Desktop client

See `apps/desktop/README.md` for development, security model, and release
details. Summary:

- Build/run from repo root: `npm ci --ignore-scripts`, then
  `npm run tauri --workspace @roger/desktop -- dev` or
  `npm run build --workspace @roger/desktop` for frontend-only checks.
- The desktop stores its Ed25519 seed in the per-user app-data directory
  (`identity.key`, Unix mode 0600) and keeps the bearer session token in memory
  only. Non-secret settings live in `settings.json`.
- The backend sends CORS headers only for the exact Tauri/dev origins (`tauri://
  localhost`, `http://tauri.localhost`, `https://tauri.localhost`,
  `http://localhost:5173`, `http://127.0.0.1:5173`); no wildcard or credentials.
- Desktop clients must connect through the HTTPS/WSS reverse proxy; do not
  connect them directly to the backend's plain HTTP port outside a trusted
  local test environment.
- Pushing a tag `vX.Y.Z` builds the Windows NSIS installer and raw executable in
  `.github/workflows/release.yml`, attaches a changelog generated from commits
  since the previous tag, and creates a GitHub release. Keep the version in root
  `package.json`, `apps/desktop/package.json`,
  `apps/desktop/src-tauri/tauri.conf.json`, and
  `apps/desktop/src-tauri/Cargo.toml` in sync before tagging. The workflow is not
  runnable in this sandbox; verify on a real GitHub push.
