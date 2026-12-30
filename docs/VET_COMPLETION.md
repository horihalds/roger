# Cargo Vet completion report (2026-12-30)

## 1. Result

- **Baseline:** `cargo vet --locked` failed with exit 255 and **121 unvetted dependencies**.
- Baseline mapped exactly to the triage in `docs/VET_REVIEW.md`:
  - **Group A:** 68 crate versions (publisher-trust candidates)
  - **Group B:** 5 crate versions (low-risk exemptions)
  - **Group C:** 48 crate versions (sensitive exemptions; review in `docs/VET_GROUP_C_REVIEW.md`)
  - No overlaps; 68 + 5 + 48 = 121, and the union matches the baseline list exactly.
- **Final:** `cargo vet --locked` exits **0**:
  - `Vetting Succeeded (95 fully audited, 53 exempted)`
- **Remaining unvetted dependencies:** **0**.
- **Deferred decisions:** **0**; all 121 baseline items are covered by applied decisions. Residual-risk evidence limitations and follow-up triggers remain explicitly recorded below and in `docs/VET_GROUP_C_REVIEW.md`.
- **Files changed:** `supply-chain/audits.toml`, `supply-chain/config.toml`, `supply-chain/imports.lock`, and documentation only. `Cargo.toml`, `Cargo.lock`, `package-lock.json`, `crates/voice-engine/Cargo.toml`, and application source are unchanged (SHA-256 verified). There is no `.git` repository in `/workspace`, so no commit was made.

## 2. Group A — publisher trust applied (68 versions / 62 crate names / 18 publishers)

Applied **62 crate-level wildcard publisher-trust audits** in `supply-chain/audits.toml` and **68 publisher records** in `supply-chain/imports.lock` (the two pre-existing publisher records for `bumpalo` and `cexpr` were preserved).

| Publisher identity | Crates and locked versions |
|---|---|
| `BurntSushi` | `aho-corasick` 1.1.5, `byteorder` 1.5.1, `memchr` 2.8.4, `regex` 1.13.2, `regex-automata` 0.4.19, `regex-syntax` 0.8.12 |
| `epage` | `anstyle` 1.0.15, `serde_spanned` 1.1.3, `toml` 1.2.3+spec-1.1.0, `toml_datetime` 1.1.3+spec-1.1.0, `toml_edit` 0.25.22+spec-1.1.0, `toml_parser` 1.1.7+spec-1.1.0, `toml_writer` 1.2.0+spec-1.1.0, `winnow` 1.0.5 |
| `cuviper` | `autocfg` 1.5.2, `either` 1.19.0, `equivalent` 1.0.3, `indexmap` 2.15.0 |
| `github:rust-lang/cc-rs` | `cc` 1.16.0, `find-msvc-tools` 0.1.18 |
| `rust-lang-owner` | `cfg-if` 1.0.5, `cmake` 0.1.58, `glob` 0.3.4 |
| `github:rust-lang/hashbrown` | `hashbrown` 0.17.2 |
| `github:wasm-bindgen/wasm-bindgen` | `js-sys` 0.3.108, `wasm-bindgen` 0.2.131, `wasm-bindgen-macro` 0.2.131, `wasm-bindgen-macro-support` 0.2.131, `wasm-bindgen-shared` 0.2.131, `web-sys` 0.3.108 |
| `github:rust-lang/libc` | `libc` 0.2.192 |
| `sunfishcode` | `linux-raw-sys` 0.12.1, `rustix` 1.1.7, `target-lexicon` 0.13.5 |
| `github:rust-lang/log` | `log` 0.4.35 |
| `github:JohnTitor/mach2` | `mach2` 0.6.0 |
| `Thomasdezeeuw` | `mio` 1.2.6 |
| `dtolnay` | `proc-macro2` 1.0.113, `rustversion` 1.0.23, `serde_core` 1.0.230, `serde_derive` 1.0.230, `syn` 2.0.119, `syn` 3.0.12, `thiserror` 1.0.69, `thiserror` 2.0.27, `thiserror-impl` 1.0.69, `thiserror-impl` 2.0.27, `unicode-ident` 1.0.27 |
| `Darksonn` | `slab` 0.4.12, `tokio` 1.55.1 |
| `github:smallvec/smallvec` | `smallvec` 1.16.7 |
| `Manishearth` | `unicode-width` 0.2.3 |
| `alexcrichton` | `wasi` 0.11.1+wasi-snapshot-preview1 |
| `kennykerr` | `windows` 0.62.2, `windows-collections` 0.3.2, `windows-core` 0.62.2, `windows-future` 0.3.2, `windows-implement` 0.60.2, `windows-interface` 0.59.3, `windows-link` 0.100.0, `windows-link` 0.101.0, `windows-link` 0.2.1, `windows-numerics` 0.3.1, `windows-result` 0.4.1, `windows-strings` 0.5.1, `windows-sys` 0.101.0, `windows-sys` 0.61.2, `windows-threading` 0.2.1 |

