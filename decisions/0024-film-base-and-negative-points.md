# 0024. Black and white points below 0, the film base from the border of the film area, and a better base for a roll

- Status: Accepted; hand-set bases moving no points superseded by 0026
- Date: 2026-12-21

## Context

Captured frames came out black. A camera frame that shows carrier but no clear rebate could have its film base measured from the carrier's stray light, 95 % or more too dark in synthetic captures. The base is the point of density 0, so every density of the film was then negative, and the black and white points, limited to 0 to 10, could not follow: the picture was crushed, in the worst case to solid black. With carrier all round and no stray light the measurement failed with an error, which stopped an import or a capture.

## Decision

### Range of the points

The black and white points run from -10 to 10 in the recipe, the automatic levels (colour and combined), the pickers and the Develop sliders. The defaults stay 0 and 1, and white stays at least 0.001 above black. A recipe with points from 0 to 10 is unchanged.

`D = -log10(T / base)` and `P = max(0, (D - black) / (white - black))`, so a base that is wrong by a factor moves all densities of a channel by the same amount. Points fitted to it move by that amount too, and the picture is the same.

Exception: a sample that is exactly 0 (or below) is floored at a normalized transmittance of 1e-6, density 6, whatever the base. It stays white only up to that floor, that is while the white point is at most 6. If 0.5 % or more of the frame is 0, the automatic white point is 6 for any base while the black point moves, so refitted levels give another picture. When the points of such a frame move to a brighter base, the white point passes 6 and the samples of 0 turn darker than white (with 2 % of them, to 0.96, 0.89 and 0.82 of white for a new base 1.8, 5 and 20 times the old one); every other sample stays as it was. Normalization also floors the base at 1e-6.

### Measuring the base

`auto_film_base` (crate `gtp-negative`, module `auto_base`) works on the 1600 px proxy. Lengths scale with the shorter side.

Clipping is judged on the light the sensor recorded. A frame that was divided by a flat field is measured with that flat field's grid (`auto_film_base_lit`): a value is clipped when the value times the grid's share of the centre's light reaches 0.98 in all three channels. Clear film that the division lifted above 1 is therefore film, and clipped bare light where the light was brighter than at the centre is not. Every measurement of a flat-fielded frame takes the grid: import, capture, measuring again after a flat field, Develop, thumbnails, export and the benchmark tool. A frame the flat field was not applied to (another size, or a scan) takes none.

1. Non-finite samples count as 0. An image whose shorter side is under 48 px gets the 99th percentile of each of its channels, with confidence 0.
2. The image is cut into cells of 1/128 of the shorter side. A cell is film when it is not clipped (bare light, hot pixels) and its brightest channel is above 8 % of the 99th percentile. The film area is the largest connected group of such cells; under 10 % of all cells gives the guess.
3. From each side of the film area, thin segments along the side (1/500 thick, 1/40 long) are measured from just outside the film edge to 12 % of the film's shorter side inwards. A segment is even when no channel's median absolute deviation exceeds 8 % of its median, and it is not clipped. Each block along the side offers its brightest even segment. Pixels right of or below the last whole cell belong to no cell, so where the film reaches that cell the search on that side starts at the image's edge: a thin rebate can lie entirely in those pixels.
4. A side has a rebate level when at least 40 % of its blocks (and at least three) reach it within 6 %; the brightest such level counts. The base is the per-channel median of the blocks of all sides within 6 % of the brightest side.
5. The base must be at least 0.95 of the 99th percentile of the film cells' brightness (the mean of the channels), and in every channel at least 0.90 of the film cells' 99th percentile of that channel. Confidence is evenness times separation from the interior times the share of the side covered.
6. Without a rebate the base is the per-channel 99th percentile of the film area's pixels that are not clipped (1.0 for a channel with nothing above 0), with confidence 0.

Every RGB image gets a base that is finite and above 0; only an image that is not RGB is an error. A base sampled by hand is measured as before.

There is no rule that tells unclipped bare light from rebate by its colour. The one that was tried relies on the orange mask, so it does nothing for black-and-white film, its margins were small, it changed nothing on the author's scans, and with constants a little off it could read a base several times too dark beside a large blue area. The owner decided against it.

### Frame detection

