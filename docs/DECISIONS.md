# Decisions and notes

## M0 session — reference study (Mumble)

Read-only reference: `/workspace/reference/mumble` (BSD-3-Clause, don't modify,
build against, or copy verbatim). Notes are for engineering study only; roger
will write its own engine and not adopt Mumble's protocol or architecture.

### Capture and preprocessing

- `reference/mumble/src/mumble/AudioInput.cpp`
  - `AudioInput::addMic` / `addEcho`: device callbacks feed fixed-size internal
    frames (`iFrameSize = iSampleRate / 100`, 10 ms for Mumble), mixing channels
    to mono, resampling with Speex resampler (`speex_resampler_process_*` in
    `initializeMixer`), and converting float -> 16-bit PCM before processing.
  - Echo reference alignment: `Resynchronizer::addMic` / `addSpeaker` (lines
    ~34-135) keep a bounded queue of mic frames and speaker (playback) frames,
    using a small state machine that drops on overflow/underflow. Note: it uses
    a mutex and allocations (`new short[]`) in the capture path; roger must not
    copy this into audio callbacks.
  - `AudioInput::resetAudioProcessor` and `encodeAudioFrame` (lines ~737-1145):
    Speex preprocess for VAD/AGC/dereverb/denoise, optional RNNoise
    (`renamenoise_process_frame_clamped`, 48 kHz only), Speex echo cancellation
    (`speex_echo_cancellation`) using the aligned playback reference, then Opus
    encoding via `opus_encode` (`encodeOpusFrame`). VAD has two thresholds
    (`fVADmax`/`fVADmin`), hang time (`iVoiceHold`) and PTT/continuous overrides.
  - Mumble uses 10 ms internal frames and sends Opus frames according to its
    flush/encoding logic; roger uses fixed 20 ms, 48 kHz mono frames per AGENTS.

### Jitter buffering and decode/playback

- `reference/mumble/src/mumble/AudioOutputSpeech.cpp`
  - Constructor (~lines 58-150): one `AudioOutputSpeech` per speaker; Speex
    jitter buffer `jitter_buffer_init(iFrameSize)` with configurable margin,
    Opus decoder, resampler to mixer rate, fade-in/fade-out ramps.
  - `addFrameToBuffer`: rejects Opus packets whose sample count is not a
    multiple of the configured frame size, then stores packet metadata/index.
  - `prepareSampleBuffer`: pulls from the jitter buffer, decodes with
    `opus_decode_float`, uses Opus PLC (`opus_decode_float(..., nullptr, ...)`)
    for missing frames, resamples, applies fades at talk start/stop, and calls
    `jitter_buffer_update_delay` at suitable (quiet) times. Tracks miss counts
    to decide when a speaker is no longer alive; local mute skips decoding.
  - Note: it allocates/reallocates in `prepareSampleBuffer` (explicit TODO bug
    comment around line ~245) and uses Qt mutexes/global cache; roger must
    preallocate per-speaker state on workers and keep callbacks allocation-free
    and lock-free. Uses in-band FEC? Mumble's shown decode call passes `0`
    for FEC; roger's jitter buffer should use Opus PLC and in-band FEC per spec.

### Mixing and output

- `reference/mumble/src/mumble/AudioOutput.cpp`
  - `AudioOutput::mix` (~lines 422-803): collects live speaker/sample buffers,
    applies per-source/user volume and positional/panning/ITD gains, sums float
    samples into the output buffer, and finally hard-clips with
    `qBound(-1.0f, sample, 1.0f)` (or converts to i16).
  - Note: `mix()` runs with a read lock, creates temporary lists/vectors and
    shared arrays, and emits signals; roger requires fixed/bounded lock-free
    handoff to workers and a limiter (not hard clipping) in the mixer.
  - Device backends (`ALSAAudio.cpp`, `PulseAudio.cpp`, `PipeWire.cpp`,
    `WASAPIAudio.cpp`, etc.) show device enumeration/selection patterns, but
    roger will use `cpal` behind its own device-I/O trait.

## Protocol draft