**Verification performed for every Group A version:**
- Cached crates.io version metadata (`crates-io-cache.json`) showed the expected publisher identity: `source.user-id` mapped through the cached user table to the listed login for user publishers, or exact `trusted-publisher` equality for `github:...` identities (68/68 matched).
- Repository metadata in the cached crate manifest matched cached crates.io metadata, with one benign naming difference: `wasi` manifests use `https://github.com/bytecodealliance/wasi` while crates.io metadata says `https://github.com/bytecodealliance/wasi-rs`; publisher identity, VCS SHA, and checksum still verified. This discrepancy was not hidden or silently normalized.
- Every locked version has a `.cargo_vcs_info.json` VCS SHA and its cached `.crate` SHA-256 matches the `Cargo.lock` checksum (68/68).
- Peer-trust rationale is recorded in `docs/VET_REVIEW.md` (imported peer sets from Mozilla, Google, Bytecode Alliance, Embark Studios, ISRG, Zcash). No individual Group A crate audit is claimed.
- Wildcard audits are **bounded**: `start` is the earliest publication date among the locked version(s) of that crate and `end` is `2026-12-30` (review date). This covers only already-published locked versions and grants **no future-version trust**. Any later version requires new review.
- Publisher trust is not an individual security audit, not a blanket trust of all crates by a user, and not approval to support unsupported Android/Apple/WASM targets (some Group A crates are target-specific and appear only in the all-target Cargo Vet graph).

## 3. Group B — 5 exemptions applied

All five are recorded as version-specific `safe-to-deploy` exemptions in `supply-chain/config.toml`.

| Crate/version | Decision and evidence |
|---|---|
| `bitflags` 2.13.3 | Low-risk exemption approved per user direction; prior review found macro-rules bitflag implementation with no build script/proc-macro/FFI/audio/network handling. |
| `futures-task` 0.3.34 | Low-risk exemption approved per user direction; pure Rust task context utility with no build script/proc-macro/FFI/audio/network handling. |
| `pin-project-lite` 0.2.19 | Low-risk exemption approved per user direction; declarative `macro_rules!` pin projection with no proc-macro target/build/FFI/network/audio handling. |
| `futures-util` 0.3.34 | **Deferred review resolved.** Targeted inspection of active feature-set unsafe code (Mutex/BiLock, FuturesUnordered intrusive waker/ready queue/task Drop bomb, Shared, pin projections, IO buffer/UTF-8 swaps, FlattenUnordered WakerCell) found no concrete defect, but this is not a full audit. Residual unsafe concurrency/waker/pin risk accepted for the current feature set. RUSTSEC-2020-0059/-0062 are fixed in 0.3.34; offline `cargo audit` is not proof of absence of vulnerabilities. Reassess on update or feature change (especially `compat`, `bilock`, `portable-atomic`, `unstable`) or direct API adoption. |
| `simd_cesu8` 1.2.1 | **Deferred review resolved.** Inspected all 31 unsafe occurrences in 5 files (word-at-a-time unaligned reads, SIMD chunk split/`as_arrays`, unchecked indexing and `from_utf8_unchecked` after validation, `mutf8` helpers) and the JNI encode/decode boundary (`jni/src/strings/ffi_str.rs`, `jni-macros/src/str.rs`). A temporary property test passed for **1,112,064 Unicode scalar values** (CESU-8/MUTF-8 roundtrips) and **200,000 random byte arrays** across strict/lossy decoders. Not a formal proof. Android-only via `jni`/`jni-macros`, absent from Linux/Windows target graphs; conditional on Android remaining unsupported in v1 (FU-TARGET), not approval for Android targets. |

## 4. Group C — 48 exemptions applied

Authoritative per-crate rationale, residual risks, and reassessment triggers are in `docs/VET_GROUP_C_REVIEW.md` sections 5–6 and 3.1.

**14 unconditional approvals (applied as exemptions):**
`annotate-snippets@0.11.5`, `audio-codec-algorithms@0.8.1`, `audioadapter-sample@5.2.0`, `cfg-expr@0.20.11`, `cookie-factory@0.3.3`, `dasp_sample@0.11.0`, `enum-primitive-derive@0.3.0`, `itertools@0.13.0`, `nom@7.1.3`, `nom@8.0.0`, `rustc-hash@2.1.5`, `system-deps@7.0.8`, `version-compare@0.2.2`, `windowfunctions@0.1.1`.

