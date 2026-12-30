# M1 `cargo vet` backlog triage

Generated from `cargo vet suggest` and `cargo vet --locked` on 2026-12-30 after importing the six approved peer audit sets. Historical triage; **final disposition: all 121 items were resolved and applied to `supply-chain/` on 2026-12-30**, and `cargo vet --locked` now passes (`Vetting Succeeded (95 fully audited, 53 exempted)`). See `docs/VET_COMPLETION.md` for the applied A/B/C decisions and validation; `docs/VET_GROUP_C_REVIEW.md` remains the detailed Group C risk record. During initial triage no `supply-chain/` changes or certify/trust/exemption commands were made.

Totals: **121** unvetted crate versions = **68** group A publisher-trust candidates + **5** group B low-risk exemptions + **48** group C sensitive exemptions. Versions are counted separately (`syn` 2/3, `jni-sys` 0.3.1/0.4.1, `nom` 7.1.3/8.0.0, `thiserror` 1/2, `windows-link` 0.2.1/0.100/0.101, `windows-sys` 0.61/0.101).

## Group A — publisher trust is reasonable (68 crate versions)

**Applied 2026-12-30:** 62 crate-level wildcard publisher-trust audits and 68 publisher records added after verifying cached crates.io publisher identities, repositories, VCS SHAs, and cached crate checksums against `Cargo.lock`; wildcard date ranges are bounded to locked-version publication dates through 2026-12-30 (no future-version grant). See `docs/VET_COMPLETION.md` for the benign `wasi` repository-URL metadata difference and verification details.

`cargo vet suggest` explicitly notes that already-imported peers trust the publisher (for this crate or another version published by the same identity). Rationale is the peer-trust signal; identity names are from the suggestion notes.

| Publisher | Crates | Why trust is reasonable |
|---|---|---|
| `BurntSushi` | `aho-corasick` `1.1.5`, `byteorder` `1.5.1`, `memchr` `2.8.4`, `regex` `1.13.2`, `regex-automata` `0.4.19`, `regex-syntax` `0.8.12` | Andrew Gallant; trusted by isrg, mozilla, and bytecode-alliance. |
| `epage` | `anstyle` `1.0.15`, `serde_spanned` `1.1.3`, `toml` `1.2.3+spec-1.1.0`, `toml_datetime` `1.1.3+spec-1.1.0`, `toml_edit` `0.25.22+spec-1.1.0`, `toml_parser` `1.1.7+spec-1.1.0`, `toml_writer` `1.2.0+spec-1.1.0`, `winnow` `1.0.5` | Ed Page; trusted by isrg, mozilla, and bytecode-alliance. |
| `cuviper` | `autocfg` `1.5.2`, `either` `1.19.0`, `equivalent` `1.0.3`, `indexmap` `2.15.0` | Josh Stone; trusted by isrg, mozilla, and bytecode-alliance. |
| `github:rust-lang/cc-rs` | `cc` `1.16.0`, `find-msvc-tools` `0.1.18` | Rust cc-rs repo publisher; peers trust rust-lang-owner/cuviper who publish versions of these crates. |
| `rust-lang-owner` | `cfg-if` `1.0.5`, `cmake` `0.1.58`, `glob` `0.3.4` | Rust project publisher; trusted by isrg, mozilla, and bytecode-alliance. |
| `github:rust-lang/hashbrown` | `hashbrown` `0.17.2` | Rust hashbrown repo publisher; peers trust rust-lang-owner who publishes versions of this crate. |
| `github:wasm-bindgen/wasm-bindgen` | `js-sys` `0.3.108`, `wasm-bindgen` `0.2.131`, `wasm-bindgen-macro` `0.2.131`, `wasm-bindgen-macro-support` `0.2.131`, `wasm-bindgen-shared` `0.2.131`, `web-sys` `0.3.108` | wasm-bindgen repo publisher; peers trust alexcrichton who publishes versions of these crates. |
| `github:rust-lang/libc` | `libc` `0.2.192` | Rust libc repo publisher; peers trust rust-lang-owner who publishes versions of this crate. |
| `sunfishcode` | `linux-raw-sys` `0.12.1`, `rustix` `1.1.7`, `target-lexicon` `0.13.5` | Dan Gohman; trusted by isrg, mozilla, and bytecode-alliance. |
| `github:rust-lang/log` | `log` `0.4.35` | Rust log repo publisher; bytecode-alliance trusts this repository identity. |
| `github:JohnTitor/mach2` | `mach2` `0.6.0` | Repository identity; bytecode-alliance trusts it. |
| `Thomasdezeeuw` | `mio` `1.2.6` | Thomas de Zeeuw; trusted by mozilla and bytecode-alliance. |
| `dtolnay` | `proc-macro2` `1.0.113`, `rustversion` `1.0.23`, `serde_core` `1.0.230`, `serde_derive` `1.0.230`, `syn` `2.0.119`, `syn` `3.0.12`, `thiserror` `1.0.69`, `thiserror` `2.0.27`, `thiserror-impl` `1.0.69`, `thiserror-impl` `2.0.27`, `unicode-ident` `1.0.27` | David Tolnay; trusted by isrg, mozilla, and bytecode-alliance. |
| `Darksonn` | `slab` `0.4.12`, `tokio` `1.55.1` | Alice Ryhl; trusted by mozilla and bytecode-alliance. |
| `github:smallvec/smallvec` | `smallvec` `1.16.7` | Smallvec repo publisher; mozilla trusts mbrubeck who publishes versions of this crate. |
| `Manishearth` | `unicode-width` `0.2.3` | Manish Goregaokar; trusted by mozilla and bytecode-alliance. |
| `alexcrichton` | `wasi` `0.11.1+wasi-snapshot-preview1` | Alex Crichton; trusted by isrg, mozilla, and bytecode-alliance. |
| `kennykerr` | `windows` `0.62.2`, `windows-collections` `0.3.2`, `windows-core` `0.62.2`, `windows-future` `0.3.2`, `windows-implement` `0.60.2`, `windows-interface` `0.59.3`, `windows-link` `0.100.0`, `windows-link` `0.101.0`, `windows-link` `0.2.1`, `windows-numerics` `0.3.1`, `windows-result` `0.4.1`, `windows-strings` `0.5.1`, `windows-sys` `0.101.0`, `windows-sys` `0.61.2`, `windows-threading` `0.2.1` | Kenny Kerr; trusted by isrg, zcash, mozilla, and 1 other. |

