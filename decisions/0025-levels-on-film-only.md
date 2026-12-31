# 0025. Automatic levels are measured on film only in camera captures

- Status: Accepted; amended by [0028](0028-clear-light-on-scans.md): clear scanner light is left out of scans, and by [0034](0034-holder-strips-out-of-scan-levels.md): so are the holder strips
- Date: 2026-12-22

## Context

A film carrier in the crop of a camera capture is the densest thing in the picture, so it sets the automatic white point, and the picture comes out dark and flat. On two flat-fielded D600 frames of the sample roll the white points were 3.5 to 6.0 density where the film alone gives 1.0 to 1.8. The flat field already leaves the carrier out of its own cell means (ADR 0021); the levels and the colour balance did not.

A mask that only looks for dark areas fails, because a dense sky can be as dense as a carrier (three frames of the D600 roll have a sky at the crop edge below 8 % transmittance in red). Measured on 28 D600 readings without carrier, 28 LS-50 readings (their holder stood in for a carrier) and made-up frames, with a manual cut of the carrier as the reference:

| Mask | Result |
|---|---|
| The film area the base finder uses (edge-connected) | 4 of the 28 D600 readings without carrier change (up to 0.08); 19 of the 28 LS-50 readings are off by more than 0.05 (up to 0.29) |
| Dark cells filled in from the edge, below 8 % transmittance | 17 of the 28 without carrier change (up to 0.15); 22 of the 28 LS-50 are off |
| The same below 1.6 % | Nothing without carrier changes, but the two D600 frames are off by up to 0.41 and all 28 LS-50 by up to 1.45 |

On made-up frames both kinds of mask miss 7 to 24 of 36 cases at each level of stray light.

## Decision

`gtp-negative::unlit_edges` finds the unlit carrier as **straight dark bands along the sides of the crop**. The automatic black and white points (per channel and combined), the channel weights and the colour balance are measured with those pixels left out (NaN in a copy, which the estimators skip). The preview, the histogram and the export keep them.

1. The crop is cut into cells of about 1/128 of the picture's shorter side (at least 3 pixels). A cell's level is the density of the brightest channel of its median, above the 1st percentile of the crop, capped at 2.5. It is relative, so a wrong or guessed film base does not change the bands found (only the test for bare light in rule 4 reads the base).
2. From each side every line of cells is followed inwards while it is dense (0.7 above the bright end) and even. The ends of the runs must lie on a straight line.
3. **A band counts only when the opposite side has a band of about the same level** (within 0.35), in the crop or else in the whole picture, which covers a crop that cut one side of the carrier off. A carrier surrounds the film; a dense sky lies on one side of it. Without this rule a sky is a straight dark band like any other.
4. **No lit film may adjoin the side from outside.** The picture beyond the side of the crop is read outwards in strips 2 pixels thick, in pieces one cell long, up to a tenth of the picture. A piece finds lit film when its first lit strip lies within one cell of the side, or has dark strips again farther out (a rebate with the carrier behind it), or is followed up to the edge of the picture by nothing brighter than 1.4 times the film base (a rebate the capture cuts off). A side is refused when most of its pieces find it. A rebate of 3 pixels or more is seen wherever it falls on the grid, and bare light past the outer edge of a carrier does not count, since it is brighter than film and nothing dark lies beyond it. A crop on the frame leaves lit rebate beyond a dense picture edge, which tells the two apart; without this check the dense last step of a wedge was masked because the carrier on the far side of the picture vouched for it.
5. The soft edge and one cell of margin are added. When less than a quarter of the crop would remain, nothing is masked.

With no band the frame is measured bit for bit as before.

**Scanner frames are left as they are**, by the owner's decision. Every LS-50 sample scan has an opaque holder strip down both long sides, about 2.5 % of the width each, with densities of 2.0 to 2.6 (the infrared plane reads about 0.011 there). Those strips set today's white points, 2.04 to 2.61, where the film alone gives about 0.3 to 1.6, so LS-50 pictures come out darker and flatter than they would with the mask. `PipelineInput` carries the frame's kind for this; it has no default, so no caller picks one by accident.

## Consequences

- Camera captures with a carrier on two opposite sides get the levels of their film. On the two D600 frames above the white points agree with the manual cut within 0.01, and the other 28 D600 readings are unchanged. Read as camera captures, the 12 LS-50 sample scans also agree within 0.011 with a manual cut of the holder strips, so the method finds the holder as it finds a carrier.
- **Known limits** (the figures are from made-up frames):
  - With no rebate between the carrier and a dense edge of the picture (no rebate at all, or, as in the usual 35 mm layout, rebate only left and right with the carrier against the top and bottom), the two run into one. If the joined band is straight and has one across from it, the edge is taken for carrier: the white point drops, by 0.3 to 0.6 density for a flat sky and by up to about 2 for one that thins towards a sharp horizon over very thin land, and highlights blow out. If it is not (a sky a little thinner than the carrier, or a deep one), that side forms no band, nothing vouches for the side across from it, and the whole carrier can stay in: white stays up to 0.4 too high, as before.
  - A sliver of carrier about one cell wide or less (8 pixels of a 1600 px picture) along a side of the crop forms no band and stays in. A crop that starts just inside the carrier's soft edge can so keep white too high, by up to 0.85 on the D600 captures; it is never worse than without the mask.
  - Stray light that brightens the carrier slowly towards the film (glare of 1 % of the film base or more, falling off over 40 to 100 pixels of a 1600 px picture) leaves the inner part of the carrier in: white stays 0.15 to 0.64 too high. A run that followed the slow fall down to a step into lit film cleared every such case, but did worse on 864 made-up captures of skies that thin towards the horizon: the worst white point was off by -2.8 instead of -2.3, 68 instead of 8 were off by more than 1.5, and 42 that are right now were not masked at all. Over-masking is the worse fault, so it was dropped.
  - A carrier on one side only, or on two adjacent sides, is not masked. The frame keeps today's dark, flat result.
  - A strongly curved or tilted carrier is masked only in part (off by about 0.1 density at 1 to 3 degrees of tilt or 6 to 24 pixels of bend).
  - Much stray light: a carrier less than 0.7 density below the film's bright end is not dense enough to be found.
  - Light that shows within about a cell (0.8 % of the shorter side) beyond the side of the crop, or with something dark again beyond it, keeps the carrier from being masked.
  - Rebate, sprocket holes and bare light stay in the crop and can still set the black point; only unlit areas are left out.
  - The constants were tuned on one D600 roll and one set of LS-50 scans. There are no real black-and-white or 35 mm camera captures among the samples.
- The benchmark's reference report changes for camera frames with a carrier in the crop. The Frontier look (ADR 0009) appears to have been fitted with these two frames among its ten, while their levels were broken with the flat field; refitting it is left for later.
