# Progress

## Current milestone: M4 implementation and automated gates complete; awaiting human Linux/Windows end-to-end checks

### M4 implemented (2026-12-30)
Implemented the desktop app and supporting backend/engine changes:
- `apps/desktop`: Tauri 2 + React 19 + TypeScript + Vite app. Strict production CSP + separate dev CSP, minimal `core:default` capability, no plugins. Identity kept in Rust (`apps/desktop/src-tauri/src/identity.rs`): Ed25519 generate/import/export/sign via `ed25519-dalek`, raw 32-byte seed at `app-data/identity.key` mode 0600 on Unix, private key never enters webview except explicit backup export; session token memory-only. Settings JSON validated/owned in Rust (`settings.rs`); safe http/https-only direct OS link opener (`open_link.rs`: xdg-open/rundll32/open, no opener plugin). Tauri voice commands (`voice.rs`) validate inputs, resolve credentials/device selectors, manage active session/event thread, expose u64 stream IDs as decimal strings, emit throttled `voice-event`s; app stops voice on exit. AuthScreen (generate/import identity, login, invite registration, optional server password) and MainScreen (WSS reconnect/backoff, pending requests/acks, channels CRUD, invites, idempotent messages, pagination/catch-up, safe linkified text, voice join/leave, mute/deafen, per-user volumes, speaking indicators, input/output selectors, device-change/recovery notices, backend voice grace/reset reconciliation, logout). Pure helpers + node tests for https URL validation, safe linkification, message merge/dedupe.
- `voice-engine::session`: Tauri-independent controllable voice session worker; lock-free audio callbacks, worker-side resample/Opus/crypto/mix; commands mute/deafen/switch input/output/stream volume/stop; events path established, throttled local levels + speaking (300 ms hang), remote speaking (350 ms activity), device changed/recovering/stopped; device memory with preferred/default fallback and 500 ms recovery retries; per-stream volume remembered until speaker appears; devices hold streams and are swapped/dropped on worker. Added `open_input_with_info`/`open_output_with_info` helpers.
- Backend: narrow exact-origin CORS for Tauri/dev origins (no wildcard/credentials, Vary: Origin, OPTIONS 204) in `apps/server/src/http.ts`, with integration tests.
- Dependencies: added approved React/Vite/Tauri/Ed25519 crates/deps pinned exact; recorded in `docs/DEPENDENCIES.md`. No new GitHub action dependencies in release workflow.
- Build/CI/release: updated root workspace/package configs; `Containerfile` still builds server without Tauri by copying desktop manifest/build/src for workspace resolution and installing only server+protocol npm workspaces; `.dockerignore` allows desktop manifests. Linux CI installs Tauri/PostgreSQL deps, runs full Rust gates, builds voice-server, and runs npm typecheck/tests/frontend build/audit. Added `.github/workflows/release.yml`: `v*` tags verify versions, build Windows NSIS installer + raw `roger.exe`, generate changelog since previous tag, publish GitHub release via built-in `gh`/token. Docs/README/API/DEPLOYMENT/DEPENDENCIES/DECISIONS/MANUAL_TESTS updated.

