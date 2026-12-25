# 0031. Daylight correction for tungsten film: a shift of the red and blue densities before the inversion, faded out at the film base

- Status: Accepted (the owner approved the plan, issue P-44 / GitHub #445)
- Date: 2026-12-25

## Context

Tungsten film such as Vision3 500T turns blue in daylight without a filter. The app could only
correct this with colour gains after the inversion, which leaves a tint in the shadows. An 85C
filter on the camera would have changed the exposure of the layers, which is a shift in density.

The owner bracketed 500T with and without an 85C filter and scanned the frames on an LS-50 (the
scans stay local). Relative to green, the shift that fits the normal and the +2 pair best is +0.065
of density in red and -0.038 in blue.

## Decision

- **Recipe.** `invert.daylight`, 0 to 200, default 0 (as shot); 100 is an 85C filter. A value that
  is not finite becomes 0. 0 is not written, so a recipe without the correction serializes as it
  did before, and a missing field loads as 0. `v` stays 1.
- **Density shift.** Colour inversion only, per channel `c`:

  ```text
  D' = D + daylight / 100 * s_c * w(D)        s = +0.065, 0, -0.038  (red, green, blue)
  w(D) = smoothstep(clamp(D / 0.18, 0, 1))
  P = max(0, (D' - black) / (white - black))
  ```

  At 0 the loop without the shift runs, bit for bit as before. `D'` rises with `D` for every value
  up to 200 (the steepest reverse slope of the shift is 0.076 * 1.5 / 0.18 = 0.63, below 1). A
  combined (black-and-white) inversion ignores the value.
- **Fade.** `w` is 0 at the film base and below, and 1 from a density of 0.18 up, on each channel's
  own density, so unexposed film stays neutral black. It follows the film base, not the black
  point (the owner's choice).
- **Pickers.** The white and black pickers shift the picked density the same way, so the picked
  spot maps to 1 or 0 with the slider as it is.
- **Levels.** The value belongs to the `invert` block: Apply settings and develop presets carry it
  with the levels, and automatic levels (including a refit for another film type) set it to 0,
  because they already take part of the same cast. A recipe with the default base and points still
  counts as never fitted when only this value is set.
- **UI.** A slider "Daylight correction" in the Levels section, 0 to 200 in steps of 5, with a hint
  to copy Film base and Levels from a neutral frame first. It is not shown for a black-and-white
  frame.

## Options rejected

- **A button that rewrites the levels.** The correction could not be seen, changed or taken back
  as one value, and it would be lost in the points.
- **Colour gains after the inversion.** They scale the positive, so a density shift becomes a tint
  that differs between the shadows and the lights.
- **A shift without a fade.** It tints unexposed film, and it matched the normal pair worse (table
  below).
- **A fade that follows the black point.** The fade belongs to the film, not to the chosen black.
- **Built-in reference levels.** They would replace the levels of the scan with figures from one
  roll and one scanner.

## Measurements

The largest error of red or blue relative to green against the 85C frame, on the five lightest grey
patches, in stops of the positive. Both frames of a pair use the film base and the levels of the
normal 85C frame, which the app found automatically.

| | normal pair | +2 pair |
|---|---|---|
| no correction | 0.52 | 0.27 |
| shift, no fade | 0.17 | 0.04 |
| fade width 0.15 | 0.06 | 0.04 |
| **fade width 0.18** | 0.045 | 0.043 |
| fade width 0.20 | 0.10 | 0.04 |
| fade width 0.25 | 0.21 | 0.04 |

The issue asked for the shift to come from the normal pair and to bring the +2 pair within 0.05
stop. No shift and fade fitted to the normal pair alone that was tried did that: the values first
built (+0.064, -0.046) left 0.065 on the +2 pair, in blue on the fifth patch. The two pairs disagree
a little on the blue. The owner chose to fit both pairs, which brings each within 0.05, so the +2
pair is no longer an independent test. Seven areas outside the colour card (cloth and a white toy),
which were not used in the fit, are within 0.03 stop in both pairs.

The +2 pair's patches lie above the fade.

## Consequences and limits

- At 0, and for every recipe saved before, the picture is bit for bit the same, and the golden
  images do not change.
- The shift was measured on one roll and one LS-50. Camera scans and other scanners may need other
  values.
- Only 85C frames were measured, so values above 100 are extrapolated.
- A strongly underexposed frame has almost no red density in its shadows, so its darker greys stay
  off.
- With the correction on, a move to another film base (a better roll base, or one picked by hand,
  ADR 0024 and 0026) keeps the picture exactly only for tones above the fade on both bases. Tones
  inside the fade (density under 0.18) can change slightly, by the shift itself at most. The move
  itself is unchanged and keeps the value.
- The fade needs a film base that is about right. With a guessed base that is much too dark, the
  densities lie near or below 0 and the correction does little or nothing.
