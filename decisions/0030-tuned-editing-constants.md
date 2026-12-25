# 0030. Editing tools tuned on real scans: limited split toning hues, lower red and orange bands, a blended colour noise amount

- Status: Accepted (the owner approved the three changes from comparison sheets, issue Q-11 / GitHub #321)
- Date: 2026-12-24

## Context

The vignette, split toning, colour mixer and noise reduction were merged with first values chosen
from the maths. Q-11 looked at them on real scans (the private sample set, not in the repository)
and found three faults:

- **Split toning.** A tint is a fully saturated colour scaled to a luma of 1, so how far it moves
  a mid grey differs about six times between hues. At the full blend, the Oklab `a`/`b` shift of a
  linear 0.18 grey runs from 0.056 (hue 48) to 0.350 (hue 240, blue). Equal strengths gave very
  unequal tints.
- **Colour mixer.** Skin tones in the scans sit at Oklch hues of about 45 to 78 degrees. With red
  at 29 and orange at 70, a skin tone at 45 degrees followed the Red slider twice as much as the
  Orange one (weights 0.66 and 0.34).
- **Colour noise.** The amount only set the regulariser of the guided filter, and the filter
  removed most of the noise with any regulariser. On a thin Vision3 500T frame an amount of 10
  already had 84 % of the effect of 100.

## Decision

The recipe format does not change. Three things change in how a recipe renders.

1. **Split toning limits the strong hues.** `tint' = 1 + k * (tint - 1)` with `k` in (0, 1], the
   largest value for which the shift of a mid grey (linear 0.18) at `SPLIT_TONE_MAX_BLEND` is at
   most `SPLIT_TONE_MAX_GREY_SHIFT` = 0.10. The direction from white in linear RGB and the luma of 1
   are kept.
   A hue below the limit keeps `k = 1` and renders as before. `k` is found by halving, once per
   tint and never per pixel.
2. **The mixer's red and orange bands move** to 20 and 58 degrees (were 29 and 70):
   `MIXER_BAND_HUES` is 20, 58, 110, 143, 195, 264, 296, 328. The other six stay derived from the
   sRGB primaries and secondaries.
3. **The colour noise amount blends.** The guided filter always runs with `NR_CHROMA_RADIUS_PX` = 6
   (was 8) and `NR_CHROMA_SIGMA` = 0.03 (was `NR_CHROMA_MAX_SIGMA` = 0.06), and
   `a' = a + amount / 100 * (guided(a) - a)`, likewise `b'`. Amount 0 is the input, bit for bit;
   amount 100 is the filter's result, bit for bit. The radius and the noise level follow the
   preview scale as before.

Every other constant that Q-11 reviewed is kept: `VIGNETTE_MAX_EV` 2.0 and the midpoint default
50, `SPLIT_TONE_GAMMA` 2.2, `SPLIT_TONE_MAX_BLEND` 0.5, the default hues 40 and 220,
`MIXER_CHROMA_KNEE` 0.04, `MIXER_HUE_MAX_DEG` 30, `MIXER_LIGHTNESS_MAX_EV` 1.0 and the
`NR_WAVELET_*` constants. The `NR_LUMA_*` constants that the issue names went with the guided
luminance filter ([ADR 0020](0020-wavelet-noise-reduction.md)).

## Options compared

### Split toning limit

Scale `k` of the tint at some hues, and the share of all hues that the limit changes:

| Limit | 0 | 40 | 120 | 180 | 220 | 240 | 300 | Hues changed |
|---|---|---|---|---|---|---|---|---|
| none (before) | 1 | 1 | 1 | 1 | 1 | 1 | 1 | 0 % |
| **0.10** | 0.49 | 1 | 0.81 | 1 | 0.85 | 0.16 | 0.46 | 57 % |
| 0.08 | 0.38 | 1 | 0.66 | 0.90 | 0.67 | 0.12 | 0.36 | 80 % |
| 0.056 (all hues about equal) | 0.26 | 0.98 | 0.47 | 0.65 | 0.46 | 0.08 | 0.25 | 98 % |

No limit leaves the fault. 0.056, about the weakest hue, makes the hues equal but weakens almost
every one of them, so much of the slider's range is lost; 0.08 weakens four hues in five. 0.10
takes down the strong hues and leaves the weak ones as they were.

### Mixer bands

Weights of the bands at skin hues (Red R, Orange O, Yellow Y):

| Red, orange | 45 | 60 | 78 |
|---|---|---|---|
| 29, 70 (before) | R 0.66, O 0.34 | R 0.15, O 0.85 | O 0.90, Y 0.10 |
| 20, 50 | R 0.07, O 0.93 | O 0.93, Y 0.07 | O 0.55, Y 0.45 |
| **20, 58** | R 0.27, O 0.73 | O 1.00 | O 0.67, Y 0.33 |

20 and 50 gives Orange the most at the low end but hands nearly half of the upper skin hues to
Yellow. 20 and 58 lets Orange lead across the whole range. On three skin patches of a scan
(hues 53, 71, 78), Saturation -100 on Orange removed 46, 57 and 59 % of the chroma with 29 and 70,
and 63, 58 and 53 % with 20 and 58; on Red it removed 41, 17 and 6 %, and then 23, 7 and 4 %.

### Colour noise

Share of the effect of amount 100 reached at each amount, measured as the colour noise (Oklab
`a`/`b` deviation) of a flat area of a thin 500T frame, and the noise left at 100 (0.0625 with the
reduction off):

| Option | 10 | 25 | 50 | 75 | Noise at 100 |
|---|---|---|---|---|---|
| before (amount sets the regulariser; 8 px, 0.06) | 0.84 | 0.85 | 0.89 | 0.95 | 0.0202 |
| blend, 8 px, 0.06 | 0.12 | 0.30 | 0.59 | 0.85 | 0.0202 |
| **blend, 6 px, 0.03** | 0.13 | 0.32 | 0.62 | 0.87 | 0.0255 |
| blend, 4 px, 0.03 | 0.13 | 0.32 | 0.62 | 0.86 | 0.0274 |

Any blend makes the slider gradual. On that frame 8 px and 0.06 leaves the least noise at 100, but
it moves the colour of the picture more: on a second 500T frame, whose flat area had little noise,
the mean change of chroma over the crop at 100 was 0.0205 with it, 0.0182 with 6 px and 0.03 and
0.0163 with 4 px. 6 px and 0.03 sits between the two.

## Consequences

- **Saved edits render differently** where they use these three tools: split toning with a hue
  above the limit, a mixer setting on Red, Orange, Yellow or Magenta (the last two share the hues
  between them and the moved bands), and any colour noise amount above 0. The owner accepted this.
  The recipe and its version are unchanged.
- **A limited blue looks a little more violet.** The tint is scaled on a straight line in linear
  RGB, which is not a line of equal Oklab hue: on a mid grey the Oklab hue of the tint at hue 240
  turns from 262 to 279 degrees. Only hues from about 222 to 248 turn by more than 3 degrees. The
  comparison sheets the owner chose from showed hue 240 with this turn in it.
- **Split toning presets** of the black-and-white panel: Selenium (shadow hue 330) is about half as
  strong, Cyanotype's shadows (215) a little weaker; Sepia and Platinum render as before. The
  default shadow hue 220 is weaker too (`k` 0.85); the default strengths are 0.
- **Lower colour noise amounts do much less than before**, and amount 100 is weaker than the old
  100 (a smaller radius and noise level). A recipe that relied on a low amount needs a higher one.
- **Red and orange are no longer derived** from the sRGB primaries. Colours below about 39 degrees,
  such as the skin patches of a colour chart (about 20 degrees), still follow Red.
- **The strong hues cannot be pushed further** than the limit; a stronger tint needs a change of the
  constant.
- **The golden images do not change**: no golden case uses these three tools.
- **Judged on a small set of scans.** The figures above are from a few frames, and the colour noise
  figures from one flat area of each.