**34 approvals with documented residual risk / conditions (applied as exemptions):**
`alsa@0.11.0`, `alsa-sys@0.4.0`, `android_system_properties@0.1.7`, `audioadapter@5.0.0`, `audioadapter-buffers@5.2.0`, `clang-sys@1.9.1`, `coreaudio-rs@0.14.2`, `cpal@0.18.2`, `dispatch2@0.3.1`, `jni@0.22.5`, `jni-macros@0.22.5`, `jni-sys@0.3.1`, `jni-sys@0.4.1`, `jni-sys-macros@0.4.1`, `libloading@0.8.9`, `libspa@0.10.1`, `libspa-sys@0.10.1`, `minimal-lexical@0.2.1`, `ndk@0.9.0`, `ndk-sys@0.6.0+11769913`, `num_enum@0.7.7`, `num_enum_derive@0.7.7`, `objc2-audio-toolbox@0.3.2`, `objc2-avf-audio@0.3.2`, `objc2-core-audio@0.3.2`, `objc2-core-audio-types@0.3.2`, `opus@0.4.0`, `opusic-sys@0.7.9`, `pipewire@0.10.1`, `pipewire-sys@0.10.1`, `portable-atomic@1.15.0`, `proc-macro-crate@3.5.0`, `pulseaudio@0.3.2`, `rubato@5.2.0`.

**`opusic-sys@0.7.9` resolution (scoped local review and explicit risk acceptance):**
- Retained provenance evidence: vendored `opus/` matches the official Xiph `opus-1.6.1.tar.gz` SHA-256 `6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1` except `CMakeLists.txt`, whose diff matches `opus.patch`; crate checksum/VCS match; `build-bindgen` inactive; bundled CMake build uses no network.
- Added local checks: production build flags verified (`Release`, `-O3 -DNDEBUG`, `ENABLE_HARDENING`, `_FORTIFY_SOURCE=2`, `-fstack-protector-strong`, runtime x86 CPU dispatch, DRED/OSCE/fixed-point off); `libopus.a` undefined symbols contain no network/file/process/env APIs; vendored tests built with ASan+UBSan passed 5/5 (`test_opus_decode`, `test_opus_padding`, `test_opus_api`, `test_opus_encode`, `test_opus_extensions`); sanitized temporary harness passed 200,000 random/malformed packet decodes, 1,000 PLC calls, and 2,000 encode cycles; workspace Opus tests passed.
- **Explicit limitations:** ~401 vendored `.c`/`.h` files (~566k lines including model tables) were not line-by-line audited; an authoritative current CVE/NVD/OSV check was **not** performed because this session had no internet permission; the upstream download was not GPG-verified; sanitizer tests/fuzzing cannot prove absence of codec defects. This is a documented risk acceptance for the pinned 1.6.1 build, **not a security audit/certification**.
- `opus@0.4.0` FU-OPUS gate was satisfied by this resolution and its exemption was applied; future changes reopen both.

## 5. Remaining unvetted, deferred decisions, and follow-up triggers

- **Remaining unvetted:** none (`cargo vet --locked` passes).
- **Deferred decisions:** none. The previously deferred Group B items (`futures-util`, `simd_cesu8`), the Group C `opusic-sys` investigation, and the `opus` FU-OPUS gate were resolved as recorded above.
- **Conditional approvals / reassessment triggers (binding follow-ups):**
  - **FU-OPUS:** `opus@0.4.0` exemption reopens on any `opus`/`opusic-sys`/libopus update, feature/build/toolchain change, new native advisory/CVE info, or new native review result.
  - **FU-CPAL:** `cpal@0.18.2` approval covers the current Linux targeted path; claiming/supporting Windows WASAPI, enabling new host features/backends, or upgrading cpal requires Windows WASAPI loopback/device/error tests, changed host FFI/unsafe review, and target build/graph checks.
  - **FU-RUBATO:** `rubato@5.2.0` approval does not cover `fft_resampler`, `Fft`/`Sinc`/`new_sinc`/`sinc_interpolator`/`AlignedBuf`, changed non-polynomial path/config, or upgrades; those require feature-tree confirmation, unsafe/SIMD/index audit, and target-architecture tests.
  - **FU-PORTABLE:** `portable-atomic@1.15.0` is exempt only while 64-bit targets with native 64-bit atomics are used. Adding 32-bit/embedded/no-64-bit-atomic targets or a cpal change activating it requires target-graph evidence, active atomic/asm audit, target build/concurrency tests, and a new decision (currently Further investigation required for that target set).
  - **FU-TARGET:** the Android/Apple-specific Group C crates (17 entries) and Group B `simd_cesu8` are conditional on Android/Apple remaining unsupported in v1. Adding those targets, enabling target host features, or producing release builds where they resolve requires target graph checks, build-script/proc-macro/FFI/generated-binding review, target builds/tests, and updated assessments. These exemptions are **not** approval for those targets.
  - **FU-PULSEAUDIO:** approval relies on local trusted-daemon/environment trust; parser allocation/count bounds and blocking handshake timeout hardening remains recommended, and threat-model change or new parser findings trigger re-review.
  - **Group B `futures-util`:** reassess on update, feature change (`compat`, `bilock`, `portable-atomic`, `unstable`), target change, or direct API adoption.
  - **Group B `simd_cesu8`:** covered by FU-TARGET plus reassessment on update or new JNI usage.
