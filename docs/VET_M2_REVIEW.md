# M2 crypto and transport dependencies — Cargo Vet review

Date: 2026-12-30. Scope: the **17 new third-party crate versions** added for M2 Option A (AEAD and CSPRNG). This is a targeted, evidence-based review, not a full line-by-line audit.

## Provenance and source checks

All 17 versions were verified against the local Cargo cache and crates.io metadata: cached `.crate` SHA-256 matches `Cargo.lock`, `.cargo_vcs_info.json` contains a VCS SHA, and repository metadata matches the cached crates.io metadata.

| Crate/version | Publisher identity | License | Rust files / lines | Unsafe occurrences | Build script / native | Decision |
|---|---|---|---:|---:|---|---|
| `chacha20poly1305` 0.11.0 | `tarcieri` | Apache-2.0 OR MIT | 3 / 619 | 0 | none | Approve exemption |
| `aead` 0.6.1 | `github:RustCrypto/traits` | MIT OR Apache-2.0 | 3 / 893 | 0 | none | Approve exemption |
| `cipher` 0.5.3 | `github:RustCrypto/traits` | MIT OR Apache-2.0 | 17 / 2,846 | 0 | none | Approve exemption |
| `crypto-common` 0.2.2 | `github:RustCrypto/traits` | MIT OR Apache-2.0 | 3 / 853 | 0 | none | Approve exemption |
| `universal-hash` 0.6.1 | `github:RustCrypto/traits` | MIT OR Apache-2.0 | 1 / 157 | 0 | none | Approve exemption |
| `typenum` 1.20.1 | `paholg` | MIT OR Apache-2.0 | 15 / 40,601 | 0 | none | Approve exemption |
| `chacha20` 0.10.2 | `github:RustCrypto/stream-ciphers` | MIT OR Apache-2.0 | 15 / 3,580 | 66 | none | Approve with documented residual risk |
| `poly1305` 0.9.1 | `github:RustCrypto/universal-hashes` | Apache-2.0 OR MIT | 10 / 3,032 | 50 | none | Approve with documented residual risk |
| `block-buffer` 0.12.3 | `github:RustCrypto/utils` | MIT OR Apache-2.0 | 4 / 1,234 | 27 | none | Approve with documented residual risk |
| `cmov` 0.5.4 | `github:RustCrypto/utils` | Apache-2.0 OR MIT | 11 / 2,259 | 28 | none | Approve with documented residual risk |
| `ctutils` 0.4.9 | `github:RustCrypto/utils` | Apache-2.0 OR MIT | 17 / 4,342 | 1 | none | Approve with documented residual risk |
| `hybrid-array` 0.4.16 | `github:RustCrypto/hybrid-array` | MIT OR Apache-2.0 | 10 / 3,902 | 44 | none | Approve with documented residual risk |
| `inout` 0.2.6 | `github:RustCrypto/utils` | MIT OR Apache-2.0 | 7 / 1,025 | 31 | none | Approve with documented residual risk |
| `zeroize` 1.9.2 | `github:RustCrypto/utils` | Apache-2.0 OR MIT | 10 / 1,951 | 42 | none | Approve with documented residual risk |
| `cpufeatures` 0.3.2 | `github:RustCrypto/utils` | MIT OR Apache-2.0 | 9 / 2,020 | 8 | build.rs (runs `$RUSTC --print target-features`, writes `$OUT_DIR/feature_cfg.rs`); no native compile | Approve with documented residual risk |
| `getrandom` 0.4.4 | `github:rust-random/getrandom` | MIT OR Apache-2.0 | 39 / 2,965 | 118 | build.rs only reads `CARGO_CFG_SANITIZE` and emits cfg; OS FFI (no native compile) | Approve with documented residual risk |
| `r-efi` 7.2.0 | `dvdhrm` | MIT OR Apache-2.0 OR LGPL-2.1-or-later | 68 / 9,775 | 356 | none (UEFI protocol FFI declarations) | Conditional approval — UEFI target unsupported |

## Targeted findings and residual risk

