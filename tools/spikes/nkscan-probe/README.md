# nkscan-probe (R-06)

Finds out, on the author's LS-50, whether a frame can be scanned at a position of our own choosing, and how the roll preview's thumbnail columns map to scanner addresses. The findings and the reasoning are in [docs/research/nkscan.md](../../../docs/research/nkscan.md), section "Frame positions (R-06)".

It is outside the workspace on purpose, like `nef-probe`: it is a one-off measurement, written before the app used the nkscan crate, and must not become part of any build or CI run.

It uses nkscan 0.22.0, which needs Rust 1.101; `rust-toolchain.toml` here picks that for this folder only.

Needs the scanner on, connected through the WinUSB driver on Windows, with the roll loaded.

```bash
cd tools/spikes/nkscan-probe
cargo run --release -- all                       # everything the research note asks for, in one run
cargo run --release -- all 12                    # the same, on frame 12 instead of the middle one
cargo run --release -- table                     # only what nkscan finds, and the thumbnail column addresses
cargo run --release -- shift 2 400               # frame 2 as found, and again moved by 400 addresses
cargo run --release -- precision                 # small moves, next to what the perforation readings predict
cargo test --release                             # the measuring code, without the scanner
```

The scans are at 1000 dpi without infrared, all with the first one's exposure so that they can be compared. The output is printed and kept in `probe-out/report.txt`; the pictures are written next to it as 16-bit PGM files. The folder is git-ignored because the pictures are private, and the next run overwrites it.

The film stays in the scanner; `cargo run --release -p gtp-ingest --example coolscan_roll -- eject`, run from the repository root, takes it out.