### M4 verification so far (2026-12-30)
- `npm ci --ignore-scripts` (workspace) — pass, 0 vulnerabilities.
- `npm run typecheck` (server + desktop tsconfigs) — pass.
- `npm test` — 29 tests pass after the follow-up HTTP-backend change (TLS-specific config/helpers removed; desktop pure tests + backend CORS + full M3 suite + Rust control interop).
- `npm run build --workspace @roger/desktop` — pass (Vite production build, 254 KB JS/7 KB CSS).
- `cargo fmt --all --check` — pass after formatting.
- `cargo clippy --all-targets --all-features --locked --offline -- -D warnings` — pass (includes desktop + voice-engine session).
- `cargo test --locked --offline` — pass: 75 tests, 0 failures (4 desktop unit tests + 31 voice-engine unit incl. session meter + 3 M1 integration + 28 voice-protocol + 1 voice-server unit + 6 M2 server integration + 2 voice-cli M2 integration).
- `tauri build --debug --no-bundle` — pass (built `/workspace/target/debug/roger`).
- Xvfb runtime smoke (DISPLAY=:99): launched debug desktop app, login/identity screen rendered under strict CSP; clicking "Generate new identity" created `~/.local/share/com.roger.chat/identity.key` (32 bytes, mode 0600) and showed the 64-hex public key. Test app-data directory removed afterward.
- `cargo deny --offline check` — pass (duplicate/unused-license warnings only).
- `cargo audit --no-fetch` — pass: 0 RustSec advisories in 453 locked crates (offline snapshot).
- `cargo vet --locked --frozen` — pass after explicit user instruction "exempt tauri": ran `cargo vet regenerate exemptions --locked --frozen`, added 283 version-specific exemptions with approval notes for the Tauri desktop dependency tree, preserved existing records; `Vetting Succeeded (95 fully audited, 353 exempted)`. Details/residual risk in `docs/VET_M4_REVIEW.md` (not a security certification).
- Containerfile server npm steps were simulated in a temp workspace: filtered `npm ci --workspace apps/server --workspace packages/protocol --include-workspace-root`, filtered `npm prune --omit=dev`, and removal of `@types`/`@typescript` leave `ws`/`pg` without React/Vite/Tauri CLI; rust-build metadata succeeds with only the desktop manifest/build.rs/src copied. Full image build still untested.
- Git repository initialized on `main` with local author `horihalds <328070836+horihalds@users.noreply.github.com>`, remote `git@github.com-horihalds:horihalds/roger.git`, and an initial commit (not pushed).
- Not verified: Windows build/NSIS/release workflow (GitHub/Windows unavailable here; code/workflow inspected only), human two-person chat/voice/device-unplug/grace/restart checks on Linux and Windows desktops, container image build/`compose up` (nested-podman sandbox limitation), PTT/global shortcuts (deferred by user), VAD/noise/AEC (M5).

### M3 implemented and verified (2026-12-30)
Implemented the full backend milestone with an auth change directed by the user during the session: Ed25519 identity keys plus an optional `SERVER_PASSWORD` (no user passwords / no Argon2id), invite-only registration, one name per identity, admin CLI first-admin command.
- `apps/server`: added `config` (DATABASE_URL, SERVER_PASSWORD, TRUSTED_PROXIES, voice control public/private settings, WSS grace), `trusted-proxy` (`node:net` `BlockList`, rightmost untrusted XFF, spoofed/header-host rejection), `rate-limit`, `validation`, `auth` (Ed25519 verify over domain-separated challenges, single-use 60 s challenges, hashed session/invite tokens, constant-time server-password check), `db` + numbered plain SQL migration `migrations/0001_init.sql` (users/invites/sessions/channels/messages; unique identity/name/channel; idempotent messages), `store` (parameterized SQL, transactions, pagination/idempotency/permissions), `control-client` (Node implementation of VOICE_PROTOCOL §8 v1 handshake/frames/messages with `node:crypto` ChaCha20-Poly1305, strict counters, Ping/Pong heartbeat, reconnect, key zeroization), `voice` (session creation/registration/revocation, fail-closed, fresh material per join/rejoin, stream mapping, WSS grace 30 s default, control reconnect clearing and `voice_reset`, per-user serialization), `ws` (WSS `/ws`, first-message auth, version checks, realtime messages/channels/voice events, revocation closes, rate limits/max payload), `http` (HTTPS `/api/v1` auth/invite/channel/message routes, validation, permissions, error handling, no secret/message logging), `tls`, `server`, `main`, `admin-cli`, `migrate`.
- `packages/protocol`: shared version constants, limits, API request/response types and WSS client/server event unions; all IDs and u64 stream IDs are decimal strings.
- Auth flow: `POST /api/v1/auth/{login,register}/challenge` -> signed `/login` or `/register` (invite + optional server password); session bearer token in first WSS auth message (never URL); logout revokes session, closes its WS connections, and leaves voice. Admin creates invites; member/admin message delete rules enforced server-side.
- Added approved expected backend deps `ws` 8.23.4 and `pg` 8.23.1 exact plus dev `@types/ws` 8.18.2 / `@types/pg` 8.23.1; installed with `--ignore-scripts`; recorded in `docs/DEPENDENCIES.md`. Node built-in crypto used for Ed25519, ChaCha20-Poly1305, SHA-256 and CSPRNG.
- Updated `Containerfile` (copy migrations, prune dev deps and copy runtime `node_modules`), `docker-compose.yml` / `.env.example` (`SERVER_PASSWORD`, `VOICE_WSS_GRACE_MS`), CI (install PostgreSQL server binaries, build `voice-server` binary for interop tests), `AGENTS.md` auth section, `README.md`, `docs/API.md`, `docs/DEPLOYMENT.md`, `docs/VOICE_PROTOCOL.md`, `docs/DECISIONS.md`, `docs/MANUAL_TESTS.md`, `docs/DEPENDENCIES.md`.