- **`chacha20poly1305` / `aead` / `cipher` / `crypto-common` / `universal-hash` / `typenum`**: pure Rust with no build script, native files, filesystem/network/command code or `unsafe` in the counted source. They are version-specific exemptions, not audits.
- **`chacha20`** (`0.10.2`): pure Rust with runtime-selected SSE2/AVX2/AVX-512/NEON backends. Targeted inspection confirmed SIMD backend calls are guarded by runtime CPU-feature tokens and have SAFETY comments; arithmetic falls back to a soft backend. Not a full SIMD audit. RUSTSEC-2019-0029 affects `chacha20` before 0.2.3; 0.10.2 is patched and `chacha20poly1305` limits message length. Residual risk accepted for current target/features.
- **`poly1305`** (`0.9.1`): pure Rust with runtime-selected AVX2 and soft backends; targeted inspection of backend dispatch/safety comments, not a full SIMD audit. Residual risk accepted.
- **`zeroize`** (`1.9.2`): memory zeroization with compiler barriers/asm helpers; targeted review only; used with `chacha20poly1305`'s `zeroize` feature to clear key storage on drop.
- **`block-buffer`, `cmov`, `ctutils`, `hybrid-array`, `inout`**: array/buffer/constant-time utility crates with documented unsafe invariants and platform-specific constant-time/selection helpers; targeted source inspection only; not full unsafe audits. Residual risk accepted for pinned versions.
- **`cpufeatures`** (`0.3.2`): build script executes the trusted Rust compiler with `--print target-features` for target feature cfg generation and writes to `OUT_DIR`; no network. Source has 8 unsafe CPU-feature detection operations (`cpuid`/`getauxval`); targeted review only. Build-time trust in the Rust toolchain is recorded.
- **`getrandom`** (`0.4.4`): build script only inspects `CARGO_CFG_SANITIZE` and emits a cfg; no network/command/file I/O in the build script. Supported Linux uses `linux_android_with_fallback` (`dlsym`/`getrandom` syscall with `/dev/urandom` file fallback and thread-safe initialization); Windows uses `ProcessPrng` raw-dylib binding. These OS FFI paths and the other platform backends are not comprehensively audited; residual risk accepted for supported Linux/Windows targets. RUSTSEC/offline audit has no matching advisory for this version; `cargo audit --no-fetch` is not proof of absence of vulnerabilities.
- **`r-efi`** (`7.2.0`): UEFI reference-specification constants/FFI bindings, 68 files, 356 unsafe occurrences, 5 extern declarations; absent from Linux and Windows target graphs and only pulled by `getrandom` for UEFI targets. Not audited in depth because UEFI is unsupported. **Conditional decision:** exemption is only for the current unsupported-target lockfile scope and is **not approval for UEFI targets**. Reassess with target graph, UEFI FFI review and target tests before enabling UEFI; this is a FU-TARGET-style follow-up.

## Cross-cutting conditions and reassessment triggers

- These exemptions are **version-specific audit waivers/risk acceptances**, not security certifications. Any version, feature, target, or code-path change requires reassessment.
- `chacha20poly1305` is used with `default-features = false, features = ["alloc", "zeroize"]` and `getrandom = "=0.4.4"` with default features. Enabling additional features (`reduced-round`, `arrayvec`, `bytes`, `rand_core`, `sys_rng`, `wasm_js`, custom backends) requires review; `reduced-round` is not approved.
- `cpufeatures` build-script execution and `getrandom` OS FFI are accepted for the trusted local toolchain/OS model; reassess if build toolchain trust changes or new targets are added.
- UEFI (`r-efi`) remains unsupported; do not treat its exemption as target support.
- No publisher trust was added for these crates; only the exact locked versions are exempted. `cargo vet` currently reports **95 fully audited + 70 exempted** after applying these decisions.

## Verification commands run for this dependency addition

- `cargo fetch` resolved the exact pinned versions and updated `Cargo.lock`; `cargo tree --locked -p voice-protocol` confirms the dependency graph; Windows/Linux target graphs were inspected.
- `cargo audit --no-fetch`: exit 0, 1,711 advisories, 169 locked dependencies; offline RustSec limitation applies.
- `cargo deny --offline check`: exit 0 (licenses/bans/advisories/sources ok; duplicate-version warnings only).
- `cargo test --locked --offline` and integration tests in `voice-server`/`voice-cli` exercise packet encrypt/decrypt, replay rejection, tamper rejection, control handshake/frames, and audio transport.
