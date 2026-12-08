# Rraw v1.0.0

## Highlights

- **CoreML ANE Neural Acceleration & AI Models Manager** — ANE chroma-first neural denoise (`denoise_cfa` / `denoise_rgb`), ANE neural sharpening (`sharpen_rgb`), ANE AI semantic & interactive SAM mask segmentation (`semantic_segmenter` / `sam_segmenter`), centralized AI Models Manager modal, and deterministic CPU fallbacks.
- **High-Precision Demosaicing & Color Science** — Bayer RCD and Fujifilm X-Trans 3-pass Markesteijn demosaicing, ISO/EXIF Auto Denoise with export ANE threshold, 120 Hz GPU Micro-Detail, ACEScg Color Wheels & 8-Band Tone Equalizer, standalone ACEScg `RangeMask` (`Shift + R`), Adobe `.lcp` lens & `.dcp` camera profiles, and read-only `.xmp` & IPTC keywords.
- **Federated Library, Semantic Search & Triage** — Global `library.db` index with virtualized 50,000-photo grid (`G` / `Cmd+G`), background filesystem watcher, offline Multilingual Dual-Encoder CLIP (`mobile_clip` + `mobile_clip_text` with pure-Rust WordPiece tokenizer), 8-band pigeonhole pHash duplicate detection, and sharpness triage.
- **Multi-Target Export & Pure-Rust PDF Contact Sheet** — `ExportTargetMode::ContactSheetPdf` (pure-Rust PDF 1.4), multi-target preset groups (`archive_web`, `client_delivery`), and `rraw-cli` batch & contact-sheet workflows.
- **Hardening & QA** — **893 tests passing** across 120 suites, 0 Clippy warnings (`-D warnings`), 0 `unwrap`/`expect`/`panic!` in `src/`, 11/12 crates enforcing `#![forbid(unsafe_code)]`, and 0 CVEs (`cargo audit` / `cargo deny`).

## Known Limitations

- **USB/PTP Tethering is Discovery-Only in v1.0.0** — Connected USB/PTP cameras are enumerated via `nusb`; live USB bulk/interrupt shutter-capture streaming is deferred to post-1.0 due to proprietary vendor protocols. Use **Watched-Folder Tethering** for live studio capture.

## Installation

| File | Description |
|------|-------------|
| `Rraw-v1.0.0.dmg` | macOS installer (Apple Silicon) |
| `Rraw-v1.0.0.dmg.sha256` | SHA-256 checksum for integrity verification |

**Requirements:** macOS 14 (Sonoma) or 15 (Sequoia) on Apple Silicon.

```bash
# Verify download integrity
shasum -a 256 -c Rraw-v1.0.0.dmg.sha256
```

## Upgrade Notes

No manual migration steps required. All `.rraw.json` sidecar recipes, SQLite cache databases, layout preferences, and grading presets remain backward-compatible with `v0.6.0`–`v0.9.0`.