### M3 verification (2026-12-30)
- `npm ci --ignore-scripts` — pass (26 packages, 0 vulnerabilities).
- `npm run typecheck` — pass.
- `npm test` — pass: 27 tests, 0 failures. Covers config/trusted-proxy/control codec units; admin CLI + Ed25519 login/logout; optional `SERVER_PASSWORD`; invite single-use/expiry/duplicate identity/name and hashed secret storage; trusted-proxy spoofing and login/register rate limits; channel/message permissions, idempotent retries, pagination (`before`/`after`/`limit`), deletion, validation limits, realtime WSS events; WSS first-message auth/URL-token rejection/version mismatch; voice join/rejoin fresh material/leave/stream mapping; WSS grace reconnect/resume/expiry; control rejection fail-closed, reconnect clear + `voice_reset`, unavailable control; Node↔Rust voice-server control-channel interop (`apps/server/test/voice-rust.test.ts` against built `target/debug/voice-server`).
- `npm audit --offline` — pass: 0 vulnerabilities.
- Prune/runtime check: `npm prune --omit=dev --ignore-scripts` leaves `ws`/`pg` importable and removes dev tooling; `npm ci --ignore-scripts` restores; typecheck/tests/audit re-passed afterward.
- `cargo fmt --check`, `cargo clippy --all-targets --all-features --locked --offline -- -D warnings`, `cargo test --locked --offline` (70 tests, 0 failures), `cargo deny --offline check`, `cargo audit --no-fetch` (0 vulns in 169 locked deps; offline DB snapshot), `cargo vet --locked` (`95 fully audited, 70 exempted`) — all pass.
- `podman-compose config` — parses with dummy required token/password (containers still cannot be built/run in this nested-podman sandbox).
- Not verified: container image build / `compose up` (environment limitation), Windows direct TLS trust-store/manual flow (per prior instruction), real audible multi-host voice through WSS join (needs M4 client / human hardware).
- M3 done criteria met headlessly: integration tests pass; unauthorized access (missing/invalid/revoked tokens, non-admin roles, WS URL tokens, version mismatch) and spoofed forwarding headers/rate-limit bypass attempts are rejected.

