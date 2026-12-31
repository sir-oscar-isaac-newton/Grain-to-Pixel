# 0034. A scan's automatic levels leave out the film holder, with a margin above white

- Status: Accepted; guards of the scans (point 7) set again by [0035](0035-no-roll-balance.md), which also takes the roll's colour balance out of the app, so what is said of it below no longer holds
- Date: 2026-12-30

## Context

Every LS-50 scan has the opaque strips of the film holder down both long sides, inside the automatic crop. They are denser than any picture, so they set the automatic white point at a density of about 2.2 where the picture alone gives 0.4 to 1.8, half of the values below 1.0, and the picture came out dark and flat. [ADR 0025](0025-levels-on-film-only.md) left scans like that by the owner's decision, and [ADR 0028](0028-clear-light-on-scans.md) kept it. R-08 found the strips to be the main fault of today's points on scans ([ADR 0033](0033-no-points-rule-from-nikon-scan.md)), and the owner decided to leave them out (P-47). This amends 0025 and 0028.

## Decision

1. On scans (`FrameKind::ScanRgbIr`) `gtp-negative::holder_edges` finds the strips, and the automatic black and white points (per channel and combined), the channel weights and the colour balance are measured without them. The crop, the preview, the histogram and the export still show them. Colour and black-and-white rolls are treated alike: a strip is never picture.
2. **The search is that of the camera carrier (ADR 0025), on the whole scan** instead of the crop; the mask is then cut to the crop. The holder reaches the edges of the scan, so a crop well inside the strips has nothing masked, however dense its own edges are.
3. **A strip is narrow and even.** A band takes at most 10 % of the way across the scan and its level varies by at most 0.2 (a camera carrier: 40 % and 0.4). The strips of the LS-50 take about 3 % each. This tells a strip from a dense sky that touches it, and from the bright sky and ground of a scan that has no holder.
4. **The two strips may differ by 0.6 in level** on the long sides, against 0.35 for a camera carrier: more stray light reaches one than the other. The largest difference measured is 0.36.
5. The mask is joined with that of the clear scanner light (ADR 0028). When both together would leave less than a quarter of the crop, the light alone is left out, as before. The holder is found without a trusted film base; the light still needs one.
6. **Every scan's automatic white points get 0.10 in density on top**, one fixed margin, whether or not strips were found. The owner picked it from pictures the app made with 0, 0.05, 0.10 and 0.20.
7. **The quality guards of the LS-50 scans are set again**, with the owner's approval, since the old Neutral one held only because the strips darkened the picture. Median and 95th percentile of ΔE2000: Neutral <= 24 and <= 39 with 11 of 12 frames compared (was 17 and 29), Frontier <= 17 and <= 29 with 12 of 12 (was 24 and 50 with 8). This replaces [ADR 0027](0027-compared-frames-guard.md).

Measured on 114 LS-50 scans of 12 rolls, through the app's own import (levels, the roll's grey-world balance, the look), without the strips. "Over 1 %" counts scans with a channel at 255 in more than 1 % of the picture. The rows for the other margins were measured before the limits of point 3 were tightened, which changed the 0.10 row by one scan:

| Margin | Neutral, median L* | Neutral, over 1 % | Frontier, median L* | Frontier, over 1 % |
|---|---|---|---|---|
| Before (strips count) | 50.5 | 0 | 4.1 | 0 |
| 0 | 73.2 | 109 | 38.0 | 97 |
| 0.05 | 71.7 | 101 | 34.2 | 51 |
| **0.10** | **70.2** | **66** | **30.5** | **13** |
| 0.20 | 67.6 | 14 | 24.8 | 11 |

Rejected:

- **A fixed margin of the crop.** The strips differ in width from scan to scan, and a crop set by hand may not hold them.
- **Searching the crop only.** The dense edge of a picture whose strips are cropped away can pass for a strip.
- **The limits of the camera carrier for depth and evenness.** On made-up scans a sky within 0.4 of the strip it touches was masked with it and went far past white, and so were the sky and the ground of a scan without a holder.
- **Finer cells or no margin cell in the mask.** Finer cells lost the strips on some scans; without the margin cell a sliver of strip stayed on some.
- **A margin of 0.20.** It clips less in Neutral, but takes Frontier down by another 6 in L*.

## Consequences

- The strips are found on 114 of 114 scans, on both long sides and never on a short one, and no picture was taken for a strip.
- Against a cut read by eye, the white points agree within 0.02 on 96 scans. On the other 18 they are up to 0.09 lower, because the mask also takes a few pixels of picture. They are listed in [benchmark.md](../docs/research/benchmark.md), "After P-47".
- **At the white point itself no channel of any scan has more than 0.5 % of the picture above it** (up to 1.3 % without the margin). What clips on screen beyond that is made by the roll's colour balance, which moves channels past white. Small rolls and scenes with one strong colour are the worst, up to 39 % of one channel. The balance is not part of this change.
- A scan without strips in its crop, and a scan from another scanner, keeps the levels of its whole crop plus the margin, so it comes out slightly darker than before.
- Camera captures are unchanged. Scans already imported keep their points until Auto levels is run again. **A roll that already has a colour balance keeps it**, also then and for frames added later (ADR 0011), so on such a roll the new points meet a balance estimated while the strips counted.
- **The Frontier look on scans comes much closer to Nikon Scan, the Neutral look moves away** (22.9 to 15.9 and 15.7 to 22.5 in median ΔE). Neutral is linear and Nikon Scan has a tone curve; the strips used to darken Neutral by about the same amount.
- **Known limits:**
  - No real black-and-white scan was at hand, so that part is tested on artificial images. All scans are from one scanner and holder.
  - A very dense sky that touches a strip and is within 0.2 of its level is not told from it. A narrow one is masked with the strip and goes past white; a deep one makes the search find no strip, so the picture is as dark as before. No sample scan is like this: the strips read about 2.2, the densest picture 1.8.
  - A scan without a holder whose two long sides both have a dense, even, straight band of less than 10 % of the way across loses those bands from the measurement.
  - The mask reaches a few pixels past a strip, so a crop that ends right beside one loses that much from the measurement.
