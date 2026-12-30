# M4 Cargo Vet exemption review (2026-12-30)

Explicit user authorization: on 2026-12-30 the user instructed **"exempt tauri"**
for the M4 desktop dependency tree.

- Command used: `cargo vet regenerate exemptions --locked --frozen`.
- Effect: 283 new version-specific exemptions were added to
  `supply-chain/config.toml` for locked crates in the Tauri desktop dependency
  tree (including Linux GTK/WebKit, Windows/WebView2, macOS/objc, WASI/WASM, and
  build/codegen crates present in the all-target lockfile). All new entries
  received a note recording the explicit user approval, the version-specific
  scope, and that this is not a security audit or certification.
- Existing M1/M2/Group B/Group C exemptions and all peer audit imports were left
  intact (no existing notes were changed or removed, no publisher trust or
  `certify` records added).
- Result: `cargo vet --locked --frozen` passes:
  `Vetting Succeeded (95 fully audited, 353 exempted)`.
- Residual risk: these exemptions are a user-approved risk acceptance, not a
  review of Tauri, wry/tao, GTK/WebKitGTK/WebView2 bindings, or the broader
  desktop dependency tree. Many locked entries are platform-specific crates not
  built on the current Linux target but present in the all-target lock graph.
  Reassess on version, feature, target, or code-path changes; `cargo deny` and
  `cargo audit` continue to run independently (0 RustSec advisories in 453 locked
  dependencies against the offline advisory snapshot).
