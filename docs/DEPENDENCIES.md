# Dependencies

Versions and advisories were checked 2026-12-30 against crates.io/npm, the
RustSec advisory DB, and OSV. Advisory DB was fetched with user permission into
`/workspace/.cargo/advisory-db` (`CARGO_HOME`).

## M0 (installed in scaffold)

### npm dev dependencies

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `typescript` | `7.1.2` | TypeScript typechecker (`tsc --noEmit`) | Node type stripping only erases types; no built-in typechecker | Active (current latest) | Apache-2.0 | Ships prebuilt platform compiler binaries via 21 platform packages; no unsafe code written by us | 21 platform packages declared in lockfile (only matching platform installed at runtime), 0 further |
| `@types/node` | `26.6.12` | Node 26 LTS API type definitions | Needed for Node built-ins | Active (current) | MIT | None (declarations) | 1 (`undici-types` ~8.9) |

`npm install --ignore-scripts` / `npm ci --ignore-scripts` were run; `npm audit`
reports 0 vulnerabilities. No install scripts allowed.

### CI actions (pinned by commit SHA in `.github/workflows/ci.yml`)

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `actions/checkout` | `v7.0.1` (`3d3c42e5aac5ba805825da76410c181273ba90b1`) | Checkout repo | Hosted runner step | Official GitHub action | MIT | Action runtime | 0 project deps |
| `actions/setup-node` | `v7.2.0` (`8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce`) | Install Node 26.15.1 | Runner Node may differ | Official GitHub action | MIT | Action runtime | 0 project deps |

Rust toolchain and audit tools are installed in CI via `rustup` and `cargo
install` steps (no third-party CI actions). `cargo udeps` is removed from gates
per user instruction; Windows testing is skipped.

### Container base images (pinned by digest in `Containerfile` / `docker-compose.yml`)

| Image | Digest | Used for | License/purpose |
|---|---|---|---|
| `docker.io/library/rust:1.100.1-trixie` | `sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f` | build stage for `voice-server` | Rust 1.100.1 builder |
| `docker.io/library/node:26.15.1-trixie-slim` | `sha256:a74d637856659a6f5bb7e8e815a0c9c0be1901711ae0d0279c1e8a53e8d0c27e` | Node build stage and backend runtime | Node 26 LTS; runtime also installs `openssl` via apt |
| `docker.io/library/debian:trixie-slim` | `sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979` | voice-server runtime | minimal non-root runtime |
| `docker.io/library/postgres:17.12-trixie` | `sha256:00bac32e99d4924150fa2a55aa5ae7ef0cea493b04f9484af55219ca20152a57` | PostgreSQL service | PostgreSQL 17.12 |

These image choices/digests were added during M0 scaffolding and should be
confirmed with the dependency sign-off (digest-pinned; no floating tags).

## M1 (approved by user, installed in M1)

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `cpal` | `0.18.2` | Cross-platform audio device enumeration, capture, playback | Stdlib has no OS audio APIs; own backends large/error-prone | Active (updated 2026-08-16) | Apache-2.0 | FFI/unsafe to OS audio APIs; native ALSA/PipeWire/PulseAudio/WASAPI libs | Resolved lockfile has 152 crates total across all targets (including platform-specific ones); Linux uses ALSA+PipeWire+PulseAudio features |
| `opus` | `0.4.0` | Safe libopus Opus encode/decode | Opus codec must not be written in-house | Active (updated 2026-08-23) | MIT/Apache-2.0 | Native C build via `opusic-sys`; unsafe FFI inside wrapper; app uses safe API | Direct dependency of `voice-engine`; pulls `opusic-sys` 0.7.9 (bundled); requires cmake + C compiler at build |
| `opusic-sys` | `0.7.9` (default `bundled`) | FFI bindings and bundled libopus C sources required by `opus` | Low-level FFI for libopus; not a direct dependency of our crate but explicitly approved as part of the `opus` 0.4.0 dependency | Active (updated 2026-11-29) | BSD-3-Clause (bundled libopus BSD-3-Clause) | Native C build via cmake/cc; unsafe FFI bindings; app code uses safe `opus` API | Direct dependency of `opus`; pulls cmake/cc/build tooling; requires cmake + C compiler |
| `rubato` | `5.2.0` (`default-features = false`) | Streaming resampling at device boundary (hardware rate <-> 48 kHz) | High-quality low-latency resampling nontrivial | Active (updated 2026-12-28) | MIT OR Apache-2.0 | Pure Rust, internal SIMD `unsafe`; no native C/build tools | Direct dependency of `voice-engine`; uses polynomial `Async` resampler only |

