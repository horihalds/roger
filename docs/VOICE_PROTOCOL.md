# Voice protocol — v1 (M0, approved)

Status: approved for M0 (revised after review; 2026-12-30); UDP media and private control channel v1 implemented in M2. This document defines the
UDP media protocol between the desktop client and the voice server, and the
session/key lifecycle shared with the backend. The private control protocol
between the backend and the voice server is specified in section 8 (implemented
in M2; Node backend integration lands in M3).

## 1. Scope and security model

- One voice channel per server. The backend is the authority for who may join
  voice, for which sessions exist, and for mapping stream IDs to users.
- Encryption is **client-to-server and server-to-client**, not end-to-end. The
  voice server decrypts each client packet, validates it, and re-encrypts the
  Opus frame for each recipient with that recipient's server-to-client key. It
  never decodes Opus, mixes, or records audio.
- The server therefore sees media plaintext (Opus frames), stream identity, user
  mapping, packet timing and network addresses. This must be stated in
  user-facing documentation.
- Every UDP packet is authenticated and encrypted with an AEAD. Unauthenticated,
  malformed, replayed or unknown-session packets are dropped silently. The voice
  server never sends a UDP reply to such packets.
- Speaker identity is never carried as a user ID in UDP. Each voice join gets a
  fresh **stream ID**; the backend maps it to the user over WSS, and the server
  injects the authenticated session's stream ID into server-to-client packets.

## 2. Constants and byte order

- All multi-byte integers are unsigned and **big-endian**.
- Protocol version: `1` (one byte in every UDP header).
- AEAD: ChaCha20-Poly1305 (IETF, 96-bit nonce, 128-bit tag). The audited Rust
  crate will be proposed and approved in M2; no cryptographic primitive is
  implemented in-house.
- Key size: 32 bytes per direction. Keys are single-use per session (never
  registered twice; see §4.4).
- Session ID: 16 random bytes (CSPRNG), unique per join.
- Stream ID: 8 random bytes (64-bit CSPRNG value), generated fresh by the
  backend on every join and mapped to the user over WSS. Never reused for another
  join.
- Packet counter: 64-bit unsigned, starts at `1` for the first packet sent under
  a key and increments by 1 for every encryption attempt.
- Media sequence number (`media_seq`): 64-bit unsigned, **starts at `0` for the
  first 20 ms capture frame of a new stream** and advances by 1 every 20 ms
  capture tick, including ticks whose silent/VAD-gated frame is not transmitted.
  It resets to `0` only when a new stream ID is created.
- Nonce (12 bytes): `00 00 00 00 || counter_be_u64`.
  Separate keys are used for each direction, so the same counter under the two
  direction keys never reuses a nonce. A counter value is never used twice
  under one key, even if the packet is dropped before transmission.
- Header size: 26 bytes. Tag size: 16 bytes.
- Keepalive packet size: **42 bytes** (header 26 + tag 16, empty plaintext).
- Media plaintext header: 17 bytes (`media_seq` 8 + `stream_id` 8 + flags 1).
- Maximum Opus frame size: **400 bytes**.
- Maximum media packet size: `26 + 17 + 400 + 16 = 459` bytes.
- Absolute UDP packet ceiling is 1200 bytes (IPv6-safe MTU budget); in protocol
  v1 no valid packet exceeds 459 bytes. Receivers drop larger packets.

## 3. Packet format

### 3.1 Header (sent in clear, authenticated as AAD)

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 1 | Version | `0x01`; other versions dropped |
| 1 | 1 | Type | see below |
| 2 | 16 | Session ID | random per join |
| 18 | 8 | Packet counter | big-endian u64, starts at 1 |

The 26-byte header is passed as the AEAD associated data (AAD). The encrypted
payload follows immediately, and the 16-byte AEAD tag is appended after the
ciphertext.

```
+--------+------+------------+----------+-------------------+---------+
| ver(1) |type(1)| session(16)| ctr(8)   | ciphertext(var)   | tag(16) |
+--------+------+------------+----------+-------------------+---------+
|<---------------- AAD (26) ------------>|<-- AEAD output -->|
```

### 3.2 Packet types and directions

