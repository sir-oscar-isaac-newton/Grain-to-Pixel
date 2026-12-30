# 0033. No automatic points rule from Nikon Scan yet

- Status: Accepted
- Date: 2026-12-30

## Context

R-08 asked for an automatic rule for the black and white points of a colour negative scan, and a colour matrix for the LS-50, that come close to Nikon Scan 4 on film stocks they were not built from. P-45 would build them into the app.

The mark was fixed before the measurement: a median difference of at most 5 (CIEDE2000), a worst frame better than today's, and no frame more than 2 worse than today. "Today" is the app's percentiles with one shared shift and scale learned like those of the rules.

Seven rules were scored with each film stock held out. Four were planned. Three (R5 to R7) were added after the first run, so they were judged on 30 new pairs of five C-41 stocks, two of them new to the measurement, with rules and settings frozen before those scans were read ([benchmark.md](../docs/research/benchmark.md), "How Nikon Scan sets the points").

| 30 new frames, fitted matrix | Median | Worst |
|---|---|---|
| Best points per frame (the ceiling) | 0.8 | 1.5 |
| Today's percentiles, scaled | 16.9 | 31.2 |
| R1 film base and fixed proportions | 12.4 | 21.3 |
| R2 neutral greys | 11.4 | 22.2 |
| R3 blend of R1 and today's | 12.0 | 21.9 |
| R4 balance shared by the roll | 16.8 | 31.3 |
| **R5 percentiles of the picture without the holder** | **6.9** | **13.0** |
| R6 R5 with steadier proportions | 6.9 | 13.0 |
| R7 R5 with the balance shared by the roll | 7.8 | 15.6 |

## Decision

1. **No rule passes, and none is built.** R5 is the best and meets two of the three conditions, but its median is 6.9 against 5. The mark is not moved after the fact.
2. **No matrix is recommended.** The fitted matrix lowers the ceiling (0.8 against 2.2 with the app's), but with R5 it is closer on only 17 of the 30 new frames and worse on Ektacolor 400 (8.2 against 5.6). It is worth having only with better points.
3. **The target stays** at a median of 5 with the same two conditions, for any later rule. It must be judged on pairs that no one has used: the 30 are spent.
4. **P-45 does not start as written.** It depends on a rule from this issue.
5. **Recommended to the owner as an issue of its own: leave the holder strips out of the automatic levels of scans.** Leaving them out, with no other change, takes the median from 28.6 to 9.8 (from 29.1 to 11.7 with the app's matrix). This would reverse the owner's decision in [ADR 0025](0025-levels-on-film-only.md), which [ADR 0028](0028-clear-light-on-scans.md) kept, so nothing changes until the owner decides. See the caution on brightness below.

Rejected:

- **Building R5 because it is much better than today's.** Most of its gain is the holder strips, which need no rule. Its shift and scale belong to a tone curve that the app does not have and does not want.
- **Moving the mark to 7.** It was set to mean "close to Nikon Scan". On Ultramax (9.5) and Ektacolor 400 (8.2) R5 is not close.
- **Tuning the balance on the 30 frames.** The error left on those two stocks is mostly channel balance, but a fix found on these frames could not be judged on them.

## Consequences

- The app does not change. The measurement stays in the repository as `benchmark points`, so another rule can be tried when there are new pairs.
- **Every score includes Nikon Scan's tone curve**, which the app will not copy. A rough check without it, with the app's matrix and linear tones, turned the order around: today's 19.0, the picture without the holder 22.4, R5 26.1, because the picture came out much too bright. With one exposure fitted per frame R5 led again (9.4 against 13.7). An issue about the holder strips must therefore check brightness and highlight clipping in the app's own render, not these scores.
- **Known limits:** one scanner, one owner's film. The new pairs are all C-41, so the ECN-2 results rest on the earlier frames. Resampling the 30 frames puts R5's median between 4.8 and 8.0. R5 leaves out the holder with a fixed margin of the crop, not by finding it.