Rejected/deferred:
- `audiopus`/`audiopus_sys`: rejected due **RUSTSEC-2026-0150** (unmaintained,
  CMake 4 incompatibility, no patch).
- `nnnoiseless` 0.5.2: deferred to M5 (`default-features=false`; BSD-3-Clause).
- Echo cancellation (`webrtc-audio-processing` non-standard license; `speexdsp`
  stale): evaluate in M5.
- `clap`/`anyhow`/`thiserror`: omitted for M1; `std::env` + std errors suffice.
- Backend `ws`, `pg`: proposed/added in M3 below; Argon2id not needed because authentication changed to Ed25519 (Node built-in `node:crypto`); control-channel AEAD uses Node built-in ChaCha20-Poly1305.

### Direct dependency checklist (checked 2026-12-30)

| Manifest / source | Direct dependency | Entry / approval status |
|---|---|---|
| `crates/voice-engine/Cargo.toml` | `cpal = "=0.18.2"` (Linux features `pipewire`,`pulseaudio`; non-Linux default-features=false) | Approved M1 entry above |
| `crates/voice-engine/Cargo.toml` | `opus = "=0.4.0"` | Approved M1 entry above |
| `crates/voice-engine/Cargo.toml` (via `opus`) | `opusic-sys = "0.7.9"` | Approved M1 entry above (explicit) |
| `crates/voice-engine/Cargo.toml` | `rubato = "=5.2.0"` (default-features=false) | Approved M1 entry above |
| `crates/voice-cli/Cargo.toml` | `voice-engine` (workspace path dependency) | Internal workspace crate, not an external dependency |
| root `package.json` devDependencies | `typescript = "7.1.2"`, `@types/node = "26.6.12"` | Approved/installed M0 entries above |
| `apps/server/package.json`, `packages/protocol/package.json` | none | No external npm deps |
| `.github/workflows/ci.yml` | `actions/checkout` v7.0.1, `actions/setup-node` v7.2.0 | Pinned by commit SHA in M0 CI section above; used in CI |
| `Containerfile` / `docker-compose.yml` | rust/node/debian/postgres image digests | Pinned in M0 image table above; note M0 text still says "should be confirmed" — flag for explicit image approval if desired |
| `crates/voice-protocol`, `voice-server`, `voice-cli` (non-path) | none | No external crate deps |

## M2 (approved Option A and added 2026-12-30)

