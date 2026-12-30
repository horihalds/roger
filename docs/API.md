# Backend HTTP and WebSocket API — v1

The backend serves HTTP/WS on a private port; operators must put an HTTPS/WSS
reverse proxy (Caddy) in front and never expose the backend HTTP port to
untrusted networks. JSON bodies are UTF-8 with
`Content-Type: application/json`. IDs (`user`, `channel`, `message`, invite)
are decimal strings; `streamId` is also a decimal string because it is a u64.
All responses set `X-Content-Type-Options: nosniff` and `Cache-Control:
no-store`. Errors use `{ "error": { "code": "...", "message": "..." } }`.

`API_VERSION` and `VOICE_PROTOCOL_VERSION` are exported from
`packages/protocol`. Health: `GET /healthz`.

## Authentication (Ed25519 + optional server password)

Users never send passwords. A client holds an Ed25519 keypair; the server stores
only the raw 32-byte public key (64 hex characters). Registration is invite-only
and binds one name to one identity. Names are unique case-insensitively. If the
server operator sets `SERVER_PASSWORD`, login and registration must also send
`serverPassword`.

Authentication is two-step challenge-response; challenges are single-use,
expire after 60 s, and are consumed even on a failed attempt. Signed payloads
are domain-separated:

- login: `"roger-auth-v1\0login\0" || 32-byte challenge`
- register: `"roger-auth-v1\0register\0" || 32-byte challenge`

Public keys and signatures are hex (`64` and `128` characters). Session and
invite tokens are 32 random bytes encoded as 43-character base64url; only their
SHA-256 hashes are stored. Session tokens last 30 days and can be revoked.

| Method & path | Body | Result |
|---|---|---|
| `POST /api/v1/auth/register/challenge` | `{publicKey, name}` | `{challengeId, challenge, expiresAt}` |
| `POST /api/v1/auth/register` | `{challengeId, invite, signature, serverPassword?}` | `201 {token, expiresAt, user}` |
| `POST /api/v1/auth/login/challenge` | `{publicKey}` | `{challengeId, challenge, expiresAt}` |
| `POST /api/v1/auth/login` | `{challengeId, signature, serverPassword?}` | `{token, expiresAt, user}` |
| `POST /api/v1/auth/logout` | bearer token | `{ok:true}`; revokes session and leaves voice |
| `GET /api/v1/me` | bearer token | `{user}` |

First admin is created server-side:

```
DATABASE_URL=... node apps/server/src/admin-cli.ts create-admin \
  --name admin --public-key <64-hex-raw-ed25519-public-key>
```

## Invites (admin only)

`POST /api/v1/invites` with optional `{expiresInSeconds}` (60..2592000, default
7 days) returns `201 {id, token, expiresAt}`. The token is shown once.

## Channels and messages

All routes require `Authorization: Bearer <token>`. Channel create/rename/delete
requires the `admin` role. Any authenticated user can read channels/history and
send messages; users delete their own messages and admins delete any.

| Method & path | Body / query | Result |
|---|---|---|
| `GET /api/v1/channels` | — | `{channels}` |
| `POST /api/v1/channels` | `{name}` | `201 {channel}` |
| `PATCH /api/v1/channels/:id` | `{name}` | `{channel}` |
| `DELETE /api/v1/channels/:id` | — | `{channelId}` (messages cascade) |
| `GET /api/v1/channels/:id/messages` | `?before=`, `?after=`, `?limit=` (1..100, default 50) | `{messages}` ascending by id |
| `POST /api/v1/channels/:id/messages` | `{clientId, content}` | `201 {message, duplicate:false}` or `200` on retry |
| `DELETE /api/v1/messages/:id` | — | `{messageId, channelId}` |

`clientId` is 1..64 characters `[A-Za-z0-9._:-]+`. Sends are idempotent per
`(channel, author, clientId)`: a retry returns the original message with
`duplicate:true` and does not rebroadcast it. `content` is 1..4000 Unicode code
points, must not be all whitespace, and must not contain NUL. Channels are 1..64
ASCII characters (`[A-Za-z0-9][A-Za-z0-9 _.-]*`), unique case-insensitively.

## WebSocket `/ws`

Connect via WSS and send `auth` as the **first message**; tokens in the URL are
never read. Unauthenticated connections time out after 5 seconds. The auth
message checks both `apiVersion` and `voiceProtocolVersion`; mismatches return
an error event and close with code `4002`.

Client messages:

- `{type:"auth", apiVersion, voiceProtocolVersion, token}`
- `{type:"ping", requestId?}` -> `{type:"pong", requestId?}`
- `{type:"send_message", requestId, channelId, clientId, content}` ->
  `message_ack` to sender, `message_created` broadcast
- `{type:"delete_message", requestId, messageId}` -> `delete_ack`, broadcast
  `message_deleted`
- `{type:"join_voice", requestId}` -> `voice_joined {voice, streams}` and
  broadcast `voice_stream_added`
- `{type:"leave_voice", requestId}` -> `voice_left` and broadcast
  `voice_stream_removed`

On successful auth the server sends `ready` with `user`, `channels`, and
`voice: {streams, self}`. `self` contains the user's active voice credentials if
they reconnect within the grace period. Voice credentials include UDP host/port,
16-byte session ID, u64 stream ID, c2s/s2c keys, protocol version, and keepalive
parameters. A WSS drop keeps the voice session for `VOICE_WSS_GRACE_MS` (default
30 s); reconnecting restores `self` and the stream mapping, otherwise the session
is revoked and `voice_stream_removed` is broadcast. Explicit leave/logout
revokes immediately. Replacing an existing session always generates fresh
session ID, stream ID, and keys.

Server events: `ready`, `error`, `pong`, `message_ack`, `delete_ack`,
`message_created`, `message_deleted`, `channel_created`, `channel_renamed`,
`channel_deleted`, `voice_joined`, `voice_left`, `voice_stream_added`,
`voice_stream_removed`, `voice_reset` (control reconnect cleared all voice
sessions). Unknown/malformed messages return `error`; flooding closes with code
`4008`. Binary frames close with `1003`.

## Trusted proxies and rate limits

Forwarded headers (`X-Forwarded-For`, `-Proto`, `-Host`) are honored only when
the TCP peer is in `TRUSTED_PROXIES` (IPs/CIDRs parsed with `node:net`
`BlockList`). In a chain, the rightmost non-trusted address is the client;
malformed chains fall back to the connecting proxy. The `Host` header is never
trusted. Login challenge/login is limited to 20 requests/60 s per resolved client
IP; registration challenge/redemption is limited to 30 requests/60 s per
resolved client IP. Excess requests get `429 rate_limited` with `Retry-After`.

## Desktop CORS

The backend accepts browser requests only from exact desktop/dev origins:
`tauri://localhost`, `http://tauri.localhost`, `https://tauri.localhost`,
`http://localhost:5173`, and `http://127.0.0.1:5173`. Matching requests receive
`Access-Control-Allow-Origin: <origin>`, `Vary: Origin`, and allow/headers/methods
for bearer-authenticated JSON requests. No wildcard (`*`), credentials/cookies,
or arbitrary origins are allowed. `OPTIONS` preflight requests return `204`.
