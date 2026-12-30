# roger desktop app

Tauri 2 + React + TypeScript desktop client for roger.

## Development

From the repository root:

```sh
npm ci --ignore-scripts
npm run tauri --workspace @roger/desktop -- dev
```

The Vite dev server listens on `http://localhost:5173`; `src-tauri/tauri.conf.json`
points the window at it and applies the separate development CSP. On Linux this
requires the Tauri prerequisites (`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`,
`librsvg2-dev`, `libxdo-dev`, `libssl-dev`, `patchelf`; CI installs them).

Frontend-only checks:

```sh
npm run typecheck
npm test
npm run build --workspace @roger/desktop
```

## Build and release

```sh
# current platform (bundles may need extra Linux tooling such as librsvg2)
npm run tauri --workspace @roger/desktop -- build

# Windows NSIS installer (run on Windows; used by the release workflow)
npm run build:windows --workspace @roger/desktop
```

Pushing a tag named `vX.Y.Z` runs `.github/workflows/release.yml`, which verifies
that the tag matches `package.json`, `apps/desktop/package.json` and
`apps/desktop/src-tauri/tauri.conf.json`, builds the Windows NSIS installer and
raw `roger.exe`, generates a changelog from commits since the previous tag, and
publishes a GitHub release. The desktop `Cargo.toml` version must also be
updated when bumping the version.

## Security model

- **Identity**: the Ed25519 private key is generated/imported and kept in Rust in
  the app-data directory (`identity.key`, raw 32-byte seed). On Unix it is written
  with mode `0600`; on Windows it inherits the user profile ACL. The private key
  never enters the webview except when the user explicitly clicks "Back up
  identity", which displays the hex key for offline backup. Signing uses
  domain-separated challenge payloads matching the backend.
- **Session token**: the bearer token from login/registration is kept in
  JavaScript memory only. It is never persisted; restarting the app requires
  signing in again with the Ed25519 identity.
- **Settings**: non-secret preferences (server URL, last channel, device IDs,
  per-user volumes) live in `settings.json` under the app-data directory; all
  IPC arguments are validated in Rust.
- **Webview**: strict production CSP (`script-src 'self'`, `style-src 'self'`,
  `connect-src 'self' ipc: http://ipc.localhost https: wss:`, no object/frame/
  form/base), minimal Tauri capability (`core:default` only), no remote scripts or
  pages, no HTML injection (`dangerouslySetInnerHTML` is never used). Message
  links are rendered as text plus http/https anchors; opening uses a direct OS
  opener command (`xdg-open`, `rundll32 url.dll,FileProtocolHandler`, or `open`)
  with scheme/character validation and no opener plugin dependency.
- **TLS**: the client connects via the operator's HTTPS/WSS reverse proxy and
  uses the OS trust store; certificate verification is never disabled. For
  local development only, plain `http://localhost` / `http://127.0.0.1`
  (and matching `ws://`) is allowed to connect directly to the backend; remote
  HTTP URLs are rejected. The backend HTTP port must not be exposed to
  untrusted networks.
- **CORS**: the backend allows only exact Tauri/dev origins (`tauri://localhost`,
  `http://tauri.localhost`, `https://tauri.localhost`,
  `http://localhost:5173`, `http://127.0.0.1:5173`) without wildcard or
  credentials.

## Voice controls (M4)

- Join/leave voice over WSS with backend-issued credentials passed to the Rust
  voice engine through validated Tauri commands.
- Mute, deafen, per-user volume, local/remote speaking indicators, input/output
  device selection while connected, and automatic recovery when a device
  disappears (tries the preferred device again, then falls back to the default
  device and reports the change to the UI).
- Audio samples never cross Tauri IPC; only commands, state, and throttled
  level/speaking events do. Audio callbacks remain allocation-free and lock-free.
- Push-to-talk, VAD, noise suppression, and echo cancellation are deferred (PTT
  was explicitly deferred by the user; VAD/noise/AEC are M5).