User approved Option A: RustCrypto `chacha20poly1305` for IETF
ChaCha20-Poly1305 and `getrandom` for CSPRNG material, plus the approved
private control channel design. Exact versions were fetched/inspected before
pinning.

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `chacha20poly1305` | `0.11.0` (`default-features=false`, features `alloc`,`zeroize`) | RFC 8439 ChaCha20-Poly1305 AEAD for voice UDP and control frames | No AEAD primitive in stdlib; never implement crypto in-house | Active RustCrypto AEADs | Apache-2.0 OR MIT | Pure Rust, 0 unsafe in crate source; pulls SIMD/poly1305/cipher abstraction crates | 15 additional locked crates including the transitive deps below (17 new total including this and getrandom); `aead`, `chacha20`, `cipher`, `poly1305`, `zeroize`, etc. |
| `getrandom` | `0.4.4` | OS CSPRNG for session IDs, stream IDs, keys, handshake nonces/prefixes | std has no CSPRNG API | Active rust-random | MIT OR Apache-2.0 | OS FFI/unsafe backends; Linux getrandom/dlsym + `/dev/urandom` fallback, Windows ProcessPrng raw-dylib; build.rs env-only | `cfg-if`, `libc`; target-only `r-efi` (UEFI, unsupported target) |
| `aead` | `0.6.1` | AEAD traits (transitive) | needed by chacha20poly1305 | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, 0 unsafe | `crypto-common`, `inout` |
| `block-buffer` | `0.12.3` | Block buffer utility (transitive) | needed by cipher | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, internal unsafe | `hybrid-array` |
| `chacha20` | `0.10.2` | ChaCha20 stream cipher backend (transitive) | needed by chacha20poly1305 | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, runtime SIMD backends with unsafe | `cfg-if`, `cipher`, `cpufeatures`, `zeroize` |
| `cipher` | `0.5.3` | Cipher traits (transitive) | needed by chacha20/poly1305 | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, 0 unsafe | `block-buffer`, `crypto-common`, `inout` |
| `cmov` | `0.5.4` | Constant-time conditional move (transitive) | needed by ctutils | Active RustCrypto | Apache-2.0 OR MIT | pure Rust, arch intrinsics/fallback unsafe | none |
| `cpufeatures` | `0.3.2` | Runtime CPU feature detection (transitive) | needed by chacha20/poly1305 SIMD dispatch | Active RustCrypto | MIT OR Apache-2.0 | 8 unsafe CPUID/getauxval probes; build.rs runs `$RUSTC --print target-features` and writes a cfg file (no network) | `libc` |
| `crypto-common` | `0.2.2` | Common crypto traits (transitive) | needed by aead/cipher | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, 0 unsafe | `hybrid-array` |
| `ctutils` | `0.4.9` | Constant-time utilities (transitive) | needed by universal-hash | Active RustCrypto | Apache-2.0 OR MIT | pure Rust, 1 unsafe occurrence | `cmov` |
| `hybrid-array` | `0.4.16` | Typenum/const-generic array types (transitive) | needed by aead/inout | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, internal unsafe | `typenum` |
| `inout` | `0.2.6` | In-place/buffer reference types (transitive) | needed by aead/cipher | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, internal unsafe | `hybrid-array` |
| `poly1305` | `0.9.1` | Poly1305 MAC backend (transitive) | needed by chacha20poly1305 | Active RustCrypto | Apache-2.0 OR MIT | pure Rust, runtime AVX2/soft backends with unsafe | `cpufeatures`, `universal-hash` |
| `r-efi` | `7.2.0` | UEFI bindings, pulled only for UEFI target by getrandom (unsupported target) | required by getrandom target graph | Active r-efi | MIT OR Apache-2.0 OR LGPL-2.1-or-later | UEFI FFI declarations, 356 unsafe pattern occurrences; not built for Linux/Windows | none |
| `typenum` | `1.20.1` | Type-level numbers (transitive) | needed by hybrid-array | Active | MIT OR Apache-2.0 | pure Rust, 0 unsafe | none |
| `universal-hash` | `0.6.1` | Universal hash traits (transitive) | needed by poly1305 | Active RustCrypto | MIT OR Apache-2.0 | pure Rust, 0 unsafe | `crypto-common`, `ctutils` |
| `zeroize` | `1.9.2` | Secure zeroization for key storage (transitive, enabled feature) | needed to clear key storage on drop | Active RustCrypto | Apache-2.0 OR MIT | pure Rust, barrier/asm and internal unsafe | none |

**M2 direct dependency checklist (added 2026-12-30):**

| Manifest | Direct dependency | Status |
|---|---|---|
| `crates/voice-protocol/Cargo.toml` | `chacha20poly1305 = "=0.11.0"` (`default-features=false`, `alloc`,`zeroize`) | Approved Option A; added |
| `crates/voice-protocol/Cargo.toml` | `getrandom = "=0.4.4"` | Approved Option A; added |
| `crates/voice-engine/Cargo.toml` | `voice-protocol` (workspace path) | Internal workspace dependency added for client transport/crypto |
| `crates/voice-server/Cargo.toml` | `voice-protocol` (workspace path) | Internal workspace dependency added for control/UDP protocol |

