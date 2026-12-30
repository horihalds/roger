# AGENTS.md: roger

roger is a self-hosted, lightweight Discord-like app: one shared voice channel, multiple text channels, native desktop client.

**Fully self-hosted.** Everything runs on the operator's own machines. No cloud or third-party services at runtime: no hosted storage, CDN assets, external STUN, telemetry or update checks.

**Priorities, in order:** security, reliability (voice above all), simplicity, performance, minimal dependencies. When two conflict, the earlier one wins.

## 1. How to work

- Work one milestone at a time (section 11). Stop at the end of each, report, and wait for approval.
- At the start of a session, read this file, `docs/PROGRESS.md` and `docs/DECISIONS.md`. Update both before you finish.
- **Ask before:** adding any dependency, changing the architecture or a wire protocol, expanding scope, or doing anything destructive.
- If something here is wrong, outdated or impossible, say so and propose a change. Do not silently work around it.
- Check crate and package APIs against the docs for the version actually pinned. Do not write them from memory.
- Never weaken a test, lint or audit rule to get a pass.
- Report what you verified and what you could not. Passing unit tests does not show that audio sounds right.

## 2. Scope of v1

**In**
- One server instance = one community.
- Invite-only accounts. Roles: admin and member.
- One voice channel: simultaneous speakers, mute, deafen, speaking indicators, per-user volume.
- Voice activation and push-to-talk. Input and output device selection, changeable while connected, with recovery when a device disappears.
- Noise suppression and echo cancellation.
- Multiple text channels (admin creates, renames, deletes), real-time messages, paginated history, delete own message (admin: any).
- Image and file sharing, 256 MB per file by default, configurable.
- Windows and Linux.

**Out (do not build or scaffold)**
Multiple voice channels or servers, DMs, video, screen share, end-to-end encryption, bots, federation, reactions, threads, Android.

Keep the voice engine free of desktop and UI assumptions so Android remains possible.

**No fixed capacity.** The number of users and simultaneous speakers varies. Do not hardcode limits on either; the operator's hardware and bandwidth are the limit.

## 3. Architecture

| Part | Technology | Responsibility |
|---|---|---|
| Desktop shell | Tauri 2 | Window, IPC, hosts the voice engine |
| UI | React + TypeScript | Chat and controls; talks HTTPS/WSS to the backend |
| Backend | Node.js 26 LTS + TypeScript | HTTPS server: auth, chat, files, voice session issuance |
| Voice engine | Rust library | Capture, DSP, codec, jitter buffer, mixing, transport |
| Voice server | Rust binary | Authenticates and forwards voice packets |
| Database | PostgreSQL | All persistent state except file contents |
| File storage | Local filesystem | Uploaded files, in a configurable data directory. No S3 |
| Reverse proxy | Caddy, managed by the operator | Public HTTPS on TCP 443. Not part of this project |

Rules:
- All audio capture, processing and playback happens in Rust. Do not use WebRTC or Web Audio in the webview. Audio samples never cross Tauri IPC; only commands, state and throttled level/speaking events do.
- The voice server only forwards. It never decodes or mixes. Clients mix.
- The backend's HTTPS port (default 8443) is for Caddy and trusted networks. The voice UDP port (default 40000) is reached by clients directly, because Caddy does not carry it. PostgreSQL and the voice control channel stay private. Ports are configurable.
- The backend is the source of truth for who may be in voice. It controls the voice server over a private, authenticated channel.

### TLS and trusted proxy

- The backend serves HTTPS and WSS only, with no plain HTTP listener.
- On first start, if no certificate is configured, generate a self-signed one and keep it in the data directory. Node cannot create X.509 certificates by itself, so use the system `openssl` through `execFile` (no shell) rather than adding a package.
- Certificate names (hostnames and IPs) are configurable. The private key is readable only by the service user. Never overwrite an existing certificate. Log its SHA-256 fingerprint. Operators can supply their own certificate and key.
- `TRUSTED_PROXIES`: list of IPs or CIDRs, empty by default. Read `X-Forwarded-For`, `-Proto` and `-Host` only when the connecting peer is in the list; otherwise ignore them. In a proxy chain, take the rightmost address that is not trusted. Use `node:net` `BlockList`. Rate limits and logs use the resolved address.
- Do not depend on the `Host` header: Caddy 2.11+ rewrites it to the upstream address for HTTPS upstreams.
- Clients normally connect through Caddy. A direct connection works only if the certificate is installed in the client's OS trust store. Document both, and test on Linux and Windows.

Put this example in the deployment docs:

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

### Repository layout

Client and server live in this one repository and share the protocol code. Operators may update the server before clients, so both check the API and voice protocol versions on connect and reject a mismatch with a clear message.