`docs/VOICE_PROTOCOL.md` contains the M0 draft (packet layout, key lifecycle,
nonces/replay, failure handling) and is pending approval before M2 work.

## M0 scaffold (after user environment update)

- Node 26.15.1 is installed. `libpipewire-0.3-dev` / `libpulse-dev` headers and
  PostgreSQL 17 binaries are present. Podman 5.4.2 + podman-compose 1.3.0 are
  installed instead of Docker. `cargo udeps` was removed from gates per user
  instruction; Windows testing skipped per user instruction; permission granted
  to fetch the RustSec advisory DB.
- Dependency decisions: M0 npm dev dependencies (`typescript` 7.1.2,
  `@types/node` 26.6.12) installed; `package-lock.json` and `Cargo.lock`
  generated; `supply-chain/` initialized for cargo-vet. M1 dependencies
  (`cpal`, `opus`, `rubato`) remain proposed pending explicit approval. Container
  base images were pinned by digest in `Containerfile`/`docker-compose.yml` and
  listed in `docs/DEPENDENCIES.md` for confirmation.
- Scaffold decisions:
  - Node backend uses native TypeScript type stripping; `apps/server/src/main.ts`
    is a minimal HTTPS-only placeholder with `/healthz` and first-start
    self-signed certificate generation via `openssl` `execFile` (key mode 0600,
    never overwrites, logs SHA-256 fingerprint).
  - Voice server placeholder binds `VOICE_PORT` UDP and drops packets until M2.
  - Compose publishes only HTTPS and voice UDP; named volumes for PostgreSQL,
    uploads and certificate; healthchecks and restart policies on all services.
  - `cargo deny` ignores private workspace crates for license checks
    (`publish = false`), with an initial permissive-but-explicit license allow
    list for future deps.
- Verification result: all Rust/Node quality gates pass locally; `podman
  compose config` parses; backend and voice-server verified outside containers.
- **Unresolved environment blocker**: podman cannot actually run containers in
  this nested container sandbox. Rootless podman fails writing uid_map via
  `newuidmap` (`Operation not permitted`); nested `unshare -r` workarounds reach
  the runtime but fail (crun cannot mount `proc`/shm, `pasta` lacks
  `/dev/net/tun`, nested namespace setns/mount blocked). Therefore
  `podman compose build && podman compose up -d --wait` could not be executed
  here; it still needs a working container host or CI runner.

## Protocol review fixes (2026-12-30)

Applied to `docs/VOICE_PROTOCOL.md` after user review:
- Immediate `C2S_KEEPALIVE` on join; server replies `S2C_KEEPALIVE` (42 B, no
  larger than request) for authenticated keepalives; client retries every
  250 ms until first reply then every 5 s; 5 s first-reply / 15 s established
  failure detection detects blocked UDP ports and restarted voice servers.
- Rejoin uses a fresh 64-bit per-join stream ID mapped to user over WSS; user ID
  removed from UDP payload. Non-zero client stream ID is dropped.
- `media_seq` starts at 0 and advances every 20 ms capture tick including
  silence; resets only with a new stream ID. Lost EOS ends talkspurt after
  ~200 ms without audio.
- Session IDs/keys are single-use; voice server rejects duplicate session ID
  registrations; restarts always require new keys (never re-register old).
- Control channel loss >~10 s deletes all voice sessions; dropped WSS gets
  ~30 s grace before voice revocation.
- Per-session authenticated rate limit 60 packets/s token bucket (normal 50/s +
  keepalives); max Opus frame 400 B; max v1 media packet 459 B.
- Updated `voice-protocol` placeholder constants to match the revised draft.

## M1 implementation decisions

- Canonical format is 48 kHz mono 20 ms (960 samples). Device callbacks convert
  samples/mix channels to mono f32 and use bounded lock-free SPSC rings; no
  allocation, locks, logging, blocking or I/O in audio data callbacks.
- Ring buffer implemented in-house with `AtomicU32` sample bit patterns and
  acquire/release head/tail indices: bounded, lock-free, zero `unsafe` code,
  fixed capacity rounded to power of two. Callbacks drop on overflow/underflow
  (playback underflow outputs silence).