**M2 vet records:** 17 new version-specific exemptions applied (no publisher
trust added); see `docs/VET_M2_REVIEW.md` for per-crate provenance, targeted
review, residual risks and conditions (including unsupported UEFI target
`r-efi`). `cargo vet --locked` now reports `Vetting Succeeded (95 fully audited,
70 exempted)`.

Advisories (2026-12-30):
- RustSec DB: no advisories matching proposed crates or resolved trees.
- OSV: 0 vulnerabilities for `cpal`, `opus`, `opusic-sys`, `rubato`,
  `nnnoiseless`, `typescript`, `@types/node`.
- `npm audit`: 0 vulnerabilities in installed M0 tree.
- M1 `cargo audit`: 0 vulnerabilities in 152 locked crate dependencies.
- M2 `cargo audit --no-fetch` after crypto deps: exit 0, 0 vulnerabilities in 169 locked dependencies (offline RustSec snapshot; not proof of absence of vulnerabilities). `cargo deny --offline check` passes for the Linux target graph; `r-efi` license option is dual/triple-licensed (MIT/Apache/LGPL-2.1-or-later).
- M1 `cargo deny check`: passes after adding `Apache-2.0 WITH LLVM-exception`
  (needed by `target-lexicon`, pulled in by PipeWire build deps).
- M1 `cargo vet --locked`: **passes** (`Vetting Succeeded (95 fully audited,
  53 exempted)`). Six peer audit sets imported (`mozilla`, `google`,
  `bytecode-alliance`, `embark-studios`, `isrg`, `zcash`); baseline 121
  unvetted resolved into 68 Group A publisher-trust versions (62 wildcard
  audits + 68 publisher records), 5 Group B exemptions, and 48 Group C
  exemptions (14 unconditional + 34 documented residual-risk/conditional).
  `opusic-sys@0.7.9` received a scoped local assessment/risk acceptance
  (hardening flags, static-archive imports, upstream ASan/UBSan tests and
  fuzz harness); its exemption is an accepted risk, not a full C audit or
  authoritative online CVE verification. `Cargo.toml`/`Cargo.lock` unchanged.
  Details, provenance verification, conditions, commands and limitations:
  `docs/VET_COMPLETION.md`, `docs/VET_GROUP_C_REVIEW.md`, `docs/VET_REVIEW.md`.


## M3 (added 2026-12-30)

Authentication changed per user direction to Ed25519 identity keys plus an
optional server password, so no Argon2/password-hashing package is used. Node
26's built-in `node:crypto` provides Ed25519 (`generateKeyPairSync`/`sign`/
`verify`), ChaCha20-Poly1305 for the private control channel, SHA-256 token
hashing, and CSPRNG bytes. Only the expected backend packages were added.

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `ws` | `8.23.4` | WebSocket server (WSS) | Node stdlib has no WebSocket server; implementing RFC 6455 framing/UTF-8/close/ping securely in-house is riskier | Active (latest 8.x) | MIT | Pure JS; optional native accelerators (`bufferutil`, `utf-8-validate`) are NOT installed/used; install scripts disabled | 0 runtime dependencies |
| `pg` | `8.23.1` | PostgreSQL client, parameterized queries, pooling | Node stdlib has no PostgreSQL driver | Active (latest 8.x) | MIT | Pure JS (no native bindings); optional `pg-cloudflare` socket shim unused in Node | 13 additional locked packages: `pg-cloudflare` 1.4.1 (MIT), `pg-connection-string` 2.14.1 (MIT), `pg-int8` 1.0.1 (ISC), `pg-pool` 3.14.0 (MIT), `pg-protocol` 1.16.1 (MIT), `pg-types` 2.2.0 (MIT), `pgpass` 1.0.5 (MIT), `postgres-array` 2.0.0 (MIT), `postgres-bytea` 1.0.1 (MIT), `postgres-date` 1.0.7 (MIT), `postgres-interval` 1.2.0 (MIT), `split2` 4.2.0 (ISC), `xtend` 4.0.2 (MIT) |
| `@types/ws` | `8.18.2` | Dev-only TypeScript declarations for `ws` | Needed for `tsc --noEmit` | Active | MIT | None (declarations) | depends on existing `@types/node` |
| `@types/pg` | `8.23.1` | Dev-only TypeScript declarations for `pg` | Needed for `tsc --noEmit` | Active | MIT | None (declarations) | `@types/node`, `pg-protocol`, `pg-types` (already present) |