Note: some group A crates are sensitive by nature (`libc`, `windows*`, `wasm-bindgen*`, `rustix`, `linux-raw-sys`, `syn`, `serde_derive`, `proc-macro2`, etc.); publisher trust is an alternative to exempting/reviewing each individually. Applied trust entries are recorded in `supply-chain/audits.toml` / `imports.lock`; publisher trust does not constitute an individual crate audit or approval for unsupported target support.

## Group B — needs exemption, low risk (5 crate versions)

**Applied 2026-12-30:** all five applied as exemptions; `futures-util@0.3.34` and `simd_cesu8@1.2.1` were resolved after targeted review with documented residual risk/conditions (not full audits). See `docs/VET_COMPLETION.md` and the Group B appendix in `docs/VET_GROUP_C_REVIEW.md`.

No build scripts, proc-macro targets, FFI/-sys bindings, or direct audio/network/crypto handling. Review sizes are from `cargo vet suggest`.

| Crate | Version | Publisher | Review size | Why low risk / used by |
|---|---|---|---|---|
| `bitflags` | `2.13.3` | `KodrAus` | 787+100 lines/17 files | Macro-rules bitflag types; no build script/proc-macro/FFI/audio/network handling; used widely (alsa, libspa, rustix, ndk, etc.). |
| `futures-task` | `0.3.34` | `taiki-e` | 1155 lines/12 files | Pure Rust task context utility; used by futures-util; no build/proc-macro/FFI/audio/network handling. |
| `futures-util` | `0.3.34` | `taiki-e` | 25067 lines/185 files | Pure Rust futures utilities; large but no build/proc-macro/FFI/audio/network handling; used by pulseaudio and wasm targets. |
| `pin-project-lite` | `0.2.19` | `github:taiki-e/pin-project-lite` | 705+237 lines/53 files | Declarative macro_rules pin projection; no proc-macro target/build/FFI/audio/network handling; used by futures-util/tokio. |
| `simd_cesu8` | `1.2.1` | `seancroach` | 7181 lines/28 files | Pure Rust SIMD CESU-8/MUTF-8 encoder used by jni/jni-macros (Android only); no build/proc-macro/FFI/audio/network handling. |

## Group C — needs exemption, sensitive (48 crate versions)

**Applied 2026-12-30:** all 48 applied as exemptions (14 unconditional + 34 documented residual-risk/conditional after scoped `opusic-sys` resolution). `docs/VET_GROUP_C_REVIEW.md` is the authoritative individual risk/decision record; see `docs/VET_COMPLETION.md` for the final summary.