### M2 implemented and verified (2026-12-30)
Implemented and tested the parts of M2 that need no new dependencies:
- `voice-engine::jitter`: bounded per-speaker adaptive jitter buffer driven by the 20 ms playback clock; reorders packets by `media_seq`, handles duplicates/late/old packets, uses Opus in-band FEC when the next packet is available and Opus PLC otherwise, ends talkspurts at EOS or after ~200 ms (10 frames), resets decoder state at boundaries, applies short edge fades, and adapts delay up/down with buffer health.
- `voice-engine::mixer`: per-speaker mixing with bounded per-stream state, per-user volume (0..=4), worker-thread add/remove allocation, and a deterministic allocation-free peak limiter (instant attack, smooth release) preventing clipping.
- `voice-engine::opus_codec`: added `decode_fec` and `reset_state` wrappers; no `unsafe` added.
- `voice-protocol`: implemented exact header/media plaintext encode/parse/validation for the approved v1 packet layout, AAD/ciphertext/tag split helper, nonce formatting, 1024-counter replay window (`ReplayWindow`), and 60 pkt/s token bucket (`TokenBucket`). Malformed-input tests cover truncation, bad version/type/direction, length boundaries, flags, client stream-ID rule, empty/oversized Opus frames, replay edge cases, and token bucket refill.
- Existing M1 suite remains green; `cargo vet --locked` remains green.
- User approved Option A crypto dependencies (`chacha20poly1305 = "=0.11.0"`, `getrandom = "=0.4.4"`) and the private control-channel design; exact versions fetched/inspected, recorded in `docs/DEPENDENCIES.md` / `docs/VET_M2_REVIEW.md`.
- `voice-protocol`: added ChaCha20-Poly1305 session encryption (`SessionCrypto`/`SessionKeys`), CSPRNG material generation, strict 1024-counter replay integration, control-channel handshake/frame encryption (`ControlCipher`), binary control messages (register/result/revoke/result/ping/pong/error), and tests for RFC-parameter crypto/roundtrip/tamper/replay/sequence/malformed inputs.
- `voice-server`: real private TCP control server (private token, handshake timeout 5 s, max 8 pending handshakes, strict control frame counters, single active backend generation clearing old sessions on promotion, heartbeat timeout clearing all sessions, revoke, duplicate-session/stream rejection), UDP receive/decrypt/validate/rate-limit/replay/address-update logic, server stream-ID injection and per-recipient re-encryption, idle session expiry, malformed/oversized/unknown-session silent drops, configurable tunables. Integration tests cover duplicate registration, keepalive replies, media forwarding/EOS, replay, rate limit, control reconnect clearing, control timeout, malformed packets, address update rule.
- `voice-engine`: `client.rs` (`PacketTransport` trait, real `UdpTransport`, keepalive state with 250 ms retry / 5 s first / 15 s established failure detection, received-packet decryption into jitter/mixer) and `talk.rs` real device talk pipeline.
- `voice-cli`: added `talk` command accepting backend-issued session ID/stream ID/keys plus host/port/device/duration options; existing `devices`/`loopback` retained.
- Multi-client/impairment tests (`voice-cli/tests/m2_multi_client.rs`) run three encrypted clients through the real voice server with the WAV fixture, and exercise sender packet loss/reordering plus receiver loss; all pass. No M2 open items remain; M2 milestone awaiting approval before M3.

### M1 completed (complete)

### M1 completed in code
- Added approved M1 dependencies to `voice-engine`:
  - `cpal` 0.18.2 (Linux: `default-features=false`, features `pipewire`,`pulseaudio`; other targets: `default-features=false`)
  - `opus` 0.4.0 (`opusic-sys` 0.7.9, bundled libopus)
  - `rubato` 5.2.0 (`default-features=false`, polynomial resampler)
  - `voice-cli` depends on path `voice-engine`.