Installed with `npm install --save-exact --ignore-scripts`; `server` depends on
`ws`/`pg` exact versions, root devDependencies pin `@types/ws`/`@types/pg`.
`package-lock.json` includes 17 new packages total (15 runtime + 2 dev type
packages). `npm audit --offline` reports 0 vulnerabilities in the installed
tree. Node's built-in `crypto.argon2` remains available but is intentionally
unused for authentication.

**M3 direct dependency checklist:**

| Manifest | Direct dependency | Status |
|---|---|---|
| `apps/server/package.json` | `ws = "8.23.4"` | Added M3 |
| `apps/server/package.json` | `pg = "8.23.1"` | Added M3 |
| root `package.json` devDependencies | `@types/ws = "8.18.2"`, `@types/pg = "8.23.1"` | Added M3 |
| `apps/server/src/*` | `node:crypto` (Ed25519, ChaCha20-Poly1305, SHA-256, CSPRNG), `node:net`, `node:https`, `node:fs`, `node:child_process` | Node built-ins, no package |

## M4 (desktop, added 2026-12-30)

User approved React + Vite + TypeScript frontend, Tauri 2, a direct OS opener
(no plugin), local 0600 file identity storage (no keyring dependency), narrow
CORS, and no VAD/PTT/noise/echo implementation in M4. Versions were inspected
from npm/crates.io before pinning.

### npm dependencies (`apps/desktop`)

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `react` | `19.3.1` | UI rendering | No stdlib UI framework; React is the approved UI stack | Active | MIT | None | `scheduler` 0.28.0 (MIT) via react-dom |
| `react-dom` | `19.3.1` | DOM renderer for React | Required by React web UI | Active | MIT | None | `scheduler` 0.28.0 |
| `@tauri-apps/api` | `2.13.0` | Tauri v2 JS invoke/event API | Required client-side Tauri API | Active | Apache-2.0 OR MIT | None | 0 runtime deps |
| `@tauri-apps/cli` (dev) | `2.13.1` | Tauri dev/build/bundle CLI | Required for Tauri builds | Active | Apache-2.0 OR MIT | Ships platform-specific Rust CLI binaries via optional npm packages; no install scripts | Optional platform CLI packages (`@tauri-apps/cli-*`), not all installed |
| `vite` (dev) | `8.4.6` | Frontend dev server/production bundler | Standard approved build tool; no stdlib bundler | Active | MIT | Pulls optional native Rolldown/Oxc platform binaries (`@rolldown/binding-*`, MIT) installed as optional npm packages; install scripts disabled | `rolldown` 1.6.0, `@rolldown/pluginutils` 1.1.2, `@oxc-project/types` 0.164.0, plus optional platform bindings |
| `@vitejs/plugin-react` (dev) | `6.4.0` | React JSX transformation for Vite | Needed for React/Vite build | Active | MIT | Uses optional Oxc transform packages through Vite | Shares Vite/Rolldown tree |
| `@types/react` (dev) | `19.3.4` | React TypeScript declarations | Needed for `tsc --noEmit` | Active | MIT | None | 0 |
| `@types/react-dom` (dev) | `19.3.0` | React DOM TypeScript declarations | Needed for `tsc --noEmit` | Active | MIT | None | 0 |
| `@types/node` (dev) | `26.6.12` | Node type declarations (already M0) | Test/config typing | Active | MIT | None | already present |
| `typescript` (dev) | `7.1.2` | Typechecker (already M0) | Already approved/installed | Active | Apache-2.0 | Platform compiler binary (already M0) | already present |