| Type | Name | Direction | Plaintext payload |
|---:|---|---|---|
| `0x01` | `C2S_MEDIA` | client -> server | media payload (§3.3) |
| `0x02` | `S2C_MEDIA` | server -> client | media payload (§3.3) |
| `0x03` | `C2S_KEEPALIVE` | client -> server | empty (0 bytes) |
| `0x04` | `S2C_KEEPALIVE` | server -> client | empty (0 bytes) |
| others | reserved | — | drop |

Rules:
- A packet whose type is not valid for the receiving role is dropped (a client
  accepts only `S2C_MEDIA`/`S2C_KEEPALIVE`; the server accepts only
  `C2S_MEDIA`/`C2S_KEEPALIVE`).
- `C2S_KEEPALIVE` and `S2C_KEEPALIVE`: ciphertext length is exactly 16 bytes
  (empty plaintext + tag); total packet size is exactly 42 bytes.
- The server answers every authenticated, non-replayed, non-rate-limited
  `C2S_KEEPALIVE` with an `S2C_KEEPALIVE` whose size is **no larger than the
  request** (42 bytes in v1), sent to that packet's source address, encrypted
  with the session's `s2c` key and its own `s2c` counter. Malformed,
  unauthenticated, replayed or rate-limited keepalives are dropped with no
  reply. The server never replies to media packets.
- Clients use the authenticated `S2C_KEEPALIVE` reply as path/liveness
  confirmation and to detect a blocked UDP port or restarted voice server (see
  §4.3).

### 3.3 Plaintext media payload

| Offset | Size | Field | Notes |
|---:|---:|---|---|
| 0 | 8 | media_seq | big-endian u64; first frame of stream is `0` |
| 8 | 8 | stream ID | big-endian u64; assigned per join |
| 16 | 1 | flags | bit 0 = end-of-speech (EOS); bits 1..7 must be 0 |
| 17 | var | Opus frame | 1..=400 bytes |

- In `C2S_MEDIA`, `stream ID` MUST be `0`. A non-zero client `stream ID` is
  **dropped** (not ignored). The server fills in the authenticated session's
  assigned stream ID when re-encrypting for recipients.
- In `S2C_MEDIA`, `stream ID` is always the server-assigned stream ID; clients
  look up `stream ID -> user` from state delivered over WSS and key their
  jitter buffer/decoder state by stream ID, not by user ID. A rejoin produces a
  new stream ID, so listeners never confuse new audio with old buffered audio
  even though `media_seq` restarts at `0`.
- Unknown flag bits are dropped (do not guess future semantics).
- `media_seq` follows the capture clock: the first 20 ms capture frame of a new
  stream has `media_seq = 0`, and every subsequent 20 ms capture tick increments
  it by 1, **even during silence** when no frame is transmitted. Gaps therefore
  tell the receiver how long a pause/loss lasted. It never resets within a
  stream and resets to `0` only with a new stream ID (new join/rejoin).
- EOS marks the last transmitted media frame of a talkspurt. If the EOS packet
  is lost, the receiver still ends the talkspurt after about **200 ms without
  audio** (10 frame intervals; see §5).
- Frame size is 20 ms at 48 kHz mono (960 samples). The Opus payload length is
  `total_packet_len - 26 - 16 - 17`. Frames larger than 400 bytes are dropped.

### 3.4 Encryption and validation procedure

For each outgoing packet:
1. Take the next counter value for this `(session, direction)` key
   (`counter = 1` initially; increment the stored counter before encryption so a
   failed send still consumes the value).
2. Build the 26-byte header and plaintext payload.
3. AEAD-encrypt plaintext with the direction key, nonce
   `00000000 || counter_be_u64`, and header as AAD.
4. Send header || ciphertext || tag.

On receive:
1. Check version == 1, known type/direction, exact length rules for the type
   (keepalive exactly 42 bytes; media between 26+16+17+1 = 60 and 459 bytes),
   and that the session ID exists and is active. Drop without decrypting if any
   check fails.
2. Check the replay window using the header counter **before** decrypting, but
   only update the window after successful authentication.
3. AEAD-decrypt using the receive-direction key, nonce from the header counter,
   and header as AAD. Drop on tag failure.
4. Validate exact plaintext length, flags, stream ID rule, rate limit (§3.5),
   and Opus frame non-empty and <= 400 bytes. Drop if invalid.