- Resampling and Opus encode/decode run on a worker thread using rubato
  `Async::new_poly` (cubic, 10 ms fixed-input chunks, pre-allocated buffers) and
  safe `opus` wrappers at 48 kHz mono VoIP 64 kbps; 20 ms frames are max 400 B.
- Device enumeration uses CPAL's available hosts in its order (PipeWire,
  PulseAudio, ALSA on Linux; WASAPI on Windows), marks preferred defaults, and
  supports default/index/id/name selectors. Supported sample formats: F32, I16,
  U16, I32, U32; others return a clear error.
- Stream error callbacks only record an atomic `StreamFailure`; the worker
  returns a clear `AudioStream` error. Automatic device recovery/switching is
  not implemented in M1 (selection is implemented; recovery remains later).
- CLI: `voice-cli devices` and `voice-cli loopback [--input] [--output]
  [--duration]` (std argv parsing; no new CLI dependency).
- Tests are headless using a WAV fixture, synthetic tones, split device-rate
  inputs, and simulated device rings; real ALSA `null` device was used to
  exercise CPAL streams in this container (not audible).

## M2 implementation decisions (2026-12-30)

- User approved Option A (`chacha20poly1305` 0.11.0 with `alloc`+`zeroize` and
  `getrandom` 0.4.4) and the private control-channel design. Versions were
  fetched/inspected and pinned; see `docs/DEPENDENCIES.md` and
  `docs/VET_M2_REVIEW.md`. No publisher trust was added; 17 version-specific
  exemptions were reviewed/applied, including conditional unsupported-UEFI
  scope for `r-efi` (not target support).
  - Jitter buffer uses a fixed-capacity per-speaker slot array allocated on
    worker setup, 20 ms pull-tick playback, `media_seq` ordering, EOS or
    10 missing frames (~200 ms) boundary, Opus in-band FEC attempt on next
    packet when one frame is missing (fallback Opus PLC), decoder reset on
    boundary, edge fades, and adaptive playout delay (increase on late/underrun,
    decrease after stable buffered depth).
  - Mixer owns one jitter buffer per stream, sums with per-user volume, and
    applies an in-house zero-latency peak limiter with instant attack/smooth
    release; no audio-callback locking/allocation and no `unsafe`.
  - `voice-protocol` now implements header/media plaintext validation and
    parsing for the approved wire layout, split helpers for AEAD, replay
    window/token bucket state machines with malformed/edge tests.
- Control channel v1 (approved and documented in `docs/VOICE_PROTOCOL.md` §8):
  private TCP; `VOICE_CONTROL_TOKEN` is 128 hex chars (64 random bytes) split
  into independent 32-byte c2s/s2c keys; 24-byte hellos exchange random 16-byte
  randoms; connection prefix is XOR of first 8 random bytes; frames are
  u16 body length + 10-byte AAD header (version, reserved, counter u32 BE,
  plaintext length u16 BE) + ChaCha20-Poly1305 ciphertext/tag; nonce =
  prefix8 || counter_be_u32; strict per-direction counter starting at 1; max
  plaintext 1024 bytes. Messages: Register/RegisterResult, Revoke/RevokeResult,
  Ping/Pong, Error. First authenticated frame promotes a new control generation
  and clears old sessions; no control frame for 10 s clears all sessions and
  drops UDP until fresh control/registrations. Backend Node implementation is
  M3.
- Voice server uses std threads/sockets (UDP loop, TCP control listener +
  per-connection handlers, janitor) with a shared mutex-protected session map;
  no async runtime dependency. Per-session crypto+replay+token bucket; server
  injects sender stream ID and encrypts independently per recipient; updates a
  sender address only on a strictly newer authenticated counter; silently drops
  unauthenticated/malformed/replayed/rate-limited packets.
- Client transport: `PacketTransport` trait (real `UdpTransport` and injectable
  test transports); `VoiceClient` owns `SessionCrypto`, mixer/jitter state and
  keepalive state machine; immediate keepalive retry 250 ms until first reply,
  then 5 s interval, failure at 5 s first / 15 s established. `voice-cli talk`
  uses backend-issued credentials and real devices; integration tests use WAV
  fixture and impaired transports headlessly.
