# 0035. Scans get no automatic colour balance

- Status: Accepted
- Date: 2026-12-30

## Context

[ADR 0011](0011-colour-balance.md) gave every roll of scans one automatic colour balance, the median of its frames' grey-world estimates. It was chosen while the strips of the film holder still set the white points. Since [ADR 0034](0034-holder-strips-out-of-scan-levels.md) they no longer do, and the balance mostly had been making up for them. Now it adds casts and pushes channels past white. This replaces 0011.

Measured on 114 LS-50 scans of 12 rolls after P-47. "Cast" is the distance of the picture's mean a\* and b\* from Nikon Scan's (Neutral look), averaged over the scans; "over 1 %" counts scans with a channel at 255 in more than 1 % of the picture:

| Balance | Cast | Over 1 % |
|---|---|---|
| **Off** | **9.1** | **12** |
| One per roll, grey world (ADR 0011) | 16.1 | 62 |
| One per roll, near-neutral areas | 15.6 | not kept |
| One per frame, grey world | 17.7 | not kept |

## Decision

1. **The app estimates, stores and applies no colour balance.** The automatic recipe of a scan leaves the three colour axes at 0, as that of a camera capture always did: on import, in the scan job, in the analysis of Develop, and for thumbnails and exports of a scan without a saved recipe.
2. **A balance already stored on a roll is not applied any more.** It stays in the library, and so do the columns of migration 0008; no migration takes them out.
3. **Saved recipes do not change**, also those the old balance was written into. **"Re-run auto levels" clears it**: when the three axes of a frame are exactly the balance stored on its roll, they go to 0 with the new points. Axes the user moved stay, and so does every other colour setting. Undo brings all of it back.
4. The code leaves the app, with the warning `BalanceSkipped` and the list of rebalanced frames in the result of an import. The estimators stay in `gtp-edit` for the benchmark tool (`benchmark report --balance`), so they can be measured again.
5. **The quality guards of the LS-50 scans are run with the balance off** and set again, with the owner's approval. Median and 95th percentile of ΔE2000: Neutral <= 23 and <= 39 with 11 of 12 frames compared (was 24 and 39), Frontier <= 13 and <= 27 with 12 of 12 (was 17 and 29). This replaces point 7 of ADR 0034.

Rejected:

- **Always setting the axes to 0 with "Re-run auto levels".** It would undo the user's own colour edits. Leaving the old balance would be worse than before: new points with a balance made for the old ones.
- **Balancing every frame by itself, or from near-neutral areas.** Neither is a real improvement on the median of the roll.
- **Using a stored balance on the rolls that have one.** New frames would match the old ones of that roll, but carry a cast estimated while the strips counted.

## Consequences

- **106 of 114 scans come closer to Nikon Scan in colour, 8 move away**: Ultramax400 0006 (9.4 to 23.2) and seven of the eight Ektacolor160 scans (by 0.4 to 3.8). Both Ektacolor160 rolls are worse on average (5.0 to 8.1 and 8.7 to 9.9), the other ten rolls better. The list is in [benchmark.md](../docs/research/benchmark.md), "After P-48".
- Ten scans clip more than before, of those over 1 %: nine of 250D, up to 5.3 % of one channel, and Ektar100 0003 (7.3 to 7.7 %).
- **On a roll imported earlier, new frames do not match the old ones**, whose recipes hold the balance, until "Re-run auto levels" is pressed on the old ones. One whose axes the user moved keeps them, balance included, until they are reset by hand.
- The black and white points are set per channel, so a scene with one strong colour is still made too neutral. That is not new, and a balance did not help there.
- Camera captures and black-and-white rolls never had a balance and do not change.