5. Accept the packet and update the replay window. For the server, update the
   client address only per §5 and, for `C2S_KEEPALIVE`, send the encrypted
   `S2C_KEEPALIVE` reply after step 4 passes.

### 3.5 Rate limits for authenticated senders

Per voice session, after authentication and replay checks, before forwarding or
replying:
- **Packet rate**: token bucket with sustained rate and burst capacity of **60
  packets/second per session**. Normal speech is 50 media packets/s (20 ms
  frames) plus keepalives every 5 s (0.2/s), so 60/s leaves headroom for
  keepalive retries and small bursts. Packets over the limit are dropped
  silently (including keepalives; no reply).
- **Opus frame size**: hard limit **400 bytes**; larger frames are dropped
  silently and never forwarded.
- Keepalives count toward the packet rate. A modified client cannot exceed
  60 forwarded packets/s per session; the server still never replies to media.

## 4. Join, key lifecycle, forwarding and teardown

### 4.1 Join flow (over WSS, then UDP)

1. Client sends an authenticated join request over WSS, including its API
   version and voice protocol version.
2. Backend checks authentication, permission and version. Mismatch is rejected
   over WSS with a clear message (UDP stays silent).
3. Backend creates a fresh session:
   - random 16-byte `session_id`;
   - fresh random 64-bit `stream_id`, unique among active sessions, mapped to
     the user;
   - random 32-byte `c2s_key` and independent random 32-byte `s2c_key`;
   - associated user ID, expiry/idle policy, and current voice membership.
   - If the user already has an active voice session, the backend revokes the
     old session before registering the new one (single active session per user).
   - Keys/session IDs are **never reused or re-registered** (§4.4).
4. Backend registers the session with the voice server over the private,
   authenticated control channel (section 8; never exposed publicly),
   including `session_id`, `stream_id`, user mapping, keys and membership. The
   voice server **rejects duplicate session IDs** (never resets counters or replaces an existing session). If
   registration fails, the join fails closed; the backend must not retry the
   same session ID/keys—generate fresh material for a new join attempt.
5. Backend returns to the client over WSS: voice host, UDP port, `session_id`,
   `stream_id`, `c2s_key`, `s2c_key`, protocol version, and keepalive/idle
   parameters. Keys are sent only inside the authenticated TLS/WSS connection
   and are never logged. The backend also announces the active stream-ID -> user
   mapping to clients over WSS and removes it on leave/revocation.
6. Client starts UDP immediately with an **immediate `C2S_KEEPALIVE`** (§4.3) so
   the server learns the address even if the user does not speak yet. The first
   authenticated packet binds the client's UDP address for the session.

### 4.2 Forwarding

- For each accepted `C2S_MEDIA`, the server updates the sender's source address
  only if its counter is newer than any previously authenticated counter for
  that session (§5), then forwards the Opus frame to every other session in the
  voice channel as `S2C_MEDIA`:
  - `stream_id` = the sender session's server-assigned stream ID;
  - `media_seq` and EOS preserved;
  - each recipient packet is independently encrypted with that recipient's
    `s2c_key`, using that recipient session's own `s2c` counter. The server
    maintains a separate send counter per `(session, direction)`. One incoming
    frame therefore consumes a distinct counter for each recipient.
- The server does not send audio back to the sender. Local audio is played
  directly by the client's engine.
- If a recipient's send fails, that recipient packet is dropped; its counter is
  not reused.
- The backend provides the active voice membership and stream mapping; removed/
  revoked sessions stop receiving immediately.

### 4.3 Keepalive, liveness, idle timeout

- **Immediately on join**, before or independently of any media, the client
  sends a `C2S_KEEPALIVE`. It retries quickly (every **250 ms**) until it
  receives and authenticates its first `S2C_KEEPALIVE` reply. After the first
  reply, it sends a keepalive every **5 seconds** while connected.
- If the client receives no first reply within **5 seconds**, or (after path
  establishment) no authenticated keepalive reply for **15 seconds** (three
  missed 5-second intervals), it declares the UDP path failed/voice server
  unreachable, stops considering itself connected, reports the failure, and
  must rejoin via WSS with fresh session/keys/stream ID.