- Crypto patch: `chacha20poly1305` configured `default-features=false` with
  `alloc`+`zeroize`; key material in `SessionKeys` is zeroized on drop via
  explicit fill and session/control cipher key storage uses crate `zeroize`
  feature; tokens/keys are not logged; control `Debug` redacts session IDs/keys.

## Open specification issues / risks (updated status)

1. **Node version** — resolved: container now has Node 26.15.1.
2. **Missing local tooling** — partially resolved: PostgreSQL, Podman,
   compose, PipeWire/PulseAudio dev headers installed. Still missing audio
   devices (`/dev/snd`) for M1 human loopback tests, and container execution is
   blocked in this sandbox (see above).
3. **`cargo +nightly udeps`** — resolved: removed from gates per user
   instruction.
4. **Advisory DB** — resolved: permission granted; `cargo audit` now fetches/
   uses `/workspace/.cargo/advisory-db` and passes.
5. **Windows verification** — skipped per user instruction; CI is Linux-only.
6. **`cargo vet` policy** — resolved/completed 2026-12-30: six peer audit
   sets imported; baseline 121 unvetted applied as 68 Group A publisher-trust
   versions (62 bounded wildcard audits + 68 publisher records), 5 Group B
   exemptions, and 48 Group C exemptions (14 unconditional + 34 documented
   residual-risk/conditional after scoped `opusic-sys` review/risk acceptance).
   `cargo vet --locked` passes (95 fully audited, 53 exempted). Residual-risk
   and reassessment follow-ups (FU-CPAL, FU-RUBATO, FU-PORTABLE, FU-TARGET,
   FU-PULSEAUDIO, future opusic-sys/opus changes) remain recorded in
   `docs/VET_GROUP_C_REVIEW.md` and `docs/VET_COMPLETION.md`; exemptions are
   version-specific risk waivers, not security certifications. No dependency
   versions or lockfile changed.
7. **Voice server "only forwards" wording** — approved protocol states it
   decrypts/re-encrypts and injects the per-join stream ID without decoding/
   mixing.
8. **Private control channel** — specified/implemented in M2 for voice server
   (`docs/VOICE_PROTOCOL.md` §8); backend Node control client remains M3. Compose
   keeps `VOICE_CONTROL_*` private and documents token/tunables in `.env.example`.
9. **TypeScript 7 native packages** — installed in M0 as proposed; can switch
   to an older JS-only TypeScript if the native platform packages are unwanted.
10. **Audio backend dev headers** — resolved: PipeWire 1.4.2 and PulseAudio 17
    dev headers now present.
11. **Container base images** — pinned digests added during scaffold (see
    `docs/DEPENDENCIES.md`); confirm approval.
12. **Git repository** — `/workspace` still has no `.git`; lockfiles are present
    but not committed. Initialize/commit if desired.

## M3 implementation decisions (2026-12-30)

- **Authentication change (user direction during M3):** replaced Argon2id user
  passwords with Ed25519 identity keys (challenge-response) plus an optional
  server-wide `SERVER_PASSWORD`. Users never send a password unless the operator
  configured that shared password. Invite-only registration is retained as the
  gate for creating accounts; each raw 32-byte Ed25519 public key can register
  one name at a time, with case-insensitive unique names. The first admin is
  created via `apps/server/src/admin-cli.ts create-admin --name ... --public-key
  <64 hex>` (runs migrations first). `AGENTS.md` §7 and docs were updated to
  match this direction.
- **Crypto implementation:** all backend crypto uses Node 26 built-in
  `node:crypto` — Ed25519 `sign`/`verify` over domain-separated payloads
  (`roger-auth-v1\0login\0...`, `roger-auth-v1\0register\0...`), ChaCha20-Poly1305
  for the private control channel (wire-compatible with the Rust implementation),
  SHA-256 for session/invite token storage hashes, and CSPRNG bytes. Node's
  `crypto.argon2` is unused. No crypto primitive is implemented in-house.
