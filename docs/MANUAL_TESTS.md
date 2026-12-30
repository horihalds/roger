# Manual tests

Steps for things that need human ears or hardware.

## M1 — Local audio loopback (human ears)

### Linux

> Note: the current dev container has no `/dev/snd` (removed because exposing it
> required disabling SELinux) and only the ALSA `null` device. Run the audible
> test on a real Linux host/desktop, not inside this container.

1. Ensure audio dev packages and a microphone/speakers (or headset) are available;
   `ALSA`, `PipeWire`, or `PulseAudio` should be running.
2. From the repository root:
   ```sh
   npm ci --ignore-scripts
   cargo run --release --package voice-cli -- devices
   ```
   Note the indices/IDs for an input device with a working microphone and an
   output device with working speakers/headphones.
3. Run loopback, selecting the actual hardware/PortAudio devices explicitly
   rather than synthetic default nodes (replace `<IN>` and `<OUT>`); if using
   PipeWire, check `pw-top` while running to see the active quantum:
   ```sh
   cargo run --release --package voice-cli -- loopback --input <IN> --output <OUT>
   ```
4. Speak into the microphone. Expected: you hear your own voice through the
   selected output device after a short (well under 150 ms target on LAN) delay.
   No clicks, dropouts, or obvious pitch/speed change.
5. Stop with Ctrl-C. Also verify:
   ```sh
   cargo run --release --package voice-cli -- loopback --input <IN> --output <OUT> --duration 5
   ```
   exits cleanly after about 5 seconds.
6. Verify device selection forms work: device index, exact device ID, exact
   device name, and `default`. Invalid selector/device must print a clear error
   and exit nonzero.
7. Optional: unplug the selected USB microphone/headphones while loopback is
   running. Expected in M1: loopback stops with a clear `audio stream failed`
   error (automatic recovery/device switching is not part of M1).

### Windows

Same commands using PowerShell/terminal. Select WASAPI devices from
`voice-cli devices`, run `loopback --input <IN> --output <OUT>`, and confirm
audible low-latency loopback. **Not executed in this session (Windows skipped
per user instruction).**

## M2 — Encrypted voice transport, jitter buffer, mixer

### Headless automated verification (current acceptance path)

The M2 server/control/client/impairment tests are fully headless and run in CI:

```sh
cargo test --locked -p voice-protocol
cargo test --locked -p voice-server
cargo test --locked -p voice-cli --test m2_multi_client
```

`m2_multi_client` starts the real voice server/control channel, registers three
sessions as the backend would, sends encrypted WAV-fixture audio through real
UDP sockets, verifies mixing/limiting and listener output, and runs sender
packet loss/reordering plus receiver loss. `m2_server` covers duplicate
registration, keepalive replies, replay/rate-limit drops, control reconnect and
timeout, malformed packets, and address-update rules.

### Real-device `voice-cli talk` (requires backend-issued credentials)

Once the M3 backend provides a join flow over WSS, or with test-generated
credentials from a backend/control harness, two hosts can run:

```sh
cargo run --release --package voice-cli -- talk \
  --host <VOICE_PUBLIC_HOST> --port 40000 \
  --session-id <32 hex> --stream-id <u64> \
  --c2s-key <64 hex> --s2c-key <64 hex> \
  --input <IN> --output <OUT>
```

Expected: immediate keepalive/path confirmation, each client hears the other
(with per-user mixing if more than two), no own-voice echo from the server
(local loopback is not mixed), and a clear error if the UDP path fails or the
server/control channel restarts. **Human multi-host audible verification is
pending the M4 desktop/WSS client (M3 backend join/registration is verified
headlessly against the real Rust voice server).**

## M3 — Backend, auth, channels/messages, voice sessions

### Headless automated verification

```sh
npm ci --ignore-scripts
npm run typecheck && npm test && npm audit
```

`npm test` starts a temporary local PostgreSQL cluster and exercises: the
`admin-cli` first-admin command, Ed25519 challenge login/register (and optional
`SERVER_PASSWORD`), invite single-use/one-name-per-identity constraints, hashed
tokens, trusted-proxy spoofing and rate limits, admin/member permissions,
idempotent messages/pagination/delete, WSS first-message auth and version
mismatch rejection, voice join/rejoin/leave, WSS-drop grace/reconnect/expiry,
control fail-closed/reconnect clearing, and the Node↔Rust control-channel
interop test (build `target/debug/voice-server` first or set
`VOICE_SERVER_BIN`).

### Manual deployment/proxy checks (real host/Caddy)

1. On a host with a working Podman/Docker daemon, copy `.env.example` to `.env`,
   set `POSTGRES_PASSWORD`, a fresh `VOICE_CONTROL_TOKEN` (`openssl rand -hex 64`),
   `CERT_NAMES` including the backend/LAN address, optional `SERVER_PASSWORD`,
   and `TRUSTED_PROXIES` to only the Caddy address/CIDR seen by the backend.