- Implemented voice-engine modules (no `unsafe` code, no Tauri/DOM assumptions):
  - `audio_format`: 48 kHz mono, 20 ms frames (960 samples), max 400 B Opus frame.
  - `ring`: bounded lock-free SPSC f32 ring using atomics (`AudioProducer`/`AudioConsumer`), no allocation/locks in callbacks; wrap and concurrency tests.
  - `resample`: rubato `Async::new_poly` streaming resampler with pre-allocated buffers, worker-thread only; tests for 44.1k<->48k.
  - `opus_codec`: safe libopus wrappers, 48 kHz mono VoIP, 64 kbps, 20 ms frames, PLC helper; roundtrip/PLC/error tests.
  - `device`: CPAL host/device enumeration across available hosts, default/index/id/name selector resolution, WAVE/ALSA/PipeWire/PulseAudio or WASAPI stream setup; supports F32/I16/U16/I32/U32; capture callback downmixes to mono f32 and pushes ring; playback callback pops ring and fans out to channels; stream error callback records atomic failure flag (no logging/locks/alloc in data callbacks).
  - `loopback`: `LoopbackProcessor` (device-rate capture -> resample 48k -> frame -> Opus encode -> Opus decode -> resample to output rate) and `run_loopback_worker`/`run_loopback` with worker thread and bounded rings; reports stream/device errors.
- Updated `voice-cli`:
  - `voice-cli devices` lists devices (host, id, name, input/output, defaults, config summary).
  - `voice-cli loopback [--input <selector>] [--output <selector>] [--duration <seconds>]`
    with selector support for default, device index, ID, or exact name.
  - Graceful errors with nonzero exit; help text.
- Added headless integration tests + WAV fixture:
  - `crates/voice-engine/tests/fixtures/tone_1k_48k_mono.wav` (48 kHz mono PCM16 1 kHz tone, 0.5 s)
  - `crates/voice-engine/tests/m1_loopback.rs`: WAV fixture through Opus loopback, split 44.1 kHz capture/playback path, simulated device rings with worker thread.

### Verified
- `cargo fmt --check` — pass
- `cargo clippy --all-targets --all-features -- -D warnings` — pass
- `cargo test --locked` — pass (11 voice-engine unit + 3 voice-engine integration + 1 voice-protocol test; 0 failures)
- `cargo deny check` — pass (after allowing `Apache-2.0 WITH LLVM-exception` for `target-lexicon`; duplicate-version/unused-license warnings only)
- `cargo audit` — pass (0 vulnerabilities in 152 locked crate dependencies)
- `npm ci --ignore-scripts && npm run typecheck && npm test && npm audit` — pass (0 vulnerabilities)
- `cargo build --locked --release --package voice-server --bin voice-server` — pass (voice-server build does not compile audio deps)
- Real CPAL/ALSA stream path verified headlessly using the ALSA `null` device:
  `cargo run --locked -q --package voice-cli -- loopback --input 0 --output 0 --duration 0.3` exited 0 (no audible audio; device is a null/discard device with 48 kHz 2ch F32). This exercises real CPAL input/output callbacks, rings, downmix/upmix, worker, Opus encode/decode, and device selection.
- `voice-cli --help` works; `voice-cli devices` enumerates the ALSA null device; missing default input reports a clear error and nonzero exit.
- M2 verification (2026-12-30, final after crypto/control/server/CLI integration):
  - `cargo fmt --check` — pass
  - `cargo clippy --all-targets --all-features --locked --offline -- -D warnings` — pass
  - `cargo test --locked --offline` — pass: 30 voice-engine unit + 3 M1 integration + 28 voice-protocol + 1 voice-server unit + 6 voice-server M2 integration + 2 voice-cli M2 multi-client/impairment tests (70 tests, 0 failures)
  - `cargo vet --locked` — pass: `Vetting Succeeded (95 fully audited, 70 exempted)` (17 new M2 crypto/transport exemptions reviewed in `docs/VET_M2_REVIEW.md`)
  - `cargo deny --offline check` — pass (advisories/bans/licenses/sources ok; duplicate/unused-license warnings only)
  - `cargo audit --no-fetch` — pass: 0 RustSec advisories in 169 locked dependencies (offline DB snapshot; not proof of absence)
  - `cargo build --locked --offline --release --package voice-server --bin voice-server` — pass
  - `npm run typecheck`, `npm test` (5 passed), `npm audit --offline` (0 vulnerabilities) — pass
  - `voice-cli --help` shows `talk`; missing required options fail cleanly; `podman-compose config` parses compose with token/tunables (containers not built/run per prior nested-podman constraint); release `voice-server` binary smoke-started and logged its UDP/private control bind addresses
  - Linux/Windows target graph checks confirm `r-efi` absent on both supported targets; `x86_64-pc-windows-msvc` compile remains untested because target stdlib is not installed (`error[E0463]`).