- **Dependencies added:** `ws` 8.23.4 and `pg` 8.23.1 exact in
  `apps/server/package.json`, plus dev-only `@types/ws` 8.18.2 and `@types/pg`
  8.23.1. Installed with `--ignore-scripts`; recorded in
  `docs/DEPENDENCIES.md`; `npm audit` is clean. `ws` optional native addons are
  not installed.
- **Secrets/sessions/invites:** session and invite tokens are 32 random bytes
  base64url (43 chars); only SHA-256 hashes are stored in PostgreSQL. Sessions
  expire after 30 days and are revocable; logout revokes the session, closes its
  WebSocket(s), and immediately leaves/revokes voice. Invites are single-use,
  lock-protected during redemption, default 7 days (60 s..30 d configurable by
  admin), and consumed from a magic-URL token only once. Challenges are
  in-memory, single-use, 60 s TTL, capped at 1000. Failed attempts consume the
  challenge; failed signature/password checks leave the invite unredeemed.
- **Storage/migrations:** numbered plain SQL in `apps/server/migrations`
  (`0001_init.sql`: users, invites, sessions, channels, messages). A migration
  runner applies files in order under a PostgreSQL advisory lock and records
  them in `schema_migrations`; it runs on backend startup and in `admin-cli` /
  `migrate.ts`. All dynamic SQL uses parameters. Message retries are idempotent
  via `UNIQUE(channel_id, author_id, client_id)`. History supports `before`,
  `after`, and bounded `limit` (1..100).
- **HTTP/WSS API v1:** documented in `docs/API.md`, shared types/constants in
  `packages/protocol`. IDs and u64 stream IDs are decimal strings; timestamps are
  ISO strings. WSS `/ws` requires an `auth` first message carrying API and voice
  protocol versions plus the bearer token (never in the URL); auth timeout is
  5 s; binary frames are rejected; per-connection message rate limit 60/s.
  Permissions are enforced server-side (admin for invites/channel CRUD;
  authors/admin for message deletion). Errors are generic JSON structures;
  request bodies are capped at 64 KiB and validated at the boundary. No request
  body contents, tokens, keys, or passwords are logged.
- **Trusted proxies/rate limits:** `TRUSTED_PROXIES` parsed as IPs/CIDRs into
  `node:net` `BlockList`. Forwarded headers are only read from a trusted TCP
  peer; `X-Forwarded-For` resolves right-to-left to the rightmost untrusted
  address, malformed chains fall back to the connecting proxy, and the `Host`
  header is unused. `X-Forwarded-Proto`/`-Host` are resolved only for trusted
  peers but are not used for trust decisions or URL construction. In-memory
  token-bucket limiters are bounded (10k keys): login challenge/login 20 per
  60 s per resolved client IP; registration challenge/redemption 30 per 60 s per
  resolved client IP (429 + `Retry-After`).
- **Voice control client & session manager:** Node implements the approved
  control-channel v1 handshake/frames/messages exactly (`ControlCipher`,
  strict per-direction counters, 24-byte hellos, XOR prefix, request/response
  matching, 5 s request timeout). Ready state requires a first Ping/Pong; then
  Ping every 2 s with an 8 s watchdog. Control loss clears local sessions and
  broadcasts `voice_reset` (matching the voice server's clear-on-reconnect/10 s
  timeout rule); new control connections are fresh. `join_voice` revokes an
  existing session first, generates fresh random 16-byte session ID, nonzero
  unique u64 stream ID, and independent 32-byte keys, and registers via control;
  any timeout/rejection fails closed and never reuses the material. Session key
  buffers are zeroized on removal (best-effort in JS) and never logged. WSS drop
  keeps the session for `VOICE_WSS_GRACE_MS` (default 30 s); reconnect restores
  `voice.self`/stream mapping, expiry revokes and broadcasts removal. Join/leave
  are serialized per user; control and voice streams are mapped to user names.
