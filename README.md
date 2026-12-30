# roger

Self-hosted, lightweight Discord-like voice and text chat. See
`AGENTS.md` for the full specification and milestone plan.

Current milestone: **M4 implementation complete (Tauri 2 + React desktop
client: Ed25519 auth, invites, channels, realtime messaging, voice controls and
device recovery)**. The backend uses PostgreSQL and the private control channel
to the Rust voice server; `voice-cli` still provides local audio (`devices`,
`loopback`, `talk`). See `docs/API.md` for the HTTP/WSS protocol,
`docs/DEPLOYMENT.md` for setup, `apps/desktop/README.md` for desktop security and
release notes, and `docs/MANUAL_TESTS.md` for manual checks. Cargo Vet approval
for the Tauri dependency tree and human end-to-end desktop checks remain
outstanding.

## Layout

- `apps/server/` — Node.js 26 LTS backend (native TypeScript type stripping)
- `apps/desktop/` — Tauri desktop client (starts in M4)
- `packages/protocol/` — shared TypeScript protocol types/constants
- `crates/voice-protocol/` — shared Rust wire protocol
- `crates/voice-engine/` — audio engine (no Tauri dependency)
- `crates/voice-server/` — UDP forwarder
- `crates/voice-cli/` — headless client / M1 CLI
- `Containerfile` — multi-stage server images (`backend`, `voice-server` targets)
- `docker-compose.yml` — server stack (`backend`, `voice`, `postgres`)

## M1 loopback CLI

```sh
cargo run --release --package voice-cli -- devices
cargo run --release --package voice-cli -- loopback --input <index|id|name> --output <index|id|name>
```

## Development and quality gates

Install pinned Node dependencies with `npm ci --ignore-scripts` and run:

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo deny check && cargo audit && cargo vet
npm run typecheck && npm test && npm audit
cp .env.example .env   # then edit placeholders
podman compose build && podman compose up -d --wait
```

`cargo udeps` is intentionally omitted from the gates. Windows testing is
currently skipped; CI runs the Linux gates.

## Server stack

The stack publishes only HTTPS (default 8443/tcp) and voice UDP (default
40000/udp). PostgreSQL and the voice control channel stay on the private
compose network. On first start, if no certificate is configured, the backend
generates a self-signed certificate under the persistent certificate volume and
logs its SHA-256 fingerprint. See `docs/DEPLOYMENT.md` for Caddy and trusted
proxy notes.
