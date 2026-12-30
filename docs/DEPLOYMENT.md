# Deployment

## Reverse proxy (Caddy)

The backend serves HTTPS and WSS only; it has no plain HTTP listener. With
Caddy in front, configure the upstream TLS trust and put the server certificate
names in `CERT_NAMES`:

```
chat.example.com {
    reverse_proxy https://10.0.0.5:8443 {
        transport http {
            # copy of the server's certificate; its names must include 10.0.0.5
            tls_trust_pool file /etc/caddy/roger.crt
        }
    }
}
```

Set `TRUSTED_PROXIES` to the proxy IPs/CIDRs (never a broad range by default).
In Compose, Docker/Podman networking may present Caddy behind a gateway
address; test what the backend observes as the connecting peer and allowlist
only the specific proxy/gateway address(es) needed by your setup. Forwarded
headers (`X-Forwarded-For`, `-Proto`, `-Host`) are ignored unless the peer is in
`TRUSTED_PROXIES`; in a chain the backend uses the rightmost address that is not
trusted. The `Host` header is not trusted (Caddy 2.11+ rewrites it).

## Direct clients

Clients normally connect through Caddy. A direct HTTPS/WSS connection to the
backend works only if its certificate is trusted by the client OS trust store.
On first start without configured `TLS_CERT_PATH`/`TLS_KEY_PATH`, the backend
generates a self-signed certificate under the persistent certificate volume,
logs its SHA-256 fingerprint, and never overwrites an existing certificate.
Install that certificate in the OS trust store (`update-ca-certificates` on
Fedora/RHEL variants or `/usr/local/share/ca-certificates` + update on
Debian/Ubuntu; Windows: import into Trusted Root Certification Authorities) or
use an operator-provided certificate. The direct-connection path is covered by
automated TLS tests here, but OS trust-store installation on Linux desktop and
Windows still needs manual verification.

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

## Ports, migrations, and private services

Compose publishes only the HTTPS port (`HTTPS_PORT`, default 8443/tcp) and the
voice UDP port (`VOICE_PORT`, default 40000/udp). PostgreSQL and the
backend/voice control channel are not published. The backend applies numbered
SQL migrations from `apps/server/migrations` on startup (and in `admin-cli`);
do not edit applied migrations. `VOICE_CONTROL_TOKEN` must be exactly 128 hex
characters (64 random bytes via `openssl rand -hex 64`); invalid or all-zero
halves fail startup.

Relevant settings (see `.env.example`): `TRUSTED_PROXIES`, `SERVER_PASSWORD`,
`VOICE_PUBLIC_HOST`, `VOICE_PORT`, `VOICE_CONTROL_HOST`, `VOICE_CONTROL_PORT`,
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
- Direct (non-Caddy) desktop connections require the backend certificate to be
  installed in the OS trust store; verification is never disabled.
- Pushing a tag `vX.Y.Z` builds the Windows NSIS installer and raw executable in
  `.github/workflows/release.yml`, attaches a changelog generated from commits
  since the previous tag, and creates a GitHub release. Keep the version in root
  `package.json`, `apps/desktop/package.json`,
  `apps/desktop/src-tauri/tauri.conf.json`, and
  `apps/desktop/src-tauri/Cargo.toml` in sync before tagging. The workflow is not
  runnable in this sandbox; verify on a real GitHub push.