- **Tests/CI:** backend integration tests spawn an isolated temporary PostgreSQL
  cluster using `initdb`/`pg_ctl` (or `DATABASE_URL` not required; `PG_BIN_DIR`
  override) and a mock control server implementing the v1 wire format; a
  cross-language test spawns the built Rust `voice-server` when available
  (`VOICE_SERVER_BIN` or `target/{debug,release}/voice-server`). CI installs
  `postgresql` server binaries and builds the `voice-server` binary before Node
  tests. `Containerfile` copies migrations and pruned runtime `node_modules` from
  the build stage (previously the backend had no runtime npm deps).
- **Single backend instance assumption:** rate limits, challenges, and active
  voice-session/grace state are in-process. M3 runs one backend instance as
  specified by the single-community architecture; horizontal scaling is not
  supported.
- **Known limits/untested:** container build/run still cannot execute in this
  nested-podman sandbox (commands parsed/verified separately); Windows direct
  TLS trust-store flow remains untested per prior user instruction; audible
  multi-host voice through the new WSS join flow awaits the M4 desktop client
  (M3 verified signaling/registration against the real Rust voice server and
  mock control server).

## M4 implementation decisions (2026-12-30)

- **Scope/user decisions:** implemented Tauri 2 + React/TS desktop shell with
  Ed25519 auth, invites, channels, realtime messaging, voice join/leave,
  mute/deafen, per-user volume, speaking indicators, device selection/recovery,
  and narrow CORS. PTT was explicitly deferred by the user; VAD/noise
  suppression/echo cancellation remain M5. Admin kick/user-management endpoints
  stay deferred; invites and channel CRUD are in the desktop UI.
- **Identity and tokens:** private Ed25519 seed lives only in Rust in
  `app-data/identity.key` (raw 32 bytes; Unix mode 0600; Windows profile ACL).
  Generate/import refuse to overwrite an existing identity; import is for
  recovery on a fresh machine; explicit "Back up identity" command displays the
  hex seed in the UI (only on user action, never logged). Signing uses
  domain-separated payloads identical to the backend (`roger-auth-v1\0login\0...`,
  `roger-auth-v1\0register\0...`) via `ed25519-dalek`; signing key zeroizes on
  drop. Session bearer tokens live in JS memory only and are never persisted;
  restarting re-authenticates with the identity. Settings JSON holds only
  non-secret preferences and is validated in Rust on save/load.
- **Tauri security:** production CSP
  `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:;
  font-src 'self'; connect-src 'self' ipc: http://ipc.localhost https: wss:;
  object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'`
  with a separate dev CSP for Vite HMR; capability `core:default` only; no
  plugins; no remote scripts/pages; no `dangerouslySetInnerHTML`; user text
  rendered as escaped spans plus validated http/https anchors; Tauri command
  arguments/results validated in Rust; all filesystem operations confined to
  app-data paths; external link opener rejects non-http(s)/whitespace/control or
  missing-host URLs and spawns `xdg-open`/`rundll32`/`open` without a shell.
- **Backend CORS:** approved narrow exact-origin allowlist (`tauri://localhost`,
  `http://tauri.localhost`, `https://tauri.localhost`, dev
  `http://localhost:5173`/`http://127.0.0.1:5173`); `Vary: Origin`; no wildcard,
  no credentials/cookies; OPTIONS preflight returns 204; bearer auth remains in
  headers. Host header still unused.
- **Voice engine session (no Tauri dependency):** added
  `voice-engine::session` with a worker owning devices/rings/networking and a
  command/event channel. Commands: mute, deafen, switch input/output device,
  per-stream volume, stop. Events: path established, throttled local level +
  speaking with 300 ms hang and remote speaking based on 350 ms media activity,
  device changed, device recovering, stopped. Device selection/recovery reopens
  the preferred device or falls back to the default; audio callbacks remain
  lock-free/allocation-free; resampling/Opus/crypto/mixing/level work stays on
  the worker. New per-stream volumes are remembered and applied when a speaker
  appears. Desktop Tauri commands expose 64-bit stream IDs as decimal strings to
  avoid JS number precision loss and convert to/from u64 in Rust. Audio samples
  never cross IPC; only throttled levels/speaking and state do.