- `cargo vet --locked` — pass: `Vetting Succeeded (95 fully audited, 53 exempted)` (2026-12-30). Group A: 62 publisher wildcard audits / 68 publisher records with provenance verification; Group B: 5 exemptions (futures-util and simd_cesu8 resolved by targeted review with residual-risk/conditional notes); Group C: 48 exemptions (14 unconditional + 34 documented residual-risk/conditional after scoped local opusic-sys review/risk acceptance). `Cargo.toml` and `Cargo.lock` unchanged; full decisions/commands/limitations in `docs/VET_COMPLETION.md` and `docs/VET_GROUP_C_REVIEW.md`.
- Additional vet validation (2026-12-30): `cargo check --locked --offline --workspace`, `cargo deny --offline check`, `cargo audit --no-fetch` (152 deps, 0 RustSec advisories), `npm run typecheck`, `npm test` (5 passed), `npm audit --offline` (0 vulns).

### Not verified / outstanding
- **Human ears loopback — confirmed on Linux**: user verified on Fedora 45
  KDE/KWin + PipeWire using explicit PELTA devices (`--input 5 --output 4`):
  voice clear, no pitch/speed change, no clicks, delay acceptable after the
  latency fixes. `pw-top` during loopback showed the `voice-cli` nodes at
  `QUANT 240` / 48 kHz (5 ms requested buffers), with hardware input node at
  quantum 128. Explicit hardware nodes sounded clearer than synthetic
  `input_default`/`output_default` (1/2), which route through PipeWire default
  nodes/channel adaptation.
- Latency fixes applied during M1 verification: wait for both CPAL streams'
  first callback before starting the worker, drain startup capture backlog,
  prefer ~5 ms fixed buffers then ~10 ms then backend default, worker poll
  interval 1 ms, and ring capacity capped to ~50 ms target (4096 frames at
  48 kHz) instead of ~1.3 s.
- `/dev/snd` was temporarily exposed earlier for real ALSA hardware validation
  but removed because it required SELinux disabled; the current container only
  has the ALSA `null` device.
- **Windows** build/loopback not tested (skipped per user instruction; WASAPI code path is written against CPAL 0.18.2 but untested here; `cargo tree --target x86_64-pc-windows-msvc` checked, but target stdlib not installed for compile).
- **`cargo vet` — complete**: six peer audit sets imported; baseline 121 unvetted resolved as 68 Group A publisher-trust versions, 5 Group B exemptions, 48 Group C exemptions; `cargo vet --locked` passes (95 fully audited, 53 exempted). Version-specific exemptions/risk acceptance remain conditional (FU-CPAL Windows WASAPI, FU-RUBATO, FU-PORTABLE, FU-TARGET Android/Apple, FU-PULSEAUDIO hardening; `opusic-sys` scoped local risk acceptance lacks authoritative online CVE verification and full C audit). No dependency versions/lockfile changed.
- Device auto-recovery/device-switching while connected is not implemented in M1; stream failure is reported as an error. (Selection is implemented in CLI; desktop/device-change handling remains for later milestones.)
- Container build/up skipped by user decision (nested podman unavailable).

### M0 history (complete)
- Scaffold, TLS-only backend placeholder, voice-server placeholder, compose/Containerfile, CI, docs, M0 npm deps, pinned base image digests, protocol approved.

- Follow-up (2026-12-30): backend switched to plain HTTP behind the reverse proxy per user instruction; `npm run typecheck`, `npm test` (29 tests), and `podman-compose config` re-checked; TLS config/certificate generation removed from backend, compose status/docs updated.