2. Run `podman compose build && podman compose up -d --wait` and check
   `curl -k https://127.0.0.1:8443/healthz`. Create the first admin with the
   `admin-cli` command in `docs/DEPLOYMENT.md`.
3. Through Caddy (`chat.example.com`), verify login/invite/registration and a
   WSS connection using the client/API. Verify a direct client with the server
   certificate installed in the OS trust store on Linux and Windows (Windows
   untested here).
4. From an untrusted client, send spoofed `X-Forwarded-For` headers and confirm
   rate limiting is not bypassed; from behind Caddy confirm the resolved client
   address is used. Check logs contain no tokens, keys, passwords, or message
   contents.
5. With two hosts and the M4 client (or a small WSS script), join voice over
   WSS and confirm keepalive plus audio; disconnect WSS and reconnect within 30 s
   to verify the same stream/session resumes, then wait past the grace period and
   confirm revocation. Also test Caddy/proxy and backend restarts (all voice
   sessions must require fresh credentials).

## M0

No audio or human-ears tests; container/backend/voice-server placeholder checks
were run directly.

### Recorded M1 verification (2026-12-30)

- Linux: Fedora 45, KDE/KWin, PipeWire. Selected PELTA USB input 5 and output 4.
  Audible loopback was clear with no pitch/speed change or clicks; perceived
  delay acceptable after latency fixes; `pw-top` showed `voice-cli` nodes at
  quantum 240 / 48 kHz.
- Windows: skipped per user instruction; WASAPI path remains untested on
  hardware.

## M4 — Desktop app (Linux + Windows human end-to-end)

### Automated verification

```sh
npm ci --ignore-scripts
npm run typecheck
npm test
npm run build --workspace @roger/desktop
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --locked
```

The Node suite covers backend CORS allowlist behavior; desktop pure tests cover
https URL validation, safe http/https linkification, and message ordering/dedupe.
Rust tests cover identity generation/signing/import/export + 0600 file mode,
settings validation/roundtrip, link scheme validation, and voice-engine local
meter hysteresis. `tauri build --debug --no-bundle` was also run locally and the
app was launched under Xvfb: the login/identity screen rendered under the strict
CSP and "Generate new identity" created a 0600 `identity.key`. **Cargo Vet for
the Tauri tree is awaiting explicit exemption approval; see
`docs/DEPENDENCIES.md`.**

### Human checklist (Linux and Windows desktops)

1. Deploy/start the backend (and voice server) per `docs/DEPLOYMENT.md`; if using
   a direct connection, install the backend certificate in the OS trust store
   (Caddy's certificate is normally trusted already). Create the first admin via
   `admin-cli` using that admin's desktop public key.
2. Build/run the desktop app:
   - Linux: `npm run tauri --workspace @roger/desktop -- dev` (or release build).
   - Windows: build on Windows or download the installer from a `vX.Y.Z` GitHub
     release workflow run.
3. First run: generate a new Ed25519 identity or import a backup; sign in with
   the server URL (`https://...`), optional server password. Verify bad URL,
   wrong password, bad invite, and wrong identity signature show clear errors.
4. As admin: create an invite and a text channel; register a second user on the
   other desktop with that invite and name; confirm duplicate name/identity and
   reused invite are rejected.
5. Chat: send messages both ways; verify realtime arrival, retry/idempotency
   (disconnect/retry same message does not duplicate), safe rendering of HTML/URL
   text, link opens in system browser (only http/https), history "Load older",
   reconnect catch-up after a WSS blip, rename/delete channel, delete own/admin
   messages, and denied deletes for non-admin on others' messages.
6. Voice with two hosts and real microphones/speakers/headsets:
   - Join voice on both; confirm the other speaking indicator and audio.
   - Toggle mute (no outgoing audio, media clock continues), deafen (no playback
     and no outgoing audio), unmute/undeafen; adjust per-user volume and verify
     levels; confirm volume persists after restarting the client.
   - Switch input/output devices while connected; confirm audio moves to the new
     devices. Unplug/disable the selected device: confirm a recovery notice and
     fallback to another/default device without dropping the session; reconnect
     the device and verify selection/recovery works. Confirm other participant
     still hears/connects.
   - Drop the network briefly (<30 s): WSS reconnects and voice resumes with the
     same session/stream; wait past 30 s grace and confirm voice is revoked and
     rejoin gets fresh credentials. Restart backend/voice server and confirm
     clients are told to rejoin (fresh keys/stream).
   - Sign out: confirm voice stops immediately and the session is revoked.
7. Restart the app: confirm identity persists, session token does not (login
   required again), and non-secret settings persist. Use "Back up identity" to
   export the key, wipe app data, import it on the fresh install, and confirm the
   same name/account logs in.
8. Release workflow: push a test tag on a branch fork or repository and verify
   the Windows job produces the NSIS installer + raw `.exe` and the GitHub
   release notes contain commits since the previous tag (all commits for first
   release), and fails on a tag/version mismatch. **Not executed in this
   environment (GitHub Actions/Windows unavailable); verify on push.**