- **Desktop UI/state:** plain React/Vite with no router/state/CSS framework.
  AuthScreen supports generate/import identity, login, invite registration, and
  optional server password; MainScreen owns WSS connection with backoff, pending
  request/ack map, channel CRUD, invite creation, idempotent message retries,
  history pagination + catch-up after reconnect, safe link rendering, voice
  controls, device selectors, per-user volume sliders, speaking dots, and
  backend `voice_reset`/grace reconciliation. WSS disconnect keeps the Rust
  voice engine running (backend grace); reconnect resumes `voice.self` if the
  session matches, otherwise stops/starts as appropriate. Engine failure sends a
  best-effort `leave_voice` to revoke the backend session; explicit logout calls
  backend logout (which leaves voice) and stops the engine.
- **Dependencies:** added `react`/`react-dom` 19.3.1, `@tauri-apps/api` 2.13.0,
  dev `@tauri-apps/cli` 2.13.1, `vite` 8.4.6, `@vitejs/plugin-react` 6.4.0,
  `@types/react` 19.3.4, `@types/react-dom` 19.3.0; Rust `tauri` 2.13.1,
  `tauri-build` 2.8.1, `ed25519-dalek` 3.0.0, `serde` 1.0.230, `serde_json`
  1.0.157; recorded in `docs/DEPENDENCIES.md`. No opener/keyring plugins.
- **CI/release/build:** Linux CI installs Tauri build dependencies and PostgreSQL
  server binaries, runs all Rust gates including the desktop crate, builds
  `voice-server`, then npm typecheck/tests/frontend build/audit. New
  `.github/workflows/release.yml` runs on `v*` tags: verifies tag matches
  package/desktop/tauri/root versions, builds Windows NSIS installer via
  `tauri build --bundles nsis` plus raw `roger.exe`, generates a changelog from
  `git log` since the previous tag (or all commits on first release), and
  publishes a GitHub release with `gh release create` using the built-in token
  (no new GitHub action dependency). Server `Containerfile` still excludes
  desktop/Tauri compilation: rust-build copies only the desktop manifest/build
  script/src so workspace resolution succeeds while `cargo build -p voice-server`
  does not compile Tauri; node-build installs/prunes only server+protocol
  workspaces so runtime `node_modules` contains ws/pg (not React/Vite/Tauri CLI).
  `.dockerignore` no longer excludes `apps/desktop`.
- **Cargo Vet (user-approved):** the user explicitly instructed "exempt tauri";
  ran `cargo vet regenerate exemptions --locked --frozen`, adding 283
  version-specific exemptions with approval notes while preserving existing
  exemptions/peer audits and adding no trust/certify records. `cargo vet --locked`
  passes (`95 fully audited, 353 exempted`); see `docs/VET_M4_REVIEW.md`. This is
  a version-specific risk acceptance, not a security audit.
- **Release workflow limitation:** raw Windows build/NSIS generation cannot be
  executed in this Linux container; workflow YAML/logic is inspected and Linux
  desktop build (`tauri build --debug --no-bundle`) plus Xvfb runtime render and
  identity generation were verified locally. Human two-person chat/voice checks
  on Linux and Windows desktops remain pending. Git repository initialized with
  local author `horihalds <328070836+horihalds@users.noreply.github.com>` and
  remote `git@github.com-horihalds:horihalds/roger.git` (initial commit on
  `main`; not pushed).


## M4 follow-up (2026-12-30): backend moved behind HTTP reverse proxy

Per user direction, the backend now listens on plain HTTP (default port 8443,
`HTTP_PORT`) and performs no TLS/certificate generation. The operator's reverse
proxy (Caddy) terminates HTTPS/WSS for clients. Removed backend TLS config
(`HTTPS_PORT`, `CERT_NAMES`, `TLS_CERT_PATH`, `TLS_KEY_PATH`) and certificate
volume/openssl runtime dependency; healthcheck/test helpers now use HTTP.
Kept TLS verification in the desktop client, which should connect to the
reverse proxy's HTTPS/WSS endpoint. `AGENTS.md`, `.env.example`, Compose,
Containerfile, deployment/API docs and tests updated. Security note: the backend
HTTP port must remain on a private network/firewalled to the proxy only.
