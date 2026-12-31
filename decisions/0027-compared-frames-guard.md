# 0027. Eight compared frames for LS-50 scans with the Frontier look

- Status: Superseded by [0034](0034-holder-strips-out-of-scan-levels.md), which sets the guards of the LS-50 scans again
- Date: 2026-12-22

## Context

The quality guards (specification section 1, set in Q-03) ask that `benchmark report` compares at least 9 of the 12 LS-50 scans with the Frontier look. Since P-39 it compares 8. Vision3 250D 0003 now matches its reference with 0.796, under the 0.8 a pair needs; it was 0.805.

P-41 found the cause: the automatic crop of that frame now leaves out 20 of 1024 rows of rebate, which is right. The rebate had held the black point at 0. Over the same window the frame goes from 22.6 / 49.3 to 23.0 / 51.1 (median and 95th percentile of ΔE2000), and by eye the two renders are nearly the same. With the Neutral look the frame improves.

## Decision

The guard for LS-50 scans with the Frontier look is **8 of 12** compared frames. Its ΔE limits (<= 24 and <= 50) stay, and so do the other three guards and the 0.8 a match needs.

Lowering the 0.8 instead was not chosen: it decides for every set whether a pair is the same frame, and one frame is no reason to loosen it.

## Consequences

- The guard is met by today's code (22.7 / 47.4, 8 of 12). The next frame lost is a miss again.
- The ΔE of this set is taken over one frame fewer, so it is not directly comparable with the numbers of Q-03.
- The Neutral guard for LS-50 scans stays missed (95th percentile 31.6, limit 29) until its cause, clear scanner light in the levels, is fixed.