- The server consumes `s2c` counters for keepalive replies and never replies
  with a packet larger than the request. A blocked/unforwarded UDP port or a
  restarted voice server (which lost the session) therefore produces no reply,
  allowing the client to detect it instead of sitting in silence.
- Voice server idle timeout: a session with no authenticated packet for **30
  seconds** is expired and its keys/state deleted (both values configurable).
- Session ends immediately on explicit leave, kick/revoke, idle timeout, control
  channel loss (§4.4), or counter exhaustion. Late UDP packets are dropped
  silently.

### 4.4 Revocation, dropped connections, duplicate registration, restart

- **Single-use keys/sessions**: a `session_id` and its keys/stream ID are
  registered at most once. Re-registering would reset the send counter and
  reuse nonces, breaking AEAD security. The voice server MUST reject duplicate
  `session_id` registrations and must never replace/reset an existing session.
  The backend must never re-register an old session/keys (including after a
  control-channel error or voice-server restart); every join/rejoin generates a
  fresh `session_id`, `stream_id`, and keys.
- **Control channel loss**: the voice server monitors the backend control
  channel/heartbeat. If it is lost or unhealthy for more than about **10
  seconds**, the voice server deletes **all** sessions and keys and stops
  accepting/forwarding UDP packets, because kicks and revocations can no longer
  reach it. After the control channel reconnects, only fresh registrations with
  new session IDs/keys are accepted; old sessions are never resurrected.
- **Voice-server restart**: all sessions/keys are lost; clients detect missing
  keepalive replies and rejoin via WSS, receiving new keys/session ID/stream ID.
  The backend never re-registers old session IDs/keys after a restart.
- **Backend/user WSS drop**: when a user's WSS connection drops, the backend
  grants a grace period of about **30 seconds** before revoking their voice
  session (so a transient WSS reconnect can resume the existing UDP session and
  keep the same stream ID/keys). If the user reconnects WSS within 30 seconds,
  the session resumes and stream mapping is restored. If the grace period
  expires without reconnection, the backend revokes the session with the voice
  server and removes its stream mapping. Explicit leave or kick/revoke is
  immediate, with no grace period.
- On session destruction, keys are zeroized where practical and never logged.
- Counter exhaustion (`2^64 - 1`) makes the session unusable; the client must
  rejoin with fresh keys.

## 5. Replay, reordering and talkspurt timing

Each `(session, direction)` has an independent receive anti-replay window:
- Window width: **1024** counters.
- State: highest accepted counter `H` and a 1024-bit bitmap (or equivalent ring)
  for `H-1023 .. H`; initially `H` is unset.
- On an authenticated packet with counter `c`:
  - if `H` is unset: accept and set `H = c`;
  - if `c > H`: accept and advance the window (shifting the bitmap);
  - if `H - 1023 <= c < H`: accept only if its bit is unset, then set it;
  - otherwise (`c < H - 1023` or duplicate bit): drop as replay/too-old.
- The bitmap is updated **only after** AEAD authentication and payload/rate-limit
  validation succeed.
- The server updates a session's UDP source address only when a packet is
  authenticated and its counter is **strictly newer** than the highest counter
  previously accepted for that session. Reordered/in-window authenticated packets
  are still usable as media, but do not move the address. This prevents a
  replayed/old packet from hijacking the address binding while still allowing
  NAT rebinding on a fresh packet.
- Out-of-order and lost UDP packets are normal: the jitter buffer uses
  `media_seq` for ordering and Opus PLC/FEC for short gaps. Because `media_seq`
  advances on the 20 ms capture clock even during silence, a sequence gap also
  gives the duration of pauses (VAD-gated frames are not sent).
- **Talkspurt boundary / lost EOS**: a talkspurt ends on an EOS frame, or after
  about **200 ms without audio** for that stream (10 frame intervals) if EOS is
  lost or absent. On boundary, the receiver drains received frames up to the
  boundary, fades out/ends the talkspurt, and resets that stream's decoder/
  jitter state. Short gaps are concealed with Opus PLC/FEC; gaps of about 200 ms
  or more are treated as silence/end-of-talkspurt, not filled with PLC.

## 6. Failure cases and required behaviour