Frame detection compares with fixed levels (rebate about 1, carrier about 0), so it needs a base that is right. `analyze` is told whether a supplied base is trusted (`PipelineInput.film_base_trusted`): set by hand, automatic with a confidence of 0.5 or more, or picked by the user in Develop (a base sent to `develop_analyze` that is not the roll's). Densities, levels and the reported base use the supplied base either way.

A trusted base is detected with first. Unclipped bare light and sprocket holes in view would be read as the frame's own base, with a high confidence or as a guess above everything on the film. Only when the trusted base finds no frame (detection confidence below 0.5) is the frame's own base measured and tried, and taken when it does better.

A supplied guess does not decide. The scan is normalized by the frame's own measured base, so a guess that is wrong by any factor cannot move the crop. A frame whose own base has confidence 0 has no measurement to prefer: the supplied base is kept for detection, unless the frame's guess exceeds it by more than 6 % (the rebate tolerance) in a channel, which shows the supplied one is too dark for this frame.

### A better base for a roll

A roll's automatic base below confidence 0.5 is a guess. A later import, scan or capture with a higher confidence replaces it, so confidences of 0, 0.4, 0.3 and 0.9 leave 0, 0.4, 0.4 and 0.9. From 0.5 up the base stays, and a base set by hand is never replaced. Reading the roll's base, deciding and writing are one transaction (`improve_roll_film_base`).

### Points that follow the base

In the same transaction every frame of the roll that takes its base from the roll is moved: for each channel `log10(new / old)` is added to the black and the white point, so the picture stays the same. Both bases are first held within 1e-6 to 65535, as normalization reads them. A combined (black and white) inversion has one density, the weighted mean of the three, so the weighted mean of the three shifts is added to all six values. A point that would leave -10 to 10 is held at the end, its partner moving with it so the span is kept. `base.rgb` of such a recipe is the base its points were fitted to, and becomes the new base. The frames are not marked as edited and do not need a new export. A recipe made by a newer version cannot be read; it is left as it is and logged.

Setting the roll's base by hand does not move points: the user is correcting the picture. Neither does measuring again after a flat field: the pixels changed, so there is no picture to keep.

A frame analyzed before another job replaced the base is moved when it is inserted, inside the insert transaction: the base its recipe was fitted to is compared with the roll's base of that moment.

### The Develop view

The view holds a recipe, its undo steps and, for presets, copies of recipes that were made earlier. The library's writer remembers, while it is open, which bases of a roll were replaced and by what. A recipe that takes its base from the roll and is fitted to a remembered base is moved as the stored ones were. So is nothing else, and neither is a recipe with the default base and points, which were never fitted: an all-black frame can give the roll that same base as a guess.

A recipe that takes its base from the roll therefore carries, as `base.rgb`, the base its points are meant for, on screen and in the catalog. One step keeps it so (`follow_roll_base`): first the move, when the recipe is behind a replacement, and only then the roll's base of now as its label. The order matters, since the old base on a recipe is the only sign that it is behind. Points fitted to another base (picked, set by hand, of another roll) stay as they are; only the label changes. The step runs, in one go with reading the roll, wherever a recipe is opened for the screen, rendered (previews, the detail view, the pickers), saved, or copied onto frames. A preset applied to the open edit is merged and then saved at once, and the view takes the saved recipe over. In the view, "Use the roll's base" writes the roll's base, and Auto levels and the reset of a single level take the base of their analysis with the points. The view sends a base to the analysis only when it was picked on the frame; the roll's is read by the backend, so a guess that was just replaced cannot pass for a picked base.

The detail view renders on the base that was read with its recipe, and an export and a thumbnail read the roll's base and the recipe together after decoding the original, so a replacement in between cannot pair old points with a new base.

When the store's roll shows a new automatic base, the view saves the edit that is waiting, reads the frame again (once more if an edit was made while it waited) and starts the undo history again. A base that is picked by hand, such as the frame's base made the roll's default, does none of this.

Comparing the recipe on screen with the stored one was not enough: it also fires for a preset that carries another frame's base, and for a return to the roll's base after a pick by hand.

The `base.rgb` of a recipe that takes its base from the roll goes with its black and white points when settings or a preset are copied, not with the Film base group, and whatever fits new points (analysis, the film recipes) sets it.

## Consequences

- A wrong base no longer makes a black picture. It still matters where points are fixed: a roll base set by hand, settings copied between rolls, and picked bases.
- What was replaced is not kept over a restart. A preset saved while a guess was the roll's base, applied after the app was closed, is applied as it is.
- Unclipped bare light past the film edge, and sprocket holes, can be taken for the base, with high confidence: in synthetic captures about three times the true value on colour film and 1.6 times on black-and-white. The levels make up for it in the picture; the base can be picked by hand. With a trusted roll base they no longer move the crop.
- A trusted base that is wrong is believed by frame detection as long as it finds a frame with it. On the author's 15 D600 frames, with the roll's base made 20 % too dark or too bright, the worst case was one frame without flat field that got nearly the whole capture as its crop. With the roll base as measured, one flat-fielded frame's crop lies 0.015 from the reference instead of 0.009, which its own base gave.
- A dark (thin on the negative) even area along a side without rebate reads as rebate when it is nearly as bright as the film in every channel. In synthetic captures this gave a base 29 % too dark at confidence 0.85. The per-channel check of step 5 stops the case where only one channel is bright (a base over ten times too dark in another); the guess it falls back to is still dark when the frame holds nothing brighter.
- A rebate needs about two fully lit rows of pixels on the proxy. A blurred edge round a thinner one reads darker than the base.
- A frame that is black now keeps its stored points; Auto levels brings it back.
- A version of the app before this change raises a negative point to 0 when it loads the recipe.
- Analysis measures the frame's base also when the roll has a guess, or a trusted base that finds no frame (on a synthetic 1600 x 1068 proxy in a release build: 8.5 ms in the middle case, 34 ms in the slowest).
- The level sliders are five times as wide, so dragging is coarser; the arrow keys still step by 0.005.