```
apps/desktop/          React UI + src-tauri/
apps/server/           Node backend, SQL migrations
crates/voice-protocol/ Packet format and crypto framing, shared by client and server
crates/voice-engine/   Audio engine, no Tauri dependency
crates/voice-server/   UDP forwarder
crates/voice-cli/      Headless test client
packages/protocol/     Shared TS types for HTTP and WS messages
Containerfile          Server images (backend and voice-server targets)
docker-compose.yml     Server stack: backend, voice, postgres
.env.example           Every server setting, documented, no real secrets
.dockerignore          Excludes reference/, build output, node_modules, .env
docs/                  PROGRESS, DECISIONS, DEPENDENCIES, VOICE_PROTOCOL, MANUAL_TESTS
reference/mumble/      Read-only reference
```

### Containers

Maintain `Containerfile` and `docker-compose.yml` from M0. Any change to server build steps, settings, ports or storage updates them and `.env.example` in the same change.

- One multi-stage `Containerfile` with a target for each server process. Compose must name it (`build.dockerfile: Containerfile`). It should also build with Podman.
- Runtime images run as non-root and contain no build tools. The backend image needs `openssl`.
- Pin base and PostgreSQL images by digest. They need approval like any dependency.
- Build with `cargo build --locked` and `npm ci --ignore-scripts`. Server images must not need Tauri or audio libraries. Cargo and npm still need every workspace member's manifest.
- Compose publishes only the HTTPS port and the voice port (`40000:40000/udp`). PostgreSQL and the voice control port are not published.
- Persistent volumes for the database, uploads and certificate. Health checks and restart policies on each service.
- Set certificate names explicitly; a container's hostname is not the server's address.
- Docker networking can hide Caddy's address behind a gateway address. Test `TRUSTED_PROXIES` in Compose and document what to set. Never trust a broad range by default.
- No Caddy service in Compose; the operator runs it.

## 4. Voice protocol

Write `docs/VOICE_PROTOCOL.md` and get it approved before implementing.

Join flow: client asks to join over WSS → backend creates a session ID and keys, registers them with the voice server → client receives host, port, session ID and keys → client starts sending UDP.

The voice host and port sent to clients are configurable (`VOICE_PUBLIC_HOST`, `VOICE_PORT`), since the web domain may point at a Caddy machine that is not the voice server.

Requirements:
- Every packet is authenticated and encrypted with an AEAD (proposed: ChaCha20-Poly1305) from an audited crate. Never implement cryptographic primitives.
- Separate random keys for each direction, new keys on every join. A nonce is never reused with a key.
- Header (authenticated as associated data): protocol version, type, session ID, 64-bit packet counter. Encrypted payload: media sequence number, speaker ID (server to client), end-of-speech flag, Opus frame.
- Replay window on both ends.
- Unauthenticated or malformed packets are dropped silently. The server never replies to them.
- The server learns a client's address from an authenticated packet and updates it only on a newer authenticated one.
- Keepalives for NAT. Packets stay under 1200 bytes.
- Encryption is client-to-server, not end-to-end. Document this for users.

Do not copy Mumble's packet format or its encryption scheme.

## 5. Voice engine

Modules, each testable in isolation: device I/O, resampling, echo cancellation, noise suppression, VAD / push-to-talk, Opus, transport, jitter buffer, mixer.

Format: 48 kHz, mono, 20 ms frames. Convert at the device boundary if the hardware differs.

- Audio callbacks must not allocate, lock, block, log or do I/O. Exchange data with worker threads through bounded lock-free ring buffers.
- Speakers come and go without limit. Allocate and free per-speaker state on worker threads, never in an audio callback.
- Jitter buffer: per speaker, adaptive, handles reordering and loss, uses Opus PLC and in-band FEC.
- Mixer: sum per-speaker streams with a limiter to prevent clipping.
- VAD needs hysteresis and hang time so word starts and ends are not cut.
- Audio sources, sinks, clock and network sit behind traits, so tests can run headless with WAV fixtures and simulated loss, jitter and reordering.

Candidates to evaluate (each still needs approval):
- `cpal` 0.18+, with its `pipewire` / `pulseaudio` features on Linux.
- `nnnoiseless` for noise suppression; it also returns a voice probability usable for VAD. It works on 10 ms frames with samples in 16-bit integer range. Trim default features.
- Opus: a maintained libopus binding with a thin safe wrapper. Do **not** use `audiopus` / `audiopus_sys` (RUSTSEC-2026-0150, unmaintained). Check the sys crate under any wrapper.
- Echo cancellation: compare maintained options (WebRTC audio processing, SpeexDSP, pure-Rust ports) and propose one. Do not write your own.

The jitter buffer, mixer and protocol are written in-house.

## 6. Mumble reference

`/workspace/reference/mumble` is for studying audio engineering: start with `AudioInput`, `AudioOutput` and `AudioOutputSpeech` under `src/mumble/`.

- Never modify it, build against it, or commit it.
- Do not adopt its protocol or server architecture.
- Write your own implementation. If you must copy or closely translate code, ask first, check that file's license and keep the required notices.
- When a design comes from Mumble, note the source file in `docs/DECISIONS.md`.