| Case | Behaviour |
|---|---|
| Packet shorter than header+tag, longer than valid type size, malformed layout | Drop silently, no reply |
| Unknown version or type, type wrong for direction | Drop silently |
| Unknown, expired or revoked session ID | Drop silently before key lookup/decrypt |
| Duplicate session ID registration | Reject registration; never reset counters/replace session |
| AEAD tag verification failure / wrong key / reflection | Drop silently; no reply or oracle |
| Replay, duplicate, too-old counter, or counter bit already set | Drop silently |
| Invalid flags, non-zero client stream ID, empty/oversized Opus frame (>400 B) | Drop silently after auth |
| Authenticated sender exceeds 60 packets/s token bucket | Drop excess silently, no forward/reply |
| Client address changes (NAT rebind) | Accept only on authenticated newer counter; update binding then |
| Keepalive with non-empty payload / wrong length | Drop silently, no reply |
| Authenticated keepalive | Reply with `S2C_KEEPALIVE` <= request size (42 B), using s2c key/counter |
| No keepalive reply: first reply >5 s or established >15 s | Client declares UDP path failed; rejoin via WSS with fresh keys/session/stream |
| Counter exhausted | Sender stops; client must rejoin with new keys |
| Backend rejects join or version mismatch | Clear error over WSS; no UDP session created |
| Control channel registration fails | Join fails; never retry same session ID/keys; existing sessions unaffected |
| Voice server loses backend control channel >~10 s | Delete all sessions/keys, stop accepting/forwarding UDP; fresh registration required after reconnect |
| Backend/user WSS connection drops | ~30 s grace to resume; after expiry revoke session and stream mapping |
| Backend or voice server restarts | Sessions lost; clients rejoin over WSS; never reuse old keys/session IDs; late UDP dropped |
| Session idle/no authenticated packet for 30 s | Voice server deletes session and keys; packets dropped |
| Lost EOS | End talkspurt after ~200 ms without audio |
| Oversized Opus frame | Drop packet; no fragmentation/reassembly |
| Flood of invalid packets | Drop cheaply; rate-limit logs (no payload/keys); optional per-source CPU limiting, never a reply |
| UDP fragmentation | Avoided by small packet cap (v1 max 459 bytes); no IP fragment reassembly assumptions |

## 7. Configurable tunables and status

- **Resolved in M2:** AEAD crate is RustCrypto `chacha20poly1305` 0.11.0
  (IETF ChaCha20-Poly1305, `alloc` + `zeroize` features, no defaults) with
  `getrandom` 0.4.4 for CSPRNG material; private control-channel v1 is
  specified in section 8 and implemented in `voice-server`/`voice-protocol`.
- **Defaults (configurable):** keepalive retry 250 ms, keepalive interval 5 s,
  failure thresholds 5 s first reply / 15 s established, voice session idle
  timeout 30 s (`VOICE_SESSION_IDLE_MS`), control-channel timeout 10 s
  (`VOICE_CONTROL_TIMEOUT_MS`), packet-rate token bucket 60 pkt/s burst 60
  (`VOICE_RATE_LIMIT_PPS`/`VOICE_RATE_LIMIT_BURST`), max Opus frame 400 B,
  WSS drop grace 30 s (backend policy, M3).
- **M3 backend implemented:** Node backend control client
  (`apps/server/src/control-client.ts`) and WSS join/revocation/stream-mapping
  flow live in the backend; verified against the real Rust voice-server in
  `apps/server/test/voice-rust.test.ts`. UEFI is not a supported target;
  `r-efi` exists only transitively in the all-target Cargo Vet graph for
  `getrandom`.

## 8. Private backend <-> voice-server control channel v1

Implemented in M2 by `crates/voice-protocol/src/control.rs` and
`voice-server`; the M3 Node backend must implement the same wire format using
Node built-in `node:crypto`.

### 8.1 Transport and token

- Private TCP only; the voice server listens on `0.0.0.0:VOICE_CONTROL_PORT`
  (default 40001), never published in Compose. The backend connects to
  `VOICE_CONTROL_HOST:VOICE_CONTROL_PORT`.
- `VOICE_CONTROL_TOKEN` must be **128 hex characters = 64 random bytes**
  (`openssl rand -hex 64`), never logged. The first 32 bytes are the
  client->server key; the second 32 bytes are the server->client key. Invalid
  or all-zero halves fail startup; the shared secret is never sent on the wire.
