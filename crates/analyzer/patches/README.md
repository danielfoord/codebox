# Patched rust-analyzer crates

Copies of two `ra_ap_*` crates at the version `Cargo.toml` pins, each with one small change so
rust-analyzer works in the browser. `[patch.crates-io]` in `../Cargo.toml` uses them. Upgrading
rust-analyzer means copying the new versions here and reapplying the changes, marked `Codebox patch`:

- `ra_ap_paths/src/lib.rs` (`rooted`): on `wasm32-unknown-unknown` std treats no path as absolute, so
  `AbsPathBuf` panics on every path. A path with a root counts as absolute there.
- `ra_ap_vfs/src/vfs_path.rs` (`VirtualPath::join`): joining an absolute path gives that path, as
  `PathBuf::join` does, so `include!` finds build-script output under `OUT_DIR`.

Both are candidates for upstream.