`npm install --ignore-scripts` added 26 packages in the workspace install; the
lockfile has 106 `node_modules/` entries including optional platform binaries for
Rolldown/Oxc and the Tauri CLI. `npm audit --offline` reports 0 vulnerabilities.
No install scripts were run.

### Rust dependencies (`apps/desktop/src-tauri`)

| Name | Version | Purpose | Why not stdlib/own | Maintenance | License | Native/unsafe | Transitive deps |
|---|---|---|---|---|---|---|---|
| `tauri` | `=2.13.1` (default features) | Desktop shell/window/IPC/asset protocol | Desktop webview shell required by architecture; writing native WebView2/WebKitGTK wrappers in-house is not reasonable | Active (requires Rust >=1.92; workspace uses 1.100.1) | Apache-2.0 OR MIT | Native FFI to GTK/WebKitGTK on Linux, WebView2/Win32 on Windows, plus platform-specific crates; internally uses unsafe; our code has none | Adds the Tauri runtime tree (wry 0.58.2, tao 0.38.0, tauri-runtime-wry 2.14.0, webkit2gtk 3.1.0, webview2-com, GTK/GLib crates, etc.) |
| `tauri-build` | `=2.8.1` | Build script/codegen for Tauri context/capabilities | Required by Tauri build pipeline | Active | Apache-2.0 OR MIT | Build-time native resource handling and generated code; no runtime FFI in our code | Pulls tauri-codegen/tauri-utils/cargo_toml/etc. |
| `ed25519-dalek` | `=3.0.0` (default features `fast`,`zeroize`) | Ed25519 key generation/signing in Rust so private key never enters the webview | Implementing Ed25519 in-house is forbidden; WebCrypto Ed25519 is not reliably available across WebKitGTK/WebView2 | Active | BSD-3-Clause | Pure Rust, uses `curve25519-dalek` (internal unsafe/intrinsics); signing key zeroized on drop | `ed25519` 3.0.0, `curve25519-dalek` 5.1.1, `signature` 3.0.0, `sha2` 0.11.3, `subtle`, `zeroize`, etc. |
| `getrandom` | `=0.4.4` (already approved M2) | CSPRNG for identity seed generation | OS randomness | Active | MIT OR Apache-2.0 | OS FFI backends (existing M2 approval) | already in lock |
| `serde` | `=1.0.230` (`derive`) | IPC/settings serialization | Required by Tauri command argument/response and settings JSON | Active | MIT OR Apache-2.0 | Derive proc macro; no unsafe in our code | `serde_derive` |
| `serde_json` | `=1.0.157` | Settings JSON encode/decode | No stdlib JSON | Active | MIT OR Apache-2.0 | Pure Rust | `itoa`, `memchr`, `ryu`, `serde` |

No `tauri-plugin-opener` or keyring crate was added: external links use direct
validated OS commands (`xdg-open`/`rundll32`/`open`) via `std::process`; the
identity is stored in a mode-0600 file under app data.

`Cargo.lock` grew from 169 to 453 locked crate entries across all targets
(Tauri/GTK/WebKit/Windows/macOS/WASI platform crates included). `cargo deny
--offline check` and `cargo audit --no-fetch` pass (0 RustSec advisories in 453
deps; offline snapshot). Per explicit user instruction ("exempt tauri",
2026-12-30), 283 version-specific Cargo Vet exemptions were added for the Tauri
desktop dependency tree (see `docs/VET_M4_REVIEW.md`); existing 95 audited / 70
exempted records remain, no publisher trust or certify records were added, and
`cargo vet --locked` now passes (`95 fully audited, 353 exempted`). These are
user-approved risk exemptions, not a security review/certification.