- Maximum 8 in-progress unauthenticated connections; handshake must complete
  within 5 s. The server accepts a new control connection as active only after
  its first authenticated control frame; at that point it clears all existing
  sessions and invalidates the previous control connection (fresh
  registrations with fresh session IDs/keys are required; old sessions are
  never resurrected). An unauthenticated or failed handshake/frame closes that
  connection without affecting the current active control channel/sessions.
- If no authenticated control frame arrives for `VOICE_CONTROL_TIMEOUT_MS`
  (default 10 s), the server clears all sessions/keys, marks the control
  channel inactive, and drops all UDP packets until a new control connection
  authenticates and registers fresh sessions.

### 8.2 Handshake

All multi-byte integers are unsigned big-endian. Both hello messages are
exactly 24 bytes:

| Offset | Size | Field |
|---:|---:|---|
| 0 | 4 | ASCII magic `ROGC` |
| 4 | 1 | version `1` |
| 5 | 3 | reserved, must be `00 00 00` |
| 8 | 16 | random bytes (CSPRNG) |

1. Backend connects and sends `client_hello` (16 random bytes).
2. Voice server validates magic/version/reserved, generates 16 random bytes,
   and replies with `server_hello` (same layout).
3. Both sides compute the 8-byte connection prefix as the XOR of the first 8
   random bytes of the client hello and the first 8 random bytes of the server
   hello. Mismatched magic/version/reserved or a malformed hello closes the
   connection without affecting existing sessions.

### 8.3 Encrypted frames

After the handshake, each frame is:

```
+----------+----------------+---------------------------+----------+
| body_len | header (10 B)  | ciphertext (plaintext)     | tag (16 B)|
| u16 BE   | AAD            | ChaCha20-Poly1305 output    |          |
+----------+----------------+---------------------------+----------+
```

- `body_len` = `10 + plaintext_len + 16`; maximum plaintext 1024 bytes
  (maximum body 1050 bytes). Frame length mismatches/oversized frames close the
  control connection without a reply.
- Header (authenticated as AEAD associated data): byte 0 = version `1`; bytes
  1..4 = reserved `0`; bytes 4..8 = counter u32 BE; bytes 8..10 = plaintext
  length u16 BE.
- Per-direction key from the token; nonce is 12 bytes:
  `connection_prefix(8) || counter_be_u32(4)`.
- Each direction has its own counter starting at `1`, incremented for every
  encryption attempt; frames are expected in strict order (counter must equal
  the next expected counter, otherwise close the connection). Counter
  exhaustion closes the connection and requires a new connection/session.
- Authentication failure, bad message length, unknown message tag, or sequence
  mismatch closes the control connection with no error frame. No replay window
  beyond strict ordering is needed on reliable TCP; a new TCP connection gets a
  fresh random handshake prefix and starts counters at 1.

### 8.4 Application messages (inside ciphertext)

All messages begin with a 1-byte tag; unrecognized tags/lengths/trailing bytes
are invalid.

| Tag | Message | Exact plaintext length | Fields |
|---:|---|---:|---|
| 1 | `Register` | 101 | `u32 request_id`, `16-byte session_id`, `u64 stream_id`, `u64 user_id`, `32-byte c2s_key`, `32-byte s2c_key` |
| 2 | `RegisterResult` | 7 | `u32 request_id`, `u8 accepted` (0/1), `u8 reason` |
| 3 | `Revoke` | 21 | `u32 request_id`, `16-byte session_id` |
| 4 | `RevokeResult` | 6 | `u32 request_id`, `u8 removed` (0/1) |
| 5 | `Ping` | 9 | `u64 nonce` |
| 6 | `Pong` | 9 | `u64 nonce` |
| 7 | `Error` | 2 | `u8 code` |

`RegisterResult.reason` values: `0=None`, `1=DuplicateSessionId`,
`2=InvalidRegistration`, `3=StreamIdInUse`, `4=InternalError`. The server
rejects registration if `session_id` is already active (never replaces/resets
it), if `stream_id` is zero/in use, if `session_id` is all-zero, or if either
key half is all-zero. `Ping`/`Pong` are the heartbeat (backend should send a
`Ping` at least every 2 s; the server replies with `Pong` echoing the nonce).
`Revoke` removes a session immediately and returns whether it existed.