Sensitive means at least one of: FFI/-sys bindings, build script or build-only tooling, proc macro, or audio/network data handling. `cargo tree -i <crate>@<version> --target all --locked` was run for every row; the path column is the reverse dependency path to the workspace (platform-only crates are noted in "Why needed"). Review sizes are the `cargo vet suggest` suggested inspect/diff stat, not an effort estimate.

| Crate | Version | Publisher | Sensitive because | Why needed | Pulled in by (`cargo tree -i`) | Suggested review size |
|---|---|---|---|---|---|---|
| `alsa` | `0.11.0` | `diwic` | audio | Linux ALSA safe wrapper required by cpal audio capture/playback. | voice-engine -> cpal@0.18.2 -> alsa@0.11.0 | 13535 lines/23 files |
| `alsa-sys` | `0.4.0` | `diwic` | build script, audio, FFI | Raw ALSA FFI bindings + build script required by alsa. | voice-engine -> cpal@0.18.2 -> alsa@0.11.0 -> alsa-sys@0.4.0 | 14999 lines/11 files |
| `android_system_properties` | `0.1.7` | `nical` | FFI (Android) | Android system-property wrapper used by jni (Android target only). | voice-engine -> cpal@0.18.2 -> jni@0.22.5 -> android_system_properties@0.1.7 | 209+41 lines/5 files |
| `annotate-snippets` | `0.11.5` | `Muscraft` | build-only | Diagnostic snippets used by bindgen during PipeWire bindgen build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> annotate-snippets@0.11.5 | 3440 lines/21 files |
| `audio-codec-algorithms` | `0.8.1` | `karip` | audio | Audio codec algorithms (A-law/µ-law/ADPCM) used by rubato audioadapter-sample. | voice-engine -> rubato@5.2.0 -> audioadapter-buffers@5.2.0 -> audioadapter-sample@5.2.0 -> audio-codec-algorithms@0.8.1 | 2202 lines/16 files |
| `audioadapter` | `5.0.0` | `HEnquist` | audio | Audio buffer abstraction required by rubato. | voice-engine -> rubato@5.2.0 -> audioadapter@5.0.0 | 2537 lines/12 files |
| `audioadapter-buffers` | `5.2.0` | `HEnquist` | audio | Audio buffer wrappers required by rubato. | voice-engine -> rubato@5.2.0 -> audioadapter-buffers@5.2.0 | 5203 lines/15 files |
| `audioadapter-sample` | `5.2.0` | `HEnquist` | audio | Audio sample abstractions required by rubato audioadapter-buffers. | voice-engine -> rubato@5.2.0 -> audioadapter-buffers@5.2.0 -> audioadapter-sample@5.2.0 | 2831 lines/9 files |
| `cfg-expr` | `0.20.11` | `embark-studios` | build-only | Cargo cfg() parser used by system-deps at build time (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 -> system-deps@7.0.8 -> cfg-expr@0.20.11 | 1924+406 lines/19 files |
| `clang-sys` | `1.9.1` | `madsmtm` | build script, build-only, FFI | libclang FFI loader + build script required by bindgen (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> clang-sys@1.9.1 | 5941 lines/21 files |
| `cookie-factory` | `0.3.3` | `Geal` | network/audio data | Serialization/deserialization used by libspa for SPA/PipeWire data. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 -> cookie-factory@0.3.3 | 2968 lines/13 files |
| `coreaudio-rs` | `0.14.2` | `mitchmindtree` | audio | Apple CoreAudio/AudioToolbox interface required by cpal on Apple targets. | voice-engine -> cpal@0.18.2 -> coreaudio-rs@0.14.2 | 5137 lines/21 files |
| `cpal` | `0.18.2` | `rustaudio-publish-bot` | build script, audio | Direct dependency: cross-platform audio device enumeration/capture/playback. | voice-engine -> cpal@0.18.2 | 28256 lines/78 files |
| `dasp_sample` | `0.11.0` | `mitchmindtree` | audio | Audio PCM sample conversions required by cpal. | voice-engine -> cpal@0.18.2 -> dasp_sample@0.11.0 | 1974 lines/8 files |
| `dispatch2` | `0.3.1` | `madsmtm` | audio, FFI | Apple Grand Central Dispatch FFI wrapper used by objc2 audio bindings (Apple targets only). | voice-engine -> cpal@0.18.2 -> objc2-core-audio@0.3.2 -> dispatch2@0.3.1 | 7618 lines/24 files |
| `enum-primitive-derive` | `0.3.0` | `cardoe` | proc macro | Proc-macro derive used by pulseaudio to generate enum conversions at compile time. | voice-engine -> cpal@0.18.2 -> pulseaudio@0.3.2 -> enum-primitive-derive@0.3.0 | 28+20 lines/6 files |
| `itertools` | `0.13.0` | `jswrenn` | build-only | Iterator helpers used by bindgen during PipeWire bindgen build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> itertools@0.13.0 | 22757 lines/84 files |
| `jni` | `0.22.5` | `rib` | build script, FFI | JNI FFI bindings used by cpal on Android target only. | voice-engine -> cpal@0.18.2 -> jni@0.22.5 | 21915+11535 lines/143 files |
| `jni-macros` | `0.22.5` | `rib` | build script, proc macro, FFI | Proc macros + build script for jni (Android target only). | voice-engine -> cpal@0.18.2 -> jni@0.22.5 -> jni-macros@0.22.5 | 9103 lines/12 files |
| `jni-sys` | `0.3.1` | `rib` | build script, FFI | JNI FFI definitions + build script used by ndk/ndk-sys (Android target only). | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 -> jni-sys@0.3.1 | 1853 lines/9 files |
| `jni-sys` | `0.4.1` | `rib` | FFI | JNI FFI definitions used by jni (Android target only). | voice-engine -> cpal@0.18.2 -> jni@0.22.5 -> jni-sys@0.4.1 | 1815 lines/8 files |
| `jni-sys-macros` | `0.4.1` | `rib` | proc macro, FFI | Proc macros for jni-sys 0.4.1 (Android target only). | voice-engine -> cpal@0.18.2 -> jni@0.22.5 -> jni-sys@0.4.1 -> jni-sys-macros@0.4.1 | 261 lines/4 files |
| `libloading` | `0.8.9` | `nagisa` | build-only, FFI | Dynamic library loading FFI wrapper used by clang-sys during build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> clang-sys@1.9.1 -> libloading@0.8.9 | 275+907 lines/16 files |
| `libspa` | `0.10.1` | `dimtpap` | build script, audio, network/audio data, FFI | Rust bindings for PipeWire SPA used by cpal/pipewire on Linux audio. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 | 11883 lines/34 files |
| `libspa-sys` | `0.10.1` | `dimtpap` | build script, audio, network/audio data, FFI | Raw SPA FFI bindings + build script used by libspa/pipewire/pipewire-sys. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 | 642 lines/15 files |
| `minimal-lexical` | `0.2.1` | `Alexhuszagh` | build-only | Float parser used by nom 7.1.3 inside bindgen build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> cexpr@0.6.0 -> nom@7.1.3 -> minimal-lexical@0.2.1 | 8787 lines/56 files |
| `ndk` | `0.9.0` | `MarijnS95` | FFI | Android NDK bindings used by cpal on Android target only. | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 | 10169 lines/29 files |
| `ndk-sys` | `0.6.0+11769913` | `MarijnS95` | FFI | Raw Android NDK FFI bindings required by ndk (Android target only). | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 -> ndk-sys@0.6.0+11769913 | 104799 lines/12 files |
| `nom` | `7.1.3` | `Geal` | build-only, network/audio data | Parser combinators used by cexpr inside bindgen build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> cexpr@0.6.0 -> nom@7.1.3 | 8838+4078 lines/48 files |
| `nom` | `8.0.0` | `Geal` | network/audio data | Parser combinators used by libspa to parse SPA/PipeWire data at runtime. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 -> nom@8.0.0 | 8838+4078 lines/48 files |
| `num_enum` | `0.7.7` | `illicitonion` | proc-macro wrapper | Enum/proc-macro wrapper used by ndk on Android target only. | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 -> num_enum@0.7.7 | 136+73 lines/10 files |
| `num_enum_derive` | `0.7.7` | `illicitonion` | proc macro | Proc-macro implementation required by num_enum (Android target only). | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 -> num_enum@0.7.7 -> num_enum_derive@0.7.7 | 171+70 lines/6 files |
| `objc2-audio-toolbox` | `0.3.2` | `madsmtm` | audio, FFI | Apple AudioToolbox FFI bindings used by cpal/coreaudio-rs (Apple targets only). | voice-engine -> cpal@0.18.2 -> objc2-audio-toolbox@0.3.2 | 29262 lines/34 files |
| `objc2-avf-audio` | `0.3.2` | `madsmtm` | audio, FFI | Apple AVFAudio FFI bindings used by cpal (Apple targets only). | voice-engine -> cpal@0.18.2 -> objc2-avf-audio@0.3.2 | 17149 lines/50 files |
| `objc2-core-audio` | `0.3.2` | `madsmtm` | audio, FFI | Apple CoreAudio FFI bindings used by cpal/coreaudio-rs (Apple targets only). | voice-engine -> cpal@0.18.2 -> objc2-core-audio@0.3.2 | 4884 lines/10 files |
| `objc2-core-audio-types` | `0.3.2` | `madsmtm` | audio, FFI | Apple CoreAudio type FFI bindings used by cpal/coreaudio crates (Apple targets only). | voice-engine -> cpal@0.18.2 -> objc2-core-audio-types@0.3.2 | 3473 lines/10 files |
| `opus` | `0.4.0` | `SpaceManiac` | audio, FFI | Direct dependency: safe Rust wrapper for libopus encode/decode. | voice-engine -> opus@0.4.0 | 1888 lines/12 files |
| `opusic-sys` | `0.7.9` | `DoumanAsh` | build script, audio, FFI | Raw libopus FFI + build script + bundled libopus C sources required by opus. | voice-engine -> opus@0.4.0 -> opusic-sys@0.7.9 | 629654 lines/495 files |
| `pipewire` | `0.10.1` | `dimtpap` | audio, network/audio data, FFI | PipeWire Rust bindings used by cpal on Linux audio. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 | 10101 lines/51 files |
| `pipewire-sys` | `0.10.1` | `dimtpap` | build script, audio, network/audio data, FFI | Raw PipeWire FFI bindings + build script required by pipewire. | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> pipewire-sys@0.10.1 | 209 lines/7 files |
| `portable-atomic` | `1.15.0` | `github:taiki-e/portable-atomic` | build script | Portable atomic implementation with build script used by cpal/pulseaudio feature. | voice-engine -> cpal@0.18.2 -> portable-atomic@1.15.0 | 30165 lines/67 files |
| `proc-macro-crate` | `3.5.0` | `bkchr` | proc-macro support | Proc-macro crate-path helper used by num_enum_derive at compile time. | voice-engine -> cpal@0.18.2 -> ndk@0.9.0 -> num_enum@0.7.7 -> num_enum_derive@0.7.7 -> proc-macro-crate@3.5.0 | 1085 lines/12 files |
| `pulseaudio` | `0.3.2` | `colinmarc` | audio, network/audio data | Native PulseAudio protocol client (network/IPC + audio) used by cpal on Linux. | voice-engine -> cpal@0.18.2 -> pulseaudio@0.3.2 | 13149 lines/67 files |
| `rubato` | `5.2.0` | `HEnquist` | audio | Direct dependency: streaming audio resampler (audio data processing). | voice-engine -> rubato@5.2.0 | 12836 lines/42 files |
| `rustc-hash` | `2.1.5` | `github:rust-lang/rustc-hash` | build-only | Fast hashing used by bindgen during PipeWire bindgen build (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa-sys@0.10.1 -> bindgen@0.72.1 -> rustc-hash@2.1.5 | 208+88 lines/7 files |
| `system-deps` | `7.0.8` | `gdesmott` | build-only | System dependency discovery library executed by libspa/libspa-sys/pipewire-sys build scripts (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 -> system-deps@7.0.8 | 3992 lines/24 files |
| `version-compare` | `0.2.2` | `timvisee` | build-only | Version comparison used by system-deps at build time (build-only). | voice-engine -> cpal@0.18.2 -> pipewire@0.10.1 -> libspa@0.10.1 -> system-deps@7.0.8 -> version-compare@0.2.2 | 331+153 lines/9 files |
| `windowfunctions` | `0.1.1` | `HEnquist` | audio | Window functions used by rubato audio DSP. | voice-engine -> rubato@5.2.0 -> windowfunctions@0.1.1 | 1019 lines/8 files |

### Group C notes

- `opusic-sys` 0.7.9 shows **629,654 lines / 495 files** because it vendors bundled libopus C sources plus bindings; a practical review is the build script + pinned libopus source/hash + FFI wrapper surface rather than line-by-line vendored C.

- Platform-only rows: Android `jni*`, `ndk*`, `num_enum*`, `android_system_properties`; Apple `coreaudio-rs`, `objc2-*`, `dispatch2`. They remain in the lockfile/all-target vet graph.

- Build-only rows (`annotate-snippets`, `cfg-expr`, `clang-sys`, `itertools`, `libloading`, `minimal-lexical`, `nom` 7.1.3, `rustc-hash`, `system-deps`, `version-compare`) run during build/bindgen/system-deps generation and do not ship in the runtime audio path.

- No crypto crates are in the current M1 unvetted set (crypto dependency is deferred to M2).

