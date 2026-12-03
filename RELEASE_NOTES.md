# Rraw v0.6.0

## Highlights

- **Darkroom, Color & Film Emulation** — History tab with persistent snapshots and virtual copies; `ACEScg` 8-band HSL and Point Color with eyedropper; `ACEScg` film grain, halation, and bloom (CPU + GPU Stage 5 parity).
- **AI Masking & Retouching** — Granular AI person-region masks, interactive freehand lasso / SAM point prompts, boolean mask blend modes (Add, Subtract, Intersect), auto-enabled mask overlays, and AI contextual inpainting & multi-image compositing.
- **Culling, HDR & Panorama** — Synchronized 2-up and 4-up compare culling view (`C` shortcut), HDR exposure-bracketing merge, and panorama stitching.
- **DAM & Export** — Multi-criteria photo filtering, Smart Collections, export presets, and PNG watermark picker with i18n support (`en`, `fr`, `es`, 840 keys).
- **Tethering (Watched Folder + USB/PTP Discovery)** — Watched-folder live capture (`TetherController`) and pure-Rust USB/PTP camera discovery (`nusb` enumeration).
- **Hardening & QA** — Checked VC-5 decoder bounds, atomic PTP capture loop writes & session cleanup, zero-allocation parallel preview histogram reduction, and modularized UI panels; **808 tests passing**, 0 Clippy warnings (`-D warnings`), and 0 `unwrap`/`expect`/`panic!` in `src/`.

## Known Limitations

- **USB/PTP Tethering is Discovery-Only in v0.6.0** — Connected USB/PTP cameras are enumerated via `nusb`, while live USB bulk/interrupt shutter-capture streaming requires hardware-specific transport wiring across camera vendors and is not yet active in `v0.6.0`. Use **Watched-Folder Tethering** for live studio capture.

## Installation

| File | Description |
|------|-------------|
| `Rraw-v0.6.0.dmg` | macOS installer (Apple Silicon) |
| `Rraw-v0.6.0.dmg.sha256` | SHA-256 checksum for integrity verification |

**Requirements:** macOS 14 (Sonoma) or 15 (Sequoia) on Apple Silicon.

```bash
# Verify download integrity
shasum -a 256 -c Rraw-v0.6.0.dmg.sha256
```

## Upgrade Notes

No manual migration steps required. All `.rraw.json` sidecar recipes, SQLite cache databases, layout preferences, and grading presets remain backward-compatible with `v0.5.0`.