## 7. Backend and chat

- Use Node built-ins where practical: `node:http`, `node:crypto`, `node:test`, native TypeScript type stripping (erasable syntax only).
- Expected external packages: a WebSocket server and a PostgreSQL driver. No web framework or ORM.
- Authentication: Ed25519 identity keys (challenge-response signatures) plus an optional server-wide password (`SERVER_PASSWORD`). No per-user passwords. Each Ed25519 identity registers one name at a time; names are unique case-insensitively. Registration is invite-only. Session tokens: random, stored hashed, revocable. Rate-limit login and invite redemption.
- First admin is created by a server-side command using the admin's Ed25519 public key.
- Send the WebSocket token in the first message, never in the URL.
- Validate every input at the boundary. Enforce permissions on the server. Parameterized SQL only.
- Sends carry a client-generated ID so retries do not duplicate. On reconnect, the client fetches messages after the last ID it has.
- Migrations are numbered plain SQL files.

**Uploads**
- Default limit 256 MB per file (`MAX_UPLOAD_SIZE`). Enforce it while receiving, not only from `Content-Length`.
- Stream uploads and downloads on both server and client. Never hold a whole file in memory, including in the webview. Propose the client approach before building it.
- Show progress and allow cancel. Node's default 5-minute `requestTimeout` can cut off large uploads on slow links; handle this without removing slow-request protection elsewhere.
- Check free disk space, and delete partial uploads and the files of deleted messages.
- Store under random names. Never build paths from user input.
- Downloads require authentication and send `X-Content-Type-Options: nosniff`.
- Display inline only raster images whose type is verified from content. SVG and everything else download as attachments.

## 8. Desktop security

- Strict CSP. Minimal Tauri capabilities. No remote scripts or remote pages in the webview.
- Render user content as text. No `dangerouslySetInnerHTML`. Validate link schemes and open links in the system browser.
- Validate all IPC arguments in Rust.
- Never disable TLS certificate verification, including for the self-signed certificate.
- Never log tokens, keys, passwords or message contents.

## 9. Dependencies

Applies to Rust **and** npm, including dev tools and CI actions.

Before adding one, propose: name, version, purpose, why the standard library or our own code is not enough, maintenance status, license, native/`unsafe` code, and number of transitive dependencies. After approval, record it in `docs/DEPENDENCIES.md`.

- Pin exact versions. Commit `Cargo.lock` and `package-lock.json`.
- Disable unused default features.
- Rust: `cargo-deny`, `cargo-audit`, `cargo-vet`, `cargo-udeps` (needs nightly, used for that check only).
- npm: `npm ci --ignore-scripts`, `npm audit`. Ask before allowing any install script.

## 10. Quality gates

Every milestone ends with all of these passing:

```
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
cargo deny check && cargo audit && cargo vet
cargo +nightly udeps --all-targets
npm run typecheck && npm test && npm audit
docker compose build && docker compose up -d --wait
```

- `unsafe` only where FFI or a real-time requirement needs it, each block with a `// SAFETY:` comment.
- No panics on network, file or device errors.
- Packet and message parsers get malformed-input tests.
- Build and test on both Linux and Windows. If you cannot run one, set up CI for it or say it is untested.

**Performance targets** (measure and report them):
- Mouth-to-ear latency under 150 ms on a LAN.
- Speech stays intelligible at 5% packet loss and 30 ms jitter.
- Load test with `voice-cli` at increasing numbers of listeners and speakers. Report CPU, memory, bandwidth and the point where quality degrades, for both server and client. Forwarding cost grows with speakers × listeners.

## 11. Milestones

Voice is the biggest risk, so it comes first.

| # | Deliverable | Done when |
|---|---|---|
| M0 | Workspace, tooling, CI, container files, dependency proposals, protocol draft | Empty builds pass all gates; stack starts; protocol approved |
| M1 | Local audio: capture → Opus → playback, device selection (CLI) | Human confirms loopback on Linux and Windows |
| M2 | Voice server, encrypted transport, jitter buffer, mixer, `voice-cli` | Several clients talk; impairment tests pass |
| M3 | Backend: HTTPS, trusted proxy, accounts, invites, channels, messaging, voice sessions | Integration tests pass; unauthorized access and spoofed forwarding headers are rejected |
| M4 | Desktop app: chat and voice controls | Two people can chat and talk end to end |
| M5 | Noise suppression, VAD, push-to-talk, echo cancellation | Manual audio checklist passes with speakers and headset |
| M6 | Image and file sharing | Upload security tests pass |
| M7 | Self-host packaging, backup/restore, installers, hardening | Fresh machine deploys by following the README, behind the operator's Caddy |

Global push-to-talk can be restricted on Linux Wayland. Investigate early in M4 and report the options.

Keep `docs/MANUAL_TESTS.md` current with exact steps for everything that needs human ears or hardware.
