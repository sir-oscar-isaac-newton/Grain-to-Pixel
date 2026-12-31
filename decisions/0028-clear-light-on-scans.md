# 0028. Clear scanner light is left out of a scan's automatic levels

- Status: Accepted; amended by [0034](0034-holder-strips-out-of-scan-levels.md): the holder strips are left out too
- Date: 2026-12-23

## Context

Since P-39 the automatic black and white points may go below 0 ([ADR 0024](0024-film-base-and-negative-points.md)). Where a scan's crop takes in a strip of the scanner's light with no film in front of it, that light is brighter than the film base, so its density is negative, and the black point (the 0.5th percentile of density) lands in it. On Ektacolor400 0002 about 1 % of the crop, its last rows, is such light: black went to -0.02 / -0.30 / -0.50 in red, green and blue instead of about 0, the picture got a strong teal cast, and the Neutral limit for LS-50 scans was missed (P-41).

[ADR 0025](0025-levels-on-film-only.md) left scanner frames as they are. This amends that: scanner frames are still measured with their dark holder strips, as the owner decided, but no longer with clear light.

## Decision

On scans (`FrameKind::ScanRgbIr`), `gtp-negative::clear_edges` finds **strips of clear light along the sides of the crop**. The automatic black and white points (per channel and combined), the channel weights and the colour balance are measured without them. The picture, the crop, the preview, the histogram and the export are unchanged. Camera captures are measured as before. The roll strip preview before a scan (`services/scan_preview.rs`) analyzes the strip as a scan and follows the same rule.

1. **Clear** asks for both, on per-channel medians:
   - brighter than the film base: more than 1.4 times it (a density below -0.15, the test for bare light of ADR 0025) in **at least one channel**. A nearly clear base, such as that of Vision3 500T, leaves the light hardly brighter than film in red and green.
   - white: a raw linear value (the normalized one times the film base in use) of **at least 0.9 in every channel**. The light of the one real strip clips at 1.000 / 1.000 / 1.000. A colour film with an orange mask does not reach it, since the mask holds blue well down: the rebates of the reference scans read 0.44 and less in blue, and 0.64 with the nearly clear base of Vision3 500T.
2. Each side is cut into pieces 8 px long, and each piece is read inwards row by row with the per-channel median of the piece, so grain, dust and hot pixels do not count. The depth of a piece is the number of clear rows from the edge without a break. This works in pixels, since a strip can be one row deep.
3. A side has a strip when **at least half** of its pieces start with clear light. A strip runs along its side; the holder strips down the long sides darken about 5 % of a short side, and a tilted strip can run out before the far corner. A bright thing that touches less than half of a side stays.
4. Each of those pieces is masked as deep as its light, plus 2 px for the soft edge. A mask that leaves less than a quarter of the crop is refused.
5. **Only with a film base that can be relied on**: set by hand on the roll or on the frame, or measured with a confidence of at least 0.5, as elsewhere. Part of the test is being brighter than the base, so a guess must not decide.

Rejected:

- **Brighter than the base, without asking for white.** Film is brighter than a base that is too dark. Vision3 250D 0004 is brighter than its roll: its rebate (raw 1.000 / 0.72 / 0.44) is 1.86 times the roll's base (0.990 / 0.389 / 0.235) in green and blue, and was masked. With such a base an even, thin (shadow) area of the negative along a side, up to half of the crop in a made-up scan, was masked too and turned black.
- **Putting the floor of the points back at 0.** It removes this cast (the whole Neutral set gave 15.6 / 26.3 in P-41), but the floor at -10 is what keeps a frame with a wrong film base from going black (ADR 0024).
- **Masking every pixel brighter than the base.** Bright shadows inside the picture can read brighter than the base, and they are picture.
- **The cells of the carrier mask** (about 8 px): too coarse for a strip of one to a few rows.
- **Asking for two channels brighter than the base.** It misses light over a nearly clear base.
- **Cutting the light out of the crop.** It changes the picture, and the crop is otherwise right.

## Consequences

- Scans with no strip, scans whose base is a guess and all camera captures have the levels they had, bit for bit.
- **Only one reference scan has a strip**, Ektacolor400 0002: up to about 16 rows at its bottom edge, about 1 % of the crop. Vision3 250D 0004 has none; its own film base is 1.86 times off its roll's.
- **The roll's colour balance can move for frames without a strip.** It is the per-axis median of the frames' estimates, so a corrected estimate can change it for the whole roll. On the Ektacolor400 roll the two other frames got 1.7 and 2.0 worse in median ΔE with the Neutral look, while the frame with the strip got 12.1 better; their own levels did not change. This misses the criterion of the issue that no other scan gets more than 0.5 worse ([benchmark.md](../docs/research/benchmark.md), "After P-42").
- Frames already imported keep their points until Auto levels is run again.
- **Known limits:**
  - A scan exposed so low that bare light reads under 0.9 in a channel: its light is not found.
  - A film whose clear base is itself within 1.4 times of white in every colour (above about 0.71): light is never 1.4 times brighter than it, so none is found. It is then less than 0.15 below density 0.
  - A base that is wrong by more than the factor of 1.4, though trusted, matters only where the film itself reads near white (0.9 or more in every channel): such film along at least half of a side passes for light. A masked colour film is safe up to a large error; black-and-white film, which has no orange mask, and film with a nearly clear base are not. On made-up scans it began at a base 1.5 times too dark for Vision3 500T and for a black-and-white film whose base reads 0.6, and at 1.86 times for one that reads 0.5. No reference scan is black-and-white, so this is not measured on a real one.
  - A strip that does not start at the outermost row of the crop is not found: one dark row outside the light hides it, and so does a crop that ends inside the light's soft edge. Nor is one along less than half of its side.
  - Where a strip ends against a holder strip, a piece can be left in (one on Ektacolor400 0002), and a piece that is mostly holder keeps its lit pixels.
  - A soft edge wider than 2 px stays in part.
  - Camera captures are not searched.
  - The method is checked on one real strip (LS-50) and on made-up scans.
