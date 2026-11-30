# Rust layout

- Keep one Cargo package. `src/main.rs` is the only `.rs` file directly under `src/`; it parses CLI commands and delegates. Put every other module in a subdirectory, including `src/trigger/` even when it contains only `mod.rs`.
- `src/trigger/` owns candidate and Tab decisions; `src/skills/` owns discovery, deduplication, and safe traversal; `src/replace/` owns mode selection and delivery preparation. None of these modules depend on Windows or GPUI.
- `src/platform/windows/` owns keyboard events, clipboard delivery and restoration, background lifecycle, tray, and login startup. `src/ui/` owns the GPUI capsule. Add modules as their behavior lands, not as empty placeholders.