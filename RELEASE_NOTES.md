# Rraw v0.5.0

## Highlights

- **Lighttable & Culling** — Virtualized grid view for large libraries, pick/reject flags, color labels, vertical arrow navigation, Enter-to-develop workflow, and a compact Grid/Develop topbar toggle switch.
- **Explorer & Storage** — Persistent lazy folder tree, quick access shortcuts, hot-plug volume detection, asynchronous directory and mount scanning off the UI thread, cached explorer breadcrumbs, global `.rraw/cache.db` SQLite index, atomic LRU disk thumbnail cache, and 560x400 HiDPI thumbnails.
- **Darkroom, Color Science & Scopes** — 3-way `ACEScg` color balance (Stage 5 GPU + CPU reference), Rec.709 Cb/Cr GPU vectorscope, non-destructive spot removal & healing, nested `ACEScg` parametric L/C/h masking with interactive eyedropper, `Arc` CoW undo/redo snapshots, selective recipe paste, persistent panel/tab/curve/collapsing states, fixed-width side panels, and crop aspect & straighten vertical-line fixes.
- **Export** — `ExportResizeConfig` with custom long-edge and percentage resize options alongside 16-bit TIFF/PNG, JPEG, AVIF, JPEG XL, and ISO 21496-1 HDR Gain Maps.
- **Hardening, Performance & QA** — Decomposed `AppLayoutConfig` and `LibraryController`, split oversized modules below 1,000 lines across all 12 crates, replaced positional argument lists with parameter structs, added Criterion microbenchmarks across 5 crates, enforced `cargo-deny` (`deny.toml`) and SHA-pinned GitHub Actions, with **702 tests passing across 104 suites**, 0 Clippy warnings (`-D warnings`), 0 `unwrap`/`expect`/`panic!` in `src/`, and **91.05%** 4-crate CPU line coverage.

## Installation

| File | Description |
|------|-------------|
| `Rraw-v0.5.0.dmg` | macOS installer (Apple Silicon) |
| `Rraw-v0.5.0.dmg.sha256` | SHA-256 checksum for integrity verification |

**Requirements:** macOS 14 (Sonoma) or 15 (Sequoia) on Apple Silicon.

```bash
# Verify download integrity
shasum -a 256 -c Rraw-v0.5.0.dmg.sha256
```

## Upgrade Notes

No manual migration steps required. All `.rraw.json` sidecar recipes, SQLite cache databases, layout preferences, and grading presets remain backward-compatible.