- **Evidence limitations retained:** partial/targeted inspections are not full audits; native/FFI/unsafe paths and Android/Apple crates remain as described per crate; offline RustSec `cargo audit` does not prove absence of vulnerabilities; `opusic-sys` lacks an authoritative online CVE check and full native code audit.

## 6. Commands executed and actual results

| Command | Result |
|---|---|
| `cargo vet --locked` (baseline) | exit **255**; `Vetting Failed! 121 unvetted dependencies` |
| `cargo vet --locked` (final) | exit **0**; `Vetting Succeeded (95 fully audited, 53 exempted)` |
| `cargo fmt --check` | exit 0 |
| `cargo clippy --all-targets --all-features --locked --offline -- -D warnings` | exit 0 |
| `cargo test --locked --offline` | exit 0; 13 voice-engine unit + 3 voice-engine integration + 1 voice-protocol test passed; 0 failed |
| `cargo check --locked --offline --workspace` | exit 0 |
| `cargo deny --offline check` | exit 0; advisories/bans/licenses/sources ok (duplicate-version warnings for `nom`, `shlex`, and `syn` only) |
| `cargo audit --no-fetch` | exit 0; 1,711 local advisories loaded, 152 locked dependencies scanned; offline RustSec limitation applies |
| `npm run typecheck` | exit 0 |
| `npm test` | exit 0; 5 tests passed |
| `npm audit --offline` | exit 0; 0 vulnerabilities |
| `cargo tree --locked --offline --target x86_64-unknown-linux-gnu -e normal --prefix none` | exit 0; supported Linux graph does not contain the 18 target-conditional crates |
| `cargo tree --locked --offline --target x86_64-pc-windows-msvc -e normal --prefix none` | exit 0; supported Windows graph does not contain the 18 target-conditional crates |
| `cargo check --locked --offline --target x86_64-pc-windows-msvc --workspace` | **not completed:** exit 101, `error[E0463]: can't find crate for core` because only `x86_64-unknown-linux-gnu` target is installed |
| Vendored libopus CMake+Ninja build with ASan+UBSan and `ctest` | build exit 0; 5/5 tests passed (`test_opus_decode` 22.42s, `test_opus_padding` 0.01s, `test_opus_api` 14.33s, `test_opus_encode` 46.43s, `test_opus_extensions` 86.95s; first combined ctest run hit the 120s timeout before extensions finished, then the extension test was rerun separately and passed) |
| Sanitized libopus C harness (200k random/malformed packet decodes + 1k PLC + 2k encoder cycles) | exit 0; no ASan/UBSan findings |
| Temporary `simd_cesu8` property test (1,112,064 scalar values + 200k random arrays) | exit 0; `simd_cesu8_property_ok scalars=1112064` |
| Decision/evidence consistency script | baseline 121 = 68 A + 5 B + 48 C; 53 exemptions cover B+C exactly; 62 wildcard audits cover the 62 Group A crate names; 68 publisher records cover all 68 Group A versions; no wildcard overlaps B/C |
| Protected-file SHA-256 checks | `Cargo.toml`, `Cargo.lock`, `package-lock.json`, `crates/voice-engine/Cargo.toml` unchanged; `supply-chain/{audits.toml,config.toml,imports.lock}` intentionally updated |

**Not completed / not claimed:** Windows runtime/loopback testing (target not installed here; Windows runtime skipped per prior project decision); Android/Apple target builds/tests; line-by-line native libopus audit; authoritative online libopus CVE/NVD/OSV verification; full line-by-line `futures-util`/Group C/FFI audits; container stack build/up (skipped per prior decision). No dependency versions, manifests, or lockfiles were changed, and no Cargo Vet criteria were weakened.


## M2 addendum (2026-12-30)

User approved Option A crypto dependencies (`chacha20poly1305` 0.11.0 +
`getrandom` 0.4.4) and the private control-channel design. Seventeen new locked
crate versions were reviewed in `docs/VET_M2_REVIEW.md` and recorded as
version-specific exemptions in `supply-chain/config.toml` (no new publisher
trust; `r-efi` is conditional on UEFI remaining unsupported and is not target
support). `cargo vet --locked` now reports `Vetting Succeeded (95 fully audited,
70 exempted)`. `Cargo.lock` was updated for the approved dependencies and
workspace path edges; `crates/voice-protocol/Cargo.toml`,
`crates/voice-engine/Cargo.toml`, and `crates/voice-server/Cargo.toml` were
updated. Application source/manifests otherwise changed only for M2 features.
