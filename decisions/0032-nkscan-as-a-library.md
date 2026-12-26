# 0032. Drive the scanner with the nkscan library, not its command line

- Status: Accepted (the author chose option A on 2026-12-26, issue R-06 / GitHub #199)
- Date: 2026-12-26

## Context

[ADR 0003](0003-ls-50-via-nkscan.md) preferred the `nkscan` crate and fell back to its command line, because the crate's API was changing. `gtp-ingest` therefore runs an `nkscan` 0.17.0 program that the user installs.

The roll contact sheet (H-13) lets the user move the frame grid when the detected frames are off. The command line can only pick detected frames; the library scans any rectangle. R-06 measured that on the author's LS-50 with nkscan 0.22.0 ([docs/research/nkscan.md](../docs/research/nkscan.md), "Frame positions (R-06)"): nine moved scans came back complete, 2 to 71 scanner addresses (at most 0.45 mm) earlier than asked for and never later, and the frame returned to its place afterwards. A 36 mm picture leaves about 0.9 mm on each side of the scanned rectangle.

The options were the crate inside the app (A), a flag in the command line, upstream or in a fork of our own (B), and the command line as it is, with a grid that only selects frames (C).

## Decision

1. **`NkscanSource` uses the `nkscan` crate**, pinned to an exact version, starting at 0.22.0, without its `cli` feature. Only `gtp-ingest` depends on it, in one module, behind the `ScannerSource` trait, so another backend stays possible.
2. **The workspace moves to Rust 1.101**, which nkscan 0.22 needs.
3. **Moved frames are asked for by their top address.** The adapter owns the correction for the early landing (about 35 addresses later, to be confirmed on the scanner) and refuses a top before the first perforation reading.
4. **The dust cleaner of nkscan is not used.** Dust removal stays our own (`gtp-edit`).
5. **Its origin is settled before a release contains the crate.** nkscan is licensed MIT OR Apache-2.0, but the module `dust.rs` describes itself as an implementation following openICE, which is GPL-3.0, and quotes constants from Nikon's `ICEDLL.dll`. It is part of the library whatever the features. The ways out are an answer from the author of nkscan, a feature that leaves the module out (offered upstream), or a copy of the crate without it. Until then the change may land in `develop` but not in a release.

The change itself is a separate issue; R-06 changes no production code.

## Consequences

- The grid of H-13 can steer the scanner instead of only selecting frames, and `column_addresses` gives the exact address of each column of the preview strip.
- Nobody installs `nkscan` separately, and the version check, the `GTP_NKSCAN` variable, the temporary files and the reading of log lines go.
- A cancel stops the scan at a safe point instead of killing the process, and the preview ends by itself.
- The autofocus aims at the middle of the frame; 0.17.0 aimed at the left edge on the LS-50.
- Four crates are new to the app, all MIT or Apache-2.0: `nkscan`, `nusb`, `fearless_simd` and `pollster` (or another way to wait for the async API). A few others come in a second version. The third-party notices are made again.
- A crash or a hang in the scanner code is now inside the app and not in a process of its own, so the adapter needs its own time limits.
- The API still changes between releases: an update of the pinned version is a change of its own, tried on the scanner.
- Windows still needs the WinUSB driver, and VueScan's driver still has to be put back to use VueScan.
- Untested so far: positions far into a long roll, a moved frame at 4000 dpi or with infrared, and the 0.22 library on macOS.
