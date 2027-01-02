# Benchmarks against reference renders and the budgets (Q-02)

**The latest figures for every budget are in [Every limit before the release (Q-06)](#every-limit-before-the-release-q-06).** The sections before it are the history.

Two measurements: how far our automatic conversion is from the Trichroma Lab render of the same
frame (`benchmark report`), and how fast the pipeline is against the budgets of
[specification section 11](../specification.md) (`cargo bench -p gtp-app`).

Machine: AMD Ryzen 5 5600X (6 cores, 12 threads), 32 GB, SSD, Windows 10, release build. The
reference machine of the budgets is a 4-core/8 GB laptop, so these are faster than the budgets
assume; read them as a floor, not as proof.

## Quality: our automatic conversion against Trichroma Lab

The pairs are the author's 15 Mamiya 645 / Kodak Gold 200 triplets (Nikon D600, Scanlight V4) and
the 15 `Trichroma Lab Export_NN.tif` files (16-bit sRGB, about 5250 x 3900), matched in capture
order. The Nikon Scan positives of other films have no raw scan beside them and are not pairs.

```text
benchmark manifest --triplets <folder of NEF> --references <folder of exports> --out manifest.json
benchmark report --manifest manifest.json [--maps <folder>]
```

How it works: each triplet is merged and converted the way the app does at import (the 645 frame
window of P-18, and the roll's film base as the import ends up with it, U-17). Our render of the
whole capture is registered with the reference by the normalized cross-correlation of the
brightness over position and scale, so the two are compared over the same part of the picture (at
512 columns). The colour difference is CIEDE2000 in sRGB. Pairs that register below a correlation
of 0.8 are left out and flagged; none was.

Result (automatic recipe, no manual tweaks):

| Frame | Match | Crop gap | Median ΔE | p95 ΔE | Cast L\* | a\* | b\* |
|---|---|---|---|---|---|---|---|
| 01 | 0.915 | 0.9 % | 11.8 | 22.2 | +7.2 | -8.2 | +1.6 |
| 02 | 0.911 | 1.1 % | 13.5 | 45.5 | +21.6 | +0.5 | +1.9 |
| 03 | 0.877 | 0.6 % | 16.7 | 36.8 | +21.6 | -1.8 | -10.9 |
| 04 | 0.916 | 0.6 % | 18.1 | 43.2 | +24.5 | +3.9 | -1.5 |
| 05 | 0.927 | 0.9 % | 10.1 | 34.9 | +13.3 | -1.8 | +0.6 |
| 06 | 0.958 | 1.9 % | 15.8 | 28.6 | +11.8 | -5.5 | +5.0 |
| 07 | 0.964 | 0.9 % | 14.2 | 38.3 | +11.6 | -7.4 | -0.3 |
| 08 | 0.904 | 1.5 % | 27.7 | 49.4 | +28.1 | +0.5 | +8.7 |
| 09 | 0.849 | 1.5 % | 19.1 | 48.2 | +27.0 | -0.8 | +0.7 |
| 10 | 0.917 | 0.8 % | 15.7 | 44.1 | +22.9 | -2.1 | +3.0 |
| 11 | 0.900 | 1.0 % | 14.5 | 41.7 | +20.1 | -0.8 | +1.7 |
| 12 | 0.839 | 1.3 % | 18.2 | 34.7 | +21.9 | -4.3 | +3.7 |
| 13 | 0.905 | 0.6 % | 34.9 | 46.6 | +32.2 | +11.6 | -4.6 |
| 14 | 0.882 | 1.3 % | 31.1 | 43.9 | +28.1 | +9.7 | -6.7 |
| 15 | 0.926 | 15.4 % | 28.3 | 56.7 | +36.1 | -9.1 | -1.4 |

All pixels of the 15 frames: **median ΔE 17.2, p95 44.8**; the median of the frames' medians is
16.7. The target of the specification is a median of at most 6 on automatic output, so it is
**missed by a wide margin** (about three times).

What the numbers say:

- **Tone, not colour, is most of it.** Our render is brighter than the reference on every frame
  (mean L\* +7 to +36). The a\* and b\* casts are mostly a few units; frames 13 and 14 (about +10
  in a\*) and 15 stand out. The reference is darker and more contrasty; ours is washed out. The
  difference maps show the largest errors where the reference is dark (shadows, water, the dark
  parts of objects).
  Better automatic levels (black and white points, a tone curve towards the reference) are the
  first thing to try.
- **The frame detection of P-18 agrees with Trichroma Lab's crop.** The detected crop is within
  0.6 to 1.9 % of the capture of the registered reference crop on 14 of 15 frames. Frame 15 is 15 %
  off: our crop took more of the picture than the reference (the reference is cropped inside it).
- **The registration is trustworthy on these frames** (correlation 0.84 to 0.96), so the pairs are
  the same frames in the order assumed.

The pairs are private, so this is not a CI gate; the harness is for the author to re-run after a
change to the automatic conversion. `--maps` writes ours, the reference and the ΔE (white at 20)
side by side for each frame.

## The Frontier-style look, fitted to Trichroma Lab (P-20)

Trichroma Lab imitates the Fuji Frontier SP-3000, so matching its renders means matching a look,
not the scene. The Frontier look ([ADR 0009](../../decisions/0009-frontier-look.md)) is four
numbers: the slope and pivot of a sigmoid tone curve, a gamma after it, and a saturation, written
into the automatic recipe as the master curve and `color.saturation`. They are found by
`benchmark fit`: every candidate is rendered through the real pipeline on a small copy of each
frame, laid over the part the reference covers, and judged by the mean CIEDE2000 (each pixel capped
at 40) plus the size of our mean chroma minus the reference's, so that the saturation cannot be
used to hide a colour error. The search is Nelder-Mead. Ten frames (1, 2, 4, 5, 7, 8, 10, 11, 13
and 14) are fitted and five (3, 6, 9, 12 and 15) are held out and judged afterwards.

```text
benchmark fit --manifest manifest.json [--holdout 3] [--percentiles 0.5,99.5]...
benchmark report --manifest manifest.json --look frontier
```

**The levels.** The automatic black and white points are the 0.5 and 99.5 percentiles of the
density. Four settings were fitted (median of the frames' medians, held-out frames):

| Levels | Neutral | Frontier, fitted frames | Frontier, held out |
|---|---|---|---|
| 0.1 / 99.9 | 18.7 | 9.2 | 11.9 |
| 0.5 / 99.5 (today's) | 18.3 | 8.9 | 11.5 |
| 1 / 99 | 17.3 | 9.2 | 11.0 |
| 2 / 98 | 17.6 | 9.5 | 11.6 |

They are within a unit of each other, which is about the difference between two runs of the search,
so no setting clearly wins and **the levels stay at 0.5 / 99.5**.

**The look kept** (levels 0.5 / 99.5, saturation range widened to 0.2 to 1.8 after the first runs
put it at the old lower bound): slope 4.918, pivot 0.525, gamma 1.069, saturation 0.465. The low
saturation is not a desaturated look: the master curve works on each channel, so adding contrast
also adds chroma, and the saturation takes that back. The net effect is that our mean chroma
matches the reference's (within 3 on the held-out frames).

Result, per frame, with `benchmark report` (median ΔE2000; **held out** frames in bold):

| Frame | Neutral | Frontier | | Frame | Neutral | Frontier |
|---|---|---|---|---|---|---|
| 01 | 11.8 | 11.0 | | 09 | **19.1** | **11.5** |
| 02 | 13.5 | 10.0 | | 10 | 15.7 | 7.9 |
| 03 | **16.7** | **13.4** | | 11 | 14.5 | 7.1 |
| 04 | 18.1 | 8.7 | | 12 | **18.2** | **10.1** |
| 05 | 10.1 | 8.0 | | 13 | 34.9 | 8.5 |
| 06 | **15.8** | **13.2** | | 14 | 31.1 | 9.3 |
| 07 | 14.2 | 12.4 | | 15 | **28.3** | **19.6** |
| 08 | 27.7 | 9.3 | | | | |

All pixels of the 15 frames: **median ΔE 10.0 (17.2 neutral), p95 22.0 (44.8)**. On the fitted ten
the median of the frames' medians is 9.0; on the five held out it is **13.2** (neutral 18.2). The
registration also improves (0.90 to 0.99 against 0.84 to 0.96), as it should when the two pictures
look more alike.

**The target of 6 is missed.** The held-out median is 13.2, more than twice the target, and the
fitted frames reach 9.0. What is left:

- **Frame 15 stays far off** (19.6): a dusk sky with a strong colour gradient, where a global curve
  cannot follow the lab's rendition (its a\* and b\* are about 7 and 2 off in the mean, and the
  gradient is the error).
- **Frames 3, 6, 9 and 12** (the other held-out ones) are 10 to 13: brightness is close after the
  fit (mean L\* within 12), but their colour casts stay (frame 3's b\* is 11 off).
- **The held-out result moves by about a unit between runs of the search** (11.0 to 13.2 across the
  runs of the fit above), so differences of a unit between settings or between runs mean little.
  With ten fitted frames of one film, four numbers cannot capture what a lab's colour rendition
  does per hue and per density; a richer tone curve would lower the fitted number and the
  held-out one less.
- **The next step the numbers point to is colour**, not tone: an automatic colour balance
  (Q-09 found the same on the LS-50 scans).

## The flat field, and the Frontier look fitted again (P-21)

The P-20 numbers above were fitted on frames with the red edge cast of the lightbox. The bare-light
triplet of the same session (DSC_4602 to 4604, same camera settings as the film frames) became the
roll's flat field ([ADR 0010](../../decisions/0010-flat-field.md)); the manifest names it with
`"flat_field": [red, green, blue]` and the benchmark divides every frame by it with the app's own code.
The report has a new column, **edge cast**: how much redder (red minus green, in 8-bit steps) the
left and right eighth of the picture is than its middle half, ours minus the reference's.

| Neutral look, 15 frames | Without | With the flat field |
|---|---|---|
| Edge cast, left / right (frames 1 to 12) | +6 to +20 / +22 to +47 | -8 to +3 / -5 to +3 |
| Registration match | 0.84 to 0.96 | 0.87 to 0.99 |
| Median ΔE, all pixels (p95) | 17.2 (44.8) | 16.9 (44.5) |
| Film base | 0.148 0.098 0.065 | 0.190 0.105 0.075 |

The edge cast falls by more than half on 12 of the 15 frames (+6 to +47 to within ±8). Three do not
follow: frames 13 and 14 were -17/+14 and -12/+20 and become -28/-16 and -23/-9, and frame 15 goes
from +12/+25 to +10/+10. Their edges were different before (a bluer sky, or a sky gradient the lab
rendered its own way), so the light correction is not the whole of their edge colour.

The neutral look hardly moves in ΔE (16.9 against 17.2) because its error is tone, not the edges.
The Frontier look was fitted again on the corrected frames (levels 0.5 / 99.5, ten frames fitted and
five held out, as before):

| Frontier look | Slope | Pivot | Gamma | Saturation | Median ΔE, fitted ten | Held out five |
|---|---|---|---|---|---|---|
| Before (uncorrected frames) | 4.918 | 0.525 | 1.069 | 0.465 | 9.0 | 13.2 |
| After (flat-field corrected) | 5.719 | 0.495 | 1.284 | 0.562 | 7.7 | **10.8** |

All pixels of the 15 frames: **median ΔE 8.8, p95 23.3** (10.0 and 22.0 before; 17.2 and 44.8 neutral
and uncorrected). The held-out result is still above the target of 6. The refit also asked the other
levels settings: the held-out medians were 21.3 (0.1 / 99.9), 11.0 (0.5 / 99.5), 9.2 (1 / 99) and
10.3 (2 / 98), so 1 / 99 might do a little better, but the runs differ by about a unit and the levels
stay as they are. What is left is colour: frame 3's b\* is 12 off, frame 15's L\* is 23 off.
## Quality: LS-50 scans against Nikon Scan 4 (Q-09)

The author's LS-50 scans (16-bit RGB plus infrared, 3944 x 5952) have Nikon Scan 4's own positives
of the same frames (5959 x 3946, sRGB, embedded as "Nikon sRGB 4"). They lie a quarter turn
against the scans, so the report tries the reference in all eight orientations (four turns, with
and without a mirror) and uses the best; nine of the eleven that registered matched at 90 degrees clockwise and two (the portrait positives of Ektar 100 and Vision3 250D 0004, 3946 x 5959) at 0, none mirrored.

```text
benchmark manifest --scans <folder of scans> --references <folder of positives> --out manifest.json
benchmark report --manifest manifest.json [--maps <folder>]
```

A scan is matched to the positive named "<stock> Positive <number>" for the scan "<stock> <number>",
and the stock is its roll: the film base is measured per roll, as an import would, with the 35 mm
frame detection by rebate (no frame window). A reference must be a 16-bit RGB TIFF; the 16-bit
positives are single strips of 141 MB, which `read_tiff16_single_strip` reads.

**All twelve pairs were run, and eleven are in this table.** The positives of Vision3 250D (all four) and
Ektar 100 were rescanned as 16-bit by the author, because the report refuses an 8-bit reference (it stops
on a reference it cannot read). One pair, Vision3 500T 0002, does not register.

| Frame | Match | Crop gap | Median ΔE | p95 ΔE | Cast L\* | a\* | b\* |
|---|---|---|---|---|---|---|---|
| Ektacolor160 C41 0001 | 0.915 | 3.6 % | 19.9 | 37.8 | +7.5 | -15.6 | -11.7 |
| Ektacolor160 C41 0002 | 0.857 | 1.2 % | 24.0 | 42.9 | -1.4 | -24.2 | -13.2 |
| Ektacolor400 C41 0001 | 0.910 | 2.3 % | 22.9 | 35.4 | +8.7 | -17.3 | -10.1 |
| Ektacolor400 C41 0002 | 0.908 | 0.3 % | 22.6 | 34.0 | +9.4 | -17.0 | -10.1 |
| Ektacolor400 C41 0003 | 0.902 | 2.7 % | 26.2 | 37.0 | +11.0 | -17.6 | -13.4 |
| Ektar100 C41 0001 | 0.929 | 2.2 % | 18.7 | 24.4 | +9.2 | -8.6 | -9.7 |
| Vision3 250D ECN2 0001 | 0.877 | 2.0 % | 17.5 | 23.0 | -11.7 | -7.8 | -5.8 |
| Vision3 250D ECN2 0002 | 0.869 | 0.8 % | 19.1 | 31.0 | +11.7 | -7.6 | -5.6 |
| Vision3 250D ECN2 0003 | 0.870 | 2.3 % | 16.4 | 27.4 | +10.2 | -3.6 | -8.4 |
| Vision3 250D ECN2 0004 | 0.918 | 0.4 % | 9.5 | 21.7 | -3.6 | -7.5 | -4.3 |
| Vision3 500T 0001 | 0.885 | 2.8 % | 23.0 | 30.3 | +18.5 | -8.2 | +3.4 |
| Vision3 500T 0002 | 0.781 | 2.4 % | not compared | | | | |

Per stock, over all pixels of the compared frames: Ektacolor160 median 22.8 (p95 39.8), Ektacolor400
median 23.8 (35.8), Ektar 100 median 18.7 (24.4, one frame), **Vision3 250D median 15.3 (24.7, four frames)**,
Vision3 500T median 23.0 (30.3, one frame). Over all eleven compared frames: **median ΔE 19.0, p95
33.9** (median of the frames' medians 19.9), against 17.2 and 44.8 for the camera triplets of Q-02.
(The "edge cast" column of the report is for the camera triplets and the flat field; it means nothing
for scans, whose crop is not the same as Nikon Scan's.) The first run, on six frames, gave a median
of 23.2 and a p95 of 36.9; the run before the last positive was rescanned, on ten, 19.4 and 34.1.

What the numbers say:

- **Colour, not tone, is the main error here.** The brightness error is small (mean L\* -12 to +19,
  mostly under 12), but ours is greener and bluer than Nikon Scan's on every stock: **a\* about -4 to -9 on
  Ektar 100, the 250Ds and the 500T, and about -16 to -24 on the Ektacolor C41 frames (b\* about -10
  to -13)**. The automatic conversion applies no colour
  balance of its own; Nikon Scan balances the scene. A white balance step in the automatic recipe
  is what these numbers ask for first.
- **The crop agrees with Nikon Scan's frame** to within 0.3 to 3.6 % of the capture (Nikon Scan's
  positives cover nearly the whole scan, rebate included).
- **Vision3 500T 0002 registered below the 0.8 limit** (0.781): it is left out, as the report does
  for any pair it cannot be sure of. A low-contrast or differently cropped frame is the likely
  cause; the pair was not checked by eye.
- **The Vision3 250D is the closest** (frame 0004 at 9.5, the 250D roll at 15.3) and the Ektacolor
  frames the farthest (22.8 and 23.8); the offset is steady within a stock and between frames of it,
  which is what a missing white balance or a missing per-stock calibration looks like, not a scene
  effect (see P-22, which keeps this as a separate question).
- **The Vision3 500T base looks unlike the others, but it is right.** It measured `0.92 0.85 0.62`, far
  from the C41 stocks' (`0.87 0.50 0.34` and `0.92 0.49 0.30`) and the 250D's (`0.99 0.38 0.23` in a
  separate check), with a confidence of only 0.69. R-08 checked it: it is the true rebate, and the
  green and blue of these scans were probably exposed higher.

## Automatic colour balance (P-22)

The app applied `roll_median` to scans until P-48 took it out (see "After P-48"); the tool keeps all four settings.

Four settings of the report, one per estimator of [decision 0011](../../decisions/0011-colour-balance.md):

```text
benchmark report --manifest <file> --look neutral|frontier --balance off|grey_world|near_neutral|roll_median
```

`off` is the report as before. `grey_world` and `near_neutral` correct each frame by itself;
`roll_median` takes, per roll of the manifest, the median over its frames of their grey-world axes
(`roll_balance`) and writes it into every frame of the roll. All write
the three colour axes of the automatic recipe. The manifests are the author's private ones:
`samples/private/reference/manifest-flat.json` (the 15 triplets, flat field applied) and
`manifest-ls50-all.json` (the LS-50 scans).

**Compared frames.** The LS-50 report with the Neutral look compares 11 of the 12 pairs; with the
Frontier look it compares 9 of 12, and they are not the same 9 as the 11 (a pair that does not
register under one look can under the other). **The Neutral and Frontier LS-50 rows are not
comparable with each other.** Compare methods only within a row.

Median ΔE2000 / 95th percentile:

| Set and look | off | grey_world | near_neutral | roll_median |
|---|---|---|---|---|
| Triplets, Neutral (15) | 16.9 / 44.5 | 21.7 / 47.5 | 21.3 / 50.9 | 18.7 / 44.5 |
| Triplets, Frontier (15) | 8.8 / 23.3 | 15.1 / 33.6 | 15.0 / 34.9 | 13.0 / 25.4 |
| LS-50, Neutral (11 of 12) | 19.0 / 33.9 | 16.3 / 29.3 | 16.6 / 30.7 | 16.0 / 27.0 |
| LS-50, Frontier (9 of 12) | 23.2 / 46.7 | 22.8 / 48.1 | 22.6 / 47.9 | 22.8 / 48.3 |

Triplets, mean cast size sqrt(a\*^2 + b\*^2) of ours minus the reference's, on the five frames held out
by the P-20 split (3, 6, 9, 12, 15), and on the other ten after the slash (the change of the
held-out cast against `off` in brackets):

| Look | off | grey_world | near_neutral | roll_median |
|---|---|---|---|---|
| Neutral | 7.053 / 5.652 | 14.463 / 13.891 (+105.1 %) | 15.204 / 14.315 (+115.6 %) | 12.982 / 9.277 (+84.1 %) |
| Frontier | 6.381 / 4.582 | 15.907 / 16.225 (+149.3 %) | 17.126 / 15.317 (+168.4 %) | 14.879 / 10.061 (+133.2 %) |

Every estimator raised the cast of the triplets, held out or not, and their ΔE. The triplets stay
uncorrected.

LS-50, mean cast size per stock (n frames in brackets):

| Look and method | Ektacolor160 | Ektacolor400 | Ektar100 | Vision3 250D | Vision3 500T |
|---|---|---|---|---|---|
| Neutral (2, 3, 1, 4, 1): off | 23.533 | 20.642 | 12.963 | 9.236 | 8.877 |
| grey_world | 2.758 | 11.845 | 8.273 | 10.257 (rises) | 6.597 |
| near_neutral | 3.695 | 10.266 | 8.246 | 10.958 (rises) | 5.882 |
| roll_median | 4.393 | 12.069 | 8.273 | 7.446 | 8.001 |
| Frontier (1, 3, 1, 2, 2): off | 14.375 | 16.356 | 11.424 | 8.880 | 9.620 |
| grey_world | 3.842 | 13.433 | 9.795 | 8.092 | 10.209 (rises) |
| near_neutral | 3.635 | 12.430 | 9.614 | 7.924 | 9.288 |
| roll_median | 2.648 | 13.048 | 9.795 | 8.268 | 10.211 (rises) |

Frames that are worse than with `off` by more than 2 ΔE, LS-50 Neutral: `grey_world` Vision3 250D
0004 (9.5 to 13.1), `near_neutral` the same frame (9.5 to 18.8), `roll_median` none. LS-50 Frontier:
none for any method. These roll medians include all frames of the roll.

What the numbers say, and do not say: `roll_median` is the only method that lowers the cast of every
stock with the Neutral look and moves no frame the wrong way by more than 2 ΔE; it is what the app
applies, to scanner frames only. The Frontier 95th percentile of `roll_median` (48.3) is above `off`
(46.7) on 9 frames. The sample is 11 frames of 5 stocks and one reference tool per set, and Nikon Scan
and Trichroma Lab are references, not ground truth: that all estimators fail on the triplets says their
reference is not a neutral render of the scene, not that balance is impossible.

## Speed: the criterion benches

`cargo bench -p gtp-app` (21 MP frames are synthetic negatives of 6016 x 4016, a D600's size; the
dust stage is off):

| Step | Time | Budget (section 11) |
|---|---|---|
| Decode a 21 MP TIFF to f32 | 117 ms | part of "open a frame" |
| Build the proxy from 21 MP | 106 ms | part of "open a frame" |
| Open a frame in Develop (the two above) | about 0.22 s | <= 1.5 s |
| Preview render, 1600 px from a 2048 px proxy | 55 ms | <= 100 ms |
| Automatic analysis on a proxy | 84 ms | <= 500 ms |
| Analysis of a 21 MP frame, proxy included | 147 ms | (500 ms on the proxy) |
| Full-resolution render of a 21 MP frame | 480 ms | the core of the export, <= 10 s |

All are inside their budgets with wide margins on this machine. What is not measured here: the
export's encode and write (TIFF 16 and the colour conversion), dust removal at full resolution,
and the NEF decode; the last is in [nef-decode.md](nef-decode.md) (0.36 to 0.46 s per triplet
merge, 4.8 to 5.0 s per imported frame). A 4-core laptop will be slower than this 6-core desktop, so
before release these should be re-run on the reference machine.

## Calibration (Q-03)

Machine: AMD Ryzen 5 5600X (6 cores, 12 threads), 32 GB, Windows 10, release build, commit 684503b.

Invocation: `cargo build --release -p gtp-benchmark`, then
`target/release/benchmark report --manifest <file> --look neutral|frontier --balance off|roll_median`.
The files are `manifest-flat.json` for the triplets and `manifest-ls50-all.json` for the scans (see P-41 below).

Each run below uses the setting the app uses: no balance for camera triplets, and grey world per frame followed by the roll median for scans (`crates/gtp-app/src/services/import.rs`).

| Set and look | Measured median / p95 | Guard median / p95 | Frames compared (Q-03) |
|---|---|---|---|
| Triplets, Frontier (balance off) | 8.8 / 23.3 | <= 10 / <= 25 | 15 of 15 |
| Triplets, Neutral (balance off) | 16.9 / 44.5 | <= 18 / <= 46 | 15 of 15 |
| LS-50, Neutral (roll median) | 16.0 / 27.0 | <= 17 / <= 29 | 11 of 12 |
| LS-50, Frontier (roll median) | 22.8 / 48.3 | <= 24 / <= 50 | 9 of 12 |

All other runs and the speed benches equal the tables above within run-to-run noise.

Decisions:

1. ΔE2000 against another converter is a regression guard, not a quality target. It mostly measures a difference of look, and casts are dominated by lightness. The guards are the four rows above, and the number of compared frames must not drop (for LS-50 with the Frontier look the guard is 8 of 12 since [ADR 0027](../../decisions/0027-compared-frames-guard.md)). The two guards of the LS-50 scans were set again in P-47, see "After P-47". The quality gate is the author's blind side-by-side check. The reference set is private, so the guards cannot run in CI. They are a manual step before each release that touches the pipeline.
2. The "at most 3 after manual tweaks" figure is dropped.
3. The section 11 budget values stay unchanged, and the reference machine stays the 4-core/8 GB 2020-class laptop. The desktop numbers are recorded as measured. Still open before release: the run on the reference laptop, and the budgets not measured at all (cold start, idle memory, installer size, export encode and write, full-resolution dust removal, peak export memory, guided capture, colour switch, grid scrolling at 5,000 frames, search over 50,000 frames).

Not part of Q-03, proposed as follow-ups: the three LS-50 frames that do not register under the Frontier look (Ek160 0002, V250D 0001, V250D 0004); triplet frame 15 under Frontier (20.8 against a median of 8.8, 15.4 % crop gap).

## Why the limits moved (P-41)

Measured on 2026-12-22 at commit fdd1039 (after P-40), on the machine of Q-03. No app code was changed: the runs below that force a film base, a crop or a floor used a temporary build.

**The file lists matter.** The limits hold for these runs only:

```text
benchmark report --manifest manifest-flat.json --look frontier|neutral --balance off
benchmark report --manifest manifest-ls50-all.json --look neutral|frontier --balance roll_median
```

`manifest.json` holds the same 15 triplets without the flat field. It gives 10.7 / 23.1 with the Frontier look, which first looked like a missed limit and is not one.

| Set and look | Limit set at (Q-03) | Before P-39 | Now | Guard | Result |
|---|---|---|---|---|---|
| Triplets, Frontier | 8.8 / 23.3, 15 of 15 | 10.3 / 75.0 | 9.4 / 22.9, 15 of 15 | <= 10 / <= 25 | inside |
| Triplets, Neutral | 16.9 / 44.5, 15 of 15 | 19.7 / 43.6 | 17.7 / 45.0, 15 of 15 | <= 18 / <= 46 | inside |
| LS-50, Neutral | 16.0 / 27.0, 11 of 12 | 16.1 / 27.0 | 15.6 / **31.6**, 11 of 12 | <= 17 / <= 29 | **p95 missed** |
| LS-50, Frontier | 22.8 / 48.3, 9 of 12 | 22.8 / 48.3 | 22.7 / 47.4, **8 of 12** | <= 24 / <= 50, 9 frames (now 8) | inside the new guard |

### Cause 1: clear scanner light sets the black point (Ektacolor400 0002)

The frame went from 17.3 / 28.8 to 28.9 / 45.4 with P-39. The expected causes, the new film base and the new crop, are not it. P-39 also lowered the floor of the automatic points from 0 to -10 ([ADR 0024](../../decisions/0024-film-base-and-negative-points.md)), and that is nearly all of the change (Neutral, roll balance measured again in each run):

| Film base, crop | Floor 0 (as before P-39) | Floor -10 (now) |
|---|---|---|
| old, old | 17.3 / 28.8 | 28.9 / 45.4 |
| old, new | 17.3 / 28.8 | 28.9 / 45.4 |
| new, old | 17.7 / 28.4 | 28.9 / 45.4 |
| new, new | 17.7 / 28.4 | 28.9 / 45.4 |

So the base accounts for +0.4, the crop for 0.0 and the floor for +11.2. About 0.7 % of the scan, its last rows, is the scanner's light with no film in front of it. That is brighter than the film base, so its density is negative. Black is the 0.5th percentile, so it lands in that light: -0.02 / -0.30 / -0.50 in red, green and blue instead of 0. The three channels move by different amounts, which gives a strong teal cast. With the crop ended just above the light the frame gives 16.8 / 26.7.

By eye the frame is clearly worse than before: teal shadows and faded colours. The new crop is the better one: it starts where the picture starts, and the old one took in the rebate. Its larger crop gap (2.6 % against 0.3 %) is not a fault, because the gap is measured against Nikon Scan's positive, which covers nearly the whole scan. Neither crop leaves out the clear light.

The same floor adds a smaller teal cast to Vision3 250D 0004 (7.6 before P-39, 9.8 with the new base and crop, 11.4 with the floor too). There it is not clear light: 1.3 % of the blue samples in its crop are brighter than the film base, and 82 % of them lie away from the ends of the scan, in the picture. Leaving out clear light would not undo that part. With only the floor put back, the whole Neutral set gives 15.6 / 26.3, inside its limit.

With the Frontier look, Ektacolor400 0002 improves in number (24.0 / 48.5 to 22.8 / 36.9), but only because our Frontier render of the scans is much too dark and the wrong black point lifts it.

**Recommendation: fix the code** (accepted) in an issue of its own. Light that did not pass through film must not set a scan's automatic levels. The floor itself should stay: it is what keeps camera frames with a wrong film base from going black. P-40 left the scans as they were on purpose, so this fix reopens that choice. Done in P-42, see "After P-42".

### Cause 2: a better crop costs a match (Vision3 250D 0003, Frontier)

The match fell from 0.805 to 0.796, under the 0.8 a pair needs. Compared all the same, over an identical window, the frame goes from 22.6 / 49.3 to 23.0 / 51.1, so the picture is slightly further off as well, not only the matching. The new crop does it alone: it leaves out 20 of 1024 rows of rebate that had held the black point at 0, and black is now 0.03 to 0.05. By eye the two Frontier renders are nearly the same, and both are much too dark. With the Neutral look the same frame improves (16.1 / 26.2 to 14.9 / 25.4).

**Recommendation: change the limit** to 8 of 12 compared frames for LS-50 with the Frontier look. Accepted by the owner: [ADR 0027](../../decisions/0027-compared-frames-guard.md). The frame sat 0.005 above the threshold, and the change that moved it is a correct one. The fix of cause 1 does not bring the frame back: with the floor at 0 it is still 8 of 12.

### Cause 3: the film carrier inside the crop (camera frames 01 and 02)

One change blackened both frames: P-35 (923b923), the flat field that ignores the film carrier. Its parent still gives 8.8 / 23.3. No other change before P-39 moved a frame's numbers.

Before P-35 the flat field brightened the carrier up to 20 times; since then it stays black. The search by rebate now finds no left or right edge on these two frames and returns the full width with a confidence of 0.74 and 0.63. That is above the 0.5 it needs, so the search by frame size never runs. The black carrier inside the crop then set the white point.

| Frame | At the limit | After P-35 | After P-39 | Now (P-40) |
|---|---|---|---|---|
| 01 | 7.1 / 16.9, gap 1.0 % | 77.9 / 79.0 | 77.7 / 78.7 | 7.5 / 26.0, gap 8.2 % |
| 02 | 10.5 / 22.6, gap 1.4 % | 59.4 / 76.8 | 59.4 / 76.8 | 12.5 / 29.1, gap 9.4 % |

P-39 did not fix them, P-40 did: it leaves the carrier out of the levels. **The crop is still wrong.** The carrier is in the picture as white strips, about 6 % of the width on the left and 2 % on the right. ΔE does not show it, because only the area the reference covers is compared; the crop gap does. With the old crops on these two frames, today's code gives the numbers of the day the limit was set, and the set gives 9.2 / 21.3. This was measured in the benchmark, not with an import in the app.

**Recommendation: fix the code** (accepted) in an issue of its own: a full-width result with carrier inside it must not count as a found frame.

### The rest of 8.8 to 9.4 (camera captures)

| Frame | At the limit | Now | Cause |
|---|---|---|---|
| 03 | 10.2 | 13.2 | P-35 |
| 04 | 9.2 | 10.3 | P-35 |
| 09 | 7.6 | 11.8 | P-35 (+3.3), P-39 (+0.9) |
| 15 | 20.8 | 16.2 | P-35 |

The other frames moved by 0.7 or less, apart from 02 above. All of it comes from where the crop lands. For 03, 04 and 09 the crop got better (gap 2.3 to 2.9 % before, 0.6 to 1.4 % now): the old one held a sliver of the film's edge, which raised the white point and made the picture darker, nearer to the reference. The frames are now lighter than the reference, 03 and 09 visibly so.

**Recommendation: leave the code and the limit as they are** (accepted). The set is inside its limit, and the crops are right.

Q-03 noted a crop gap of 15.4 % for triplet frame 15. It does not reproduce: the build of that day gives 1.2 % with the flat field.

## After P-42

Measured on 2026-12-23, on the machine of Q-03, with the four runs of "Why the limits moved". Scans now leave clear scanner light along the sides of the crop out of the automatic levels and colour balance ([ADR 0028](../../decisions/0028-clear-light-on-scans.md)). Clear light is both more than 1.4 times the film base in a channel and near white, a raw value of 0.9 or more in every channel. Brightness over the base alone is not enough: Vision3 250D 0004 is brighter than its roll (its own base is 1.000 / 0.724 / 0.439, the roll's 0.990 / 0.389 / 0.235), so its rebate passed for light. The light of the one real strip reads 1.000 / 1.000 / 1.000; the own film bases of the scans read 0.44 and less in blue, and 0.64 on Vision3 500T.

**The benchmark changed first.** It now trusts a measured film base of confidence 0.5 or more, as the app does; before, it trusted only a base given by the manifest. Measured alone: camera Frontier 9.4 / 22.9 unchanged, camera Neutral 17.7 / 45.0 to 17.6 / 44.7, scans unchanged (one crop gap moved by 0.1). Five camera frames, 09 to 13, moved by at most 0.9 in median. "Before" below is with this change.

| Set and look | Before | After P-42 | Guard | Compared frames |
|---|---|---|---|---|
| Triplets, Frontier | 9.4 / 22.9 | 9.4 / 22.9 | <= 10 / <= 25 | 15 of 15 |
| Triplets, Neutral | 17.6 / 44.7 | 17.6 / 44.7 | <= 18 / <= 46 | 15 of 15 |
| LS-50, Neutral | 15.6 / **31.6** | 15.7 / 26.1 | <= 17 / <= 29 | 11 of 12 |
| LS-50, Frontier | 22.7 / 47.4 | 22.9 / 48.3 | <= 24 / <= 50 | 8 of 12 |

The camera reports are identical line for line. Only one scan has a strip, Ektacolor400 0002. The scan frames that changed (median / p95 ΔE), all of its roll:

| Frame | Neutral before | Neutral after | Frontier before | Frontier after |
|---|---|---|---|---|
| Ektacolor400 C41 0001 | 14.4 / 25.8 | 16.1 / 26.9 | 25.0 / 45.9 | 25.7 / 48.4 |
| Ektacolor400 C41 0002 (strip) | 28.9 / 45.4 | 16.8 / 26.7 | 22.8 / 36.9 | 24.1 / 48.7 |
| Ektacolor400 C41 0003 | 16.4 / 33.7 | 18.4 / 33.0 | 22.3 / 45.9 | 22.8 / 47.4 |

- **Ektacolor400 0002.** Light at its bottom edge, up to about 16 rows deep, about 1 % of the crop. Black goes from -0.022 / -0.298 / -0.502 to 0.009 / 0.032 / 0.019; white barely moves. The teal cast is gone.
- **Vision3 250D 0004 has no strip** and is unchanged (11.4 / 23.2 Neutral), so its smaller teal cast (cause 1) stays: the frame is brighter than its roll, and its own base is 1.86 times the roll's in green and blue.
- **"No other scan more than 0.5 worse" is not met** for Ektacolor400 0001 and 0003: Neutral median 1.7 and 2.0 worse (Frontier 0.7 and 0.5). Their own levels did not change; the roll's colour balance did. It is the per-axis median of the estimates of its three frames (red/cyan, green/magenta, blue/yellow):

  | Ektacolor400 | Estimate before | Estimate after |
  |---|---|---|
  | 0001 | 15.4 / -10.5 / -4.9 | unchanged |
  | 0002 | 54.2 / -20.7 / -33.5 | 18.0 / -14.7 / -3.3 |
  | 0003 | 25.4 / -8.8 / -16.6 | unchanged |
  | Roll (median) | 25.4 / -10.5 / -16.6 | 18.0 / -10.5 / -4.9 |

  With the balance off the reports of 0001 and 0003 are identical before and after, and 0002 goes from 34.8 / 48.1 to 21.4 / 32.2 (all scans, Neutral: 19.4 / 36.7 to 19.1 / 32.8). Over the three frames of the roll Neutral goes from 17.4 / 40.1 to 17.1 / 29.9. The old numbers of 0001 and 0003 leaned on a balance that was taken partly from a wrong picture.
- The Frontier render of the scans is still much too dark, and Ektacolor400 0002 loses the lift the wrong black point gave it there (P-41).

## After P-43

Measured on 2026-12-24, on the machine of Q-03, with the four runs of "Why the limits moved". On camera captures, a confident rebate crop with the unlit carrier in it now gives way to the window of the frame's size ([ADR 0029](../../decisions/0029-camera-crop-without-carrier.md)). "Before" is "After P-42".

| Set and look | Before | After P-43 | Guard | Compared frames |
|---|---|---|---|---|
| Triplets, Frontier | 9.4 / 22.9 | 9.2 / 21.4 | <= 10 / <= 25 | 15 of 15 |
| Triplets, Neutral | 17.6 / 44.7 | 17.4 / 44.1 | <= 18 / <= 46 | 15 of 15 |
| LS-50, Neutral | 15.7 / 26.1 | 15.7 / 26.1 | <= 17 / <= 29 | 11 of 12 |
| LS-50, Frontier | 22.9 / 48.3 | 22.9 / 48.3 | <= 24 / <= 50 | 8 of 12 |

Only frames 01 and 02 changed (crop gap, median / p95 ΔE). The lines of the other 13 camera frames and of all scans are identical.

| Frame and look | Crop gap before | Crop gap after | Before | After |
|---|---|---|---|---|
| 01, Frontier | 8.2 % | 0.8 % | 7.5 / 26.0 | 7.1 / 17.1 |
| 02, Frontier | 9.4 % | 1.2 % | 12.5 / 29.1 | 10.9 / 23.4 |
| 01, Neutral | 8.1 % | 0.9 % | 8.0 / 39.2 | 8.0 / 23.8 |
| 02, Neutral | 9.4 % | 1.2 % | 14.5 / 49.3 | 13.5 / 44.8 |

- The rebate crop of both is the full width. Its confidence is 0.687 on 01 and 0.600 on 02 (0.591 with the frame's own base, at the import's first pass); the window's is 0.621 and 0.588. It starts 8.2 % in from the left and is 87.4 % of the width.
- **Without a flat field** (Frontier and Neutral, balance off) the reports are identical before and after: 10.7 / 23.1 and 17.3 / 44.8. The search by rebate was not confident on 01 and 02 there.
- **Scans.** A trial of the rule on the reference scans with a frame hint (the 645 aspect) took their crop gap from 2.0 to 3.5 % to 8.1 to 8.9 %, so they are left out of it.
- **Real import.** Frames 01 and 02 were also imported by the app's import code into a temporary 645 roll with the flat field. Both crops start 8.2 % in from the left and are 87.4 % wide and 97.0 % high, and the thumbnails show no carrier. On a 35 mm roll, which has no frame size to go by, they keep the full width as before.

## How Nikon Scan sets the points (R-08)

Measured on 2026-12-29 with `benchmark points`, on raw LS-50 scans and Nikon Scan 4's positives of the same frames. The question: which automatic rule for the black and white points comes closest to Nikon Scan on a film stock it was not built from? The outcome is in [ADR 0033](../../decisions/0033-no-points-rule-from-nikon-scan.md): **no rule passes.**

```text
benchmark points --manifest manifest.json --cache <folder> [--renders <folder>] [--json <file>]
```

**How it works.** Scan and positive are lined up and averaged over a grid 60 cells wide; clipped and uneven cells are left out. The model of Nikon Scan is the app's inversion with black and white points per channel, one tone curve and one matrix whose rows sum to 1, so greys stay grey. Curve, matrix and the constants of the rules are learned with one stock left out at a time, and the frames of that stock are scored. A frame's number is the median CIEDE2000 (D50) of its cells. It is not comparable with the per-pixel numbers above. The tone curve is there for scoring only.

**Pairs.** The first 12 (Q-09), 72 more frames of Vision3 250D on two rolls (70 scored), and 30 new C-41 frames, six each of Ektacolor 160, Ektacolor 400, Ektar 100, Gold 200 and Ultramax 400. The rules and settings were frozen before the 30 were read, and nothing was learned from them. All 30 pairs were checked by their film grain. Ektacolor 160 new 0003 and 0005 repeat pictures of the first 12; without them the medians of today's points and of R5 are the same to 0.1.

**The rules.** R1 to R4 were planned; R5 to R7 were added after the first run on the 12 pairs.

- R1: black at a learned distance from the film base, fixed proportions of the three ranges, one overall range per frame.
- R2: R1 moved so that the cells closest to neutral become grey.
- R3: a blend of R1 and today's points.
- R4: today's points with the balance of the channels shared by the roll.
- R5: the 0.5 and 99.5 percentiles of the picture without the holder strips, with one learned shift and scale for all frames.
- R6: R5 with the proportions pulled towards a constant. The learned pull was 0, so it equals R5.
- R7: R5 with the balance shared by the roll.

Median / worst frame, stock left out. "Scaled" gives today's points a learned shift and scale too, so that they are not marked down for the scale of the curve.

| Row | First 12 | 70 of 250D | **30 new** | 30 new, app's matrix |
|---|---|---|---|---|
| Best points per frame (ceiling) | 1.0 / 1.3 | 0.9 / 1.4 | 0.8 / 1.5 | 2.2 / 6.3 |
| Today's, as the app has them | 22.6 / 58.1 | 28.5 / 61.9 | 28.6 / 61.1 | 29.1 / 60.9 |
| Today's, scaled | 15.9 / 26.1 | 16.7 / 36.0 | 16.9 / 31.2 | 21.6 / 36.4 |
| R1 | 12.0 / 21.3 | 13.6 / 23.8 | 12.4 / 21.3 | 14.6 / 24.1 |
| R2 | 10.7 / 18.3 | 12.3 / 22.8 | 11.4 / 22.2 | 12.7 / 24.0 |
| R3 | 12.7 / 21.1 | 13.6 / 23.8 | 12.0 / 21.9 | 15.1 / 24.1 |
| R4 | 16.5 / 25.8 | 15.9 / 35.9 | 16.8 / 31.3 | 21.1 / 36.3 |
| **R5** (R6 is the same) | 5.2 / 13.1 | 6.5 / 23.8 | **6.9 / 13.0** | 8.0 / 15.2 |
| R7 | 6.2 / 11.9 | 6.9 / 27.4 | 7.8 / 15.6 | 9.8 / 19.8 |
| Picture without the holder, no shift or scale | 9.0 / 16.2 | 8.7 / 21.4 | 9.8 / 19.2 | 11.7 / 19.9 |

The mark: median at most 5, worst frame better than today's (scaled), no frame more than 2 worse than today's. R5 misses only the median; its largest loss on the 30 is 0.3. R1 to R3 also lose more than 2 on some frames.

R5 on the 30 by stock (median / worst): Gold 200 4.3 / 7.2, Ektar 100 4.5 / 9.7, Ektacolor 160 6.2 / 8.9, Ektacolor 400 8.2 / 9.0, Ultramax 400 9.5 / 13.0.

What the numbers say:

- **The holder strips are the main fault of today's points.** The crop of a scan includes the opaque strips of the film holder, by the owner's decision ([ADR 0025](../../decisions/0025-levels-on-film-only.md)). They put today's white at about 2.2 in density, where the picture needs 0.9 to 1.2. Leaving them out, with nothing else changed, takes the 30 frames from 28.6 to 9.8.
- **What is left is mostly the balance of the channels.** With red and blue shifted per frame to fit, Ektacolor 400 goes from 8.2 to 2.8; with the exposure too, Ektacolor 400 and Ultramax reach about 2. On the 250D frames the worst are scenes with a strong cast of their own, which Nikon Scan keeps and percentiles per channel take out. R7 keeps more of it but does worse on other scenes.
- **What Nikon Scan keeps:** the proportions of the ranges, per process. Green to red is 1.17 on C-41 (1.16 to 1.18 over three stocks) and 1.04 on ECN-2 (0.99 to 1.10); green to blue is 0.92 and 1.01. **What it changes** from frame to frame is the overall range (exposure) and the black points: their distance from the film base differs by stock and frame, so it is no fixed offset. The absolute distances also depend on where the model's curve is pinned.
- **Fixed proportions alone are not enough.** R1 has them and fails on all three sets.
- **The matrix.** The fitted one lowers the ceiling (0.8 against 2.2). With R5 it is closer on only 17 of the 30 frames, so it is no clear gain without better points.
- **Without the tone curve the order changes.** In a rough check outside the tool, with the app's matrix and linear tones, today's gave 19.0, the picture without the holder 22.4 and R5 26.1: the picture came out much too bright. With one exposure fitted per frame it was 13.7 for today's and 9.4 for R5. These scores do not show how the app's own picture would look.

How far to trust it:

- The scores and the tool's constants for R5 were calculated again with separate code and agree. No test pair and no pair of the scored stock was in the learning.
- Resampling the 30 frames puts R5's median between 4.8 and 8.0.
- The limit for uneven cells was chosen after the first results and then frozen. On the 30, R5 fails at the tighter limit (5.5) and with none (7.5) too.
- Red is clipped in the clear film of Gold 200 and close to it on others. The black points it moves are too few and move too little to change the outcome.
- The new pairs are all C-41 from one scanner. The holder is left out by a fixed margin of the crop, not found.

## After P-47

Measured on 2026-12-30, on the machine of Q-03, with the four runs of "Why the limits moved". Scans now leave the strips of the film holder out of the automatic levels and colour balance, and their white points get a margin of 0.10 in density ([ADR 0034](../../decisions/0034-holder-strips-out-of-scan-levels.md)). "Before" is "After P-43".

| Set and look | Before | After P-47 | Guard before | Guard now | Compared frames |
|---|---|---|---|---|---|
| Triplets, Frontier | 9.2 / 21.4 | 9.2 / 21.4 | <= 10 / <= 25 | unchanged | 15 of 15 |
| Triplets, Neutral | 17.4 / 44.1 | 17.4 / 44.1 | <= 18 / <= 46 | unchanged | 15 of 15 |
| LS-50, Neutral | 15.7 / 26.1 | **22.5 / 37.0** | <= 17 / <= 29 | <= 24 / <= 39 | 11 of 12 |
| LS-50, Frontier | 22.9 / 48.3 | 15.9 / 27.2 | <= 24 / <= 50 | <= 17 / <= 29 | 12 of 12 (was 8) |

- **Neutral no longer holds its old limit, so the owner approved new ones for the scans** (2026-12-30): Neutral is loosened, Frontier is tightened and now asks for all 12 frames. Both leave about the room the old ones had. The camera limits stay.
- **Why Neutral moved.** Its picture is now 10 to 27 brighter in L* than Nikon Scan's. Neutral is linear, Nikon Scan has a tone curve, and the strips used to darken Neutral enough to hide the difference.
- **Frontier, which has a tone curve, is the fairer comparison, and it is much closer.** All 12 frames now register, also the four that were too dark to be matched before.

On 114 LS-50 scans (12 rolls, the 12 above among them) the strips are found on every one, on both long sides, and no picture is taken for a strip. The white points were compared with a cut read by eye, the same for all scans (28 px from the left and 34 px from the right of about 1060). They agree within 0.02 in density on 96. On these 18 they are lower, by at most 0.09: Ektacolor160 0002; Ektacolor400 0003; Vision3 250D, roll A 0006, 0011, 0013, 0017 and 0022, roll B 0048 and 0067; and, of the new pairs of R-08, Ektacolor160 0001, 0002, 0004 and 0005, Ektacolor400 0002, Ektar100 0005, Gold200 0002, and Ultramax400 0003 and 0005.

## After P-48

Measured on 2026-12-30, on the machine of Q-03, with the four runs of "Why the limits moved", but **from now on `--balance off` for the scans too**. The app no longer applies a colour balance to scans ([ADR 0035](../../decisions/0035-no-roll-balance.md)). "Before" is "After P-47".

| Set and look | Before | After P-48 | Guard before | Guard now | Compared frames |
|---|---|---|---|---|---|
| Triplets, Frontier | 9.2 / 21.4 | 9.2 / 21.4 | <= 10 / <= 25 | unchanged | 15 of 15 |
| Triplets, Neutral | 17.4 / 44.1 | 17.4 / 44.1 | <= 18 / <= 46 | unchanged | 15 of 15 |
| LS-50, Neutral | 22.5 / 37.0 | 21.2 / 36.6 | <= 24 / <= 39 | <= 23 / <= 39 | 11 of 12 |
| LS-50, Frontier | 15.9 / 27.2 | **11.7 / 25.2** | <= 17 / <= 29 | <= 13 / <= 27 | 12 of 12 |

The owner approved the tighter limits (2026-12-30).

On 114 LS-50 scans (Neutral look), the cast is the distance of the picture's mean a\* and b\* from Nikon Scan's, averaged over the roll. "Clipped" counts scans with a channel at 255 in more than 1 % of the picture. Both leave out a border of 5 %:

| Roll | Scans | Cast, balance on | Cast, off | Clipped, on | Clipped, off |
|---|---|---|---|---|---|
| Ektacolor160 | 2 | 5.0 | **8.1** | 1 | 0 |
| Ektacolor160, R-08 | 6 | 8.7 | **9.9** | 0 | 0 |
| Ektacolor400 | 3 | 14.0 | 9.8 | 2 | 0 |
| Ektacolor400, R-08 | 6 | 17.4 | 9.9 | 4 | 0 |
| Ektar100 | 1 | 11.7 | 4.1 | 1 | 0 |
| Ektar100, R-08 | 6 | 7.9 | 3.9 | 1 | 1 |
| Gold200, R-08 | 6 | 23.4 | 3.5 | 6 | 2 |
| Ultramax400, R-08 | 6 | 21.4 | 12.0 | 6 | 0 |
| Vision3 250D | 4 | 14.1 | 5.3 | 3 | 0 |
| Vision3 250D, roll A | 36 | 20.0 | 12.1 | 11 | 6 |
| Vision3 250D, roll B | 36 | 14.0 | 7.8 | 26 | 3 |
| Vision3 500T | 2 | 10.6 | 7.4 | 1 | 0 |
| **All** | **114** | **16.1** | **9.1** | **62** | **12** |

- **Worse in cast, 8 scans:** Ultramax400 0006 of R-08 (9.4 to 23.2); Ektacolor160 0002 (5.8 to 9.6) and 0001 (4.3 to 6.7); of the R-08 roll 0005 (6.6 to 9.6), 0004 (9.0 to 11.0), 0001 (14.6 to 16.0), 0002 (7.6 to 8.2) and 0003 (6.7 to 7.1).
- **Worse in clipping and over 1 %, 10 scans** (share of the worst channel): Ektar100 0003 of R-08 (7.3 to 7.7 %); 250D roll A 0036 (2.2 to 5.3 %), 0010 (0.3 to 3.3 %), 0008 (0.7 to 2.0 %), 0005 (1.0 to 1.8 %), 0006 (1.5 to 1.8 %) and 0031 (0.9 to 1.4 %); roll B 0055 (1.1 to 2.8 %), 0052 (1.4 to 2.6 %) and 0041 (0.7 to 1.2 %). All ten have less cast than before.
- The scans were measured again with the finished code: all 114 give the figures of "off" exactly.
- A balance per frame gives a mean cast of 17.7, one per roll from near-neutral areas 15.6.

## Every limit before the release (Q-06)

Measured on 2026-12-31 at commit 0021337 (after P-49), release build, on the machine of Q-03: Ryzen 5 5600X, 32 GB, SSD, Windows 10, RTX 3080, a 59.94 Hz display, window 1280 x 800.

**This is not the reference laptop.** With the owner's agreement this PC stands in for it, once as it is (6 cores) and once limited to 4 cores (8 threads, `RAYON_NUM_THREADS=8`). A laptop of 2020 has slower cores and 8 GB, so rows that use more than two thirds of their limit are marked "tight": they may miss it there.

Figures are median / worst. MB is 10^6 bytes. "Every tool" means noise reduction 50/50, three mixer values, split toning, a vignette, a 0.5 degree straighten and output sharpening. The scan is a real LS-50 scan of 23.5 MP with infrared, cleaned by nkscan; the triplets are 24.2 MP D600 files.

| Limit | 6 cores | 4 cores | Result |
|---|---|---|---|
| Start to a usable Library, <= 2 s | 0.52 / 0.63 s; first launch 0.80 to 0.88 s | 0.54 / 0.58 s; first launch 0.83 to 1.06 s | holds, but not cold (below) |
| Idle memory, <= 300 MB | 114 / 118 MB | 116 / 122 MB | holds after the start; **over it in some runs after scrolling** (below) |
| Installer, <= 40 MB | Windows 7.8 MB, macOS 12.2 MB | | holds |
| Open a frame, <= 1.5 s | 1.23 / 1.29 s; every tool 1.38 / 1.41 s | 1.33 / 1.36 s; every tool 1.50 / 1.54 s | **missed on 4 cores with every tool**; tight otherwise |
| Slider to updated preview, <= 100 ms | 182 / 338 ms; every tool 250 / 261 ms | 183 / 349 ms; every tool 270 / 281 ms | **missed** |
| 1:1, first region after a change, <= 3 s (6 cores) | 1.47 / 1.52 s; every tool 2.66 / 2.71 s | 1.64 / 1.67 s; every tool 2.99 / 3.03 s | holds on 6 cores, tight; at the limit on 4 |
| 1:1, region already rendered, <= 50 ms | 102 / 112 ms | 102 / 111 ms | **missed** on screen (4 ms in the service) |
| Automatic analysis, <= 500 ms | 122 / 128 ms | 127 / 130 ms | holds |
| Export with dust removal, <= 10 s (4 cores), <= 6 s (8 cores) | TIFF 4.6 / 4.6 s, JPEG 1.9 s; every tool 6.0 / 6.0 s | TIFF 4.8 / 5.1 s, JPEG 2.2 s; every tool 6.4 / 6.6 s | holds on 4 cores; 8 cores not measured, and 6 cores with every tool are at that limit (up to 6.3 s in the running app) |
| Peak memory during export, <= 1.5 GB | up to 2.22 GB (table below) | up to 2.21 GB | **missed** |
| Import per frame, <= 8 s | scan 10.8 / 11.0 s | scan 10.8 to 11.0 / 11.1 s | **missed** |
| Triplet merge per frame, <= 10 s | 4.9 / 5.2 s | 4.9 to 5.0 / 5.3 s | holds |
| Grid of 5,000 frames, 60 fps, lazy thumbnails | 16.7 ms a frame, 99th percentile 16.9 ms | same | holds |
| Search over 50,000 frames, <= 100 ms | slowest query 38 ms | 38 ms | holds |
| Colour switch, <= 50 ms | | | **open**, needs the light (below) |
| Guided capture, <= 15 s | | | **open**, needs the light and the camera (below) |

The quality limits, with the four runs of "After P-48", give exactly the figures recorded there. The six golden cases show a difference of 0.000.

| Set and look | Measured | Limit | Compared frames |
|---|---|---|---|
| Triplets, Frontier | 9.2 / 21.4 | <= 10 / <= 25 | 15 of 15 |
| Triplets, Neutral | 17.4 / 44.1 | <= 18 / <= 46 | 15 of 15 |
| LS-50, Neutral | 21.2 / 36.6 | <= 23 / <= 39 | 11 of 12 |
| LS-50, Frontier | 11.7 / 25.2 | <= 13 / <= 27 | 12 of 12 |

### What the misses are

- **Slider.** With a normal drag (a move every 16 ms) the picture does not change at all until the mouse pauses: the 40 ms delay before a request starts again with every move. One step takes 182 ms: 46 ms before the request, 102 ms for the render and its transfer to the window, 34 ms in the window afterwards. The render alone takes 47 ms (118 ms with every tool, which is over the limit by itself). The earlier benches timed only the render. The first step on a frame that was never edited is the slowest (about 340 ms); why was not looked into.
- **Region at 1:1.** The service needs 4 ms. Of the 102 ms on screen, about 70 ms are the service and the transfer. What was already on screen moves at once; the figure is for the newly uncovered part.
- **Opening a frame** on 4 cores with every tool on is at the limit: three series gave medians of 1.50 to 1.52 s, worst 1.54 s.
- **Import.** About 10 s of the 10.8 s is the compressed write of the scan and its infrared plane (188 MB). It does not get faster with more cores. The same write without compression takes 0.24 s.
- **Memory during export.** TIFF 16 from the running app, highest private bytes (median of 3 runs, 6 cores):

| Recipe and view | App alone | With its WebView2 processes | Before the export, both |
|---|---|---|---|
| Automatic, from the Library | 862 MB | 1060 MB | 416 MB |
| Automatic, Develop with the 1:1 picture open | 1300 MB | 1594 MB | 957 MB |
| Every tool, from the Library | 1487 MB | 1690 MB | 416 MB |
| Every tool, Develop with the 1:1 picture open | 1925 MB | 2216 MB | 957 MB |

- **Idle memory** is counted for the app and all its WebView2 processes, as private working set: the memory only they hold (the Memory column of the Task Manager). After the start it is 114 MB with 5,000 frames and 88 MB with an empty library. Ten seconds after scrolling through all 5,000 frames it is 294 to 299 MB, but 380 to 386 MB in one run of each series, and 260 to 272 MB after a minute. Counted in other ways it is more: private bytes, which also count memory that is reserved or paged out, are 246 MB after the start and about 1070 MB after scrolling, 840 MB of it in the graphics process of WebView2. The working sets added up are 385 to 405 MB after the start, but that counts shared memory once for every process. Another graphics card may give other figures.

### Proposed issues

The first one was done in P-50 ([results](#previews-that-follow-the-slider-p-50)), the second in P-51 ([results](#importing-on-all-cores-p-51)), the third in P-52 ([results](#exports-within-15-gb-of-memory-p-52)), the fifth in U-41 and the sixth in U-43. For the fourth the cause was found in U-42 and the owner raised the limit ([cause](#memory-after-scrolling-a-large-library-u-42)). Each miss blocks the release (Q-07) until it is fixed or the owner changes the limit.

1. **Slider previews while dragging, and regions at 1:1:** draw during the drag instead of after it, and cut the transfer and window time. Covers the slider, the 1:1 region and opening with every tool on.
2. **Faster import of LS-50 scans:** compress the original on several cores.
3. **Less memory during export:** among others, release the 1:1 picture first.
4. **Memory after scrolling the Library:** find what the graphics process keeps.

Faults found while measuring, in the app as it is today:

5. **Serious: no picture after reopening an edited frame.** Edit a frame in Develop, go to the Library and open the same frame again: no preview appears. The view counts its requests from 1 again, and the service still holds the higher number from before and drops them (`use-develop.ts`, `DevelopService::render`; `use-detail.ts` already avoids this).
6. **Small:** a double-click on a thumbnail that is not selected does not open it, because the first click shows the tag bar and the thumbnail moves away. And a slider ignores its last released value when a later drag passes over it again (`packages/ui/src/Slider.tsx`).

### How it was measured

- **On screen** (`tools/scripts/budgets/measure-window.mjs`): start, idle memory, scrolling, opening, slider, 1:1 and export memory, in the real window with real mouse and key input. The clock runs from the input event to the animation frame after the new picture is drawn, so the time to show that frame is not in it. Only the export is started by its command instead of the dialog. The app is a build with its own identifier and a made-up library; the script refuses any other build and checks that the user's own settings folders did not change.
- **In the services** (`crates/gtp-app/tests/budgets.rs`, run with `tools/scripts/budgets/run-budgets.ps1`): analysis, export time, import and triplets. Its `-ExportMemory` measures an export without the app around it (850 MB, every tool 1480 MB), which is less than the running app needs and not the verdict.
- **Start is not cold.** Windows keeps the program's files in memory and this cannot be emptied without administrator rights. The first launch is one with a new WebView2 profile.
- **Scrolling:** 0 to 0.6 % of the frames came late; the longest gap was 50 ms. The repeats ran with the display at 143 Hz and held 60 fps too. At most 60 of 5,000 thumbnails exist at a time.
- **Search** is the existing test (`search_scale.rs`), which takes the best of five for each query.
- **Installers** are those of the bundle run on 0021337.
- A second agent repeated the start, idle memory, scrolling, export, import and Develop measurements, and the window measurements were made once more with 4 cores after the scripts were reviewed. Worst figures above include all of them.

```powershell
$env:GTP_BUDGET_SCANS = "<folder of LS-50 scans>"
$env:GTP_BUDGET_TRIPLETS = "<folder of D600 triplets>"
node tools/scripts/budgets/measure-window.mjs --build
node tools/scripts/budgets/measure-window.mjs            # add --cores 4
tools/scripts/budgets/run-budgets.ps1                    # add -Cores 4
tools/scripts/budgets/run-budgets.ps1 -ExportMemory
cargo test -p gtp-catalog --release --test search_scale -- --nocapture
```

### Still to measure, by the owner

On the Mac, in the project folder, with the app closed:

- [ ] **Colour switch.** Connect the light and run `cargo test -p gtp-capture --release --test scanlight_hardware -- --ignored --nocapture time_a_colour_switch`. The colours flicker dimly for a few seconds. Note the line that starts with "colour switch". The light does not confirm a colour, so the test asks for its version right after each change; the answer shows that the change was handled.
- [ ] **Guided capture.** Put a frame in the gate, set the camera to 1/30 s or faster, connect camera and light, and run `cargo test -p gtp-app --release --features tether --test calibration_hardware -- --ignored --nocapture time_a_guided_capture`. Note the three lines that start with "capture". It may be close to the limit: three shots take about 10 s and storing them about 5 s.

On the PC:

- [ ] **Cold start.** Run `pnpm build:app`, restart the PC, wait a minute, then start `target\release\grain-to-pixel-desktop.exe` and time with a stopwatch until the thumbnails are there.

## Previews that follow the slider (P-50)

Measured on 2027-01-01 in the real window, as in Q-06 (the same machine, scan and window of 1280 x 800, `measure-window.mjs --only develop`). Median / worst.

| On screen | Limit | 6 cores, before | 6 cores, after | 4 cores, before | 4 cores, after |
|---|---|---|---|---|---|
| One slider step | 100 ms | 182 / 338 ms | 40 / 186 ms | 183 / 349 ms | 40 / 185 ms |
| One slider step, every tool | 100 ms | 250 / 261 ms | 57 / 64 ms | 270 / 281 ms | 61 / 67 ms |
| 1:1, move to another area | 50 ms | 102 / 112 ms | 48 / 49 ms | 102 / 111 ms | 48 / 49 ms |
| Open a frame, first picture | 1.5 s | 1.23 / 1.29 s | 1.11 / 1.11 s | 1.33 / 1.36 s | 1.21 / 1.24 s |
| Open a frame, first picture, every tool | 1.5 s | 1.38 / 1.41 s | 1.08 / 1.12 s | 1.50 / 1.54 s | 1.21 / 1.26 s |

- **A drag with a move every 16 ms** showed no picture at all before. Now a new one comes every 32 to 34 ms, with every tool on every 43 to 50 ms (the longest gap was 105 ms). Each is 62 to 85 ms behind the mouse (median per run; worst 133 ms), because a move may have to wait for the picture before it. No request was superseded.
- **The first step after the program starts** is the one that is over the limit: 185 ms, and 40 ms for all that follow. A profile shows that for about 95 ms no code of the app runs: WebView2 hands over the first mouse move late. The 340 ms in Q-06 included it.
- **After a pause in the drag** of more than 200 ms the sharp picture is being made. With every tool on, the next step then takes 98 to 152 ms, because the stage that is running has to finish first (270 ms before).
- **The size** was 640 px throughout: the picture is at most 530 px high in this window. Zoomed in to 1:1, where more pixels are on screen, it starts at 768 px, goes to 1024 px after three pictures and stays there (4 cores, automatic recipe, three drags). Render and transfer alone, on 4 cores: 768 px 37 ms (every tool 56), 1024 px 59 ms (90), 1600 px 130 ms (220), 2048 px 164 ms (314). With the automatic recipe about half of it is the transfer to the window, some 10 ms per MB.
- **The sharp picture** after the release takes as long as before (175 to 181 ms, every tool 291 to 319), and so does a step by key, which asks for it directly. When a frame opens it follows the first picture after 0.2 to 0.4 s.
- **At 1:1** the time is for the newly uncovered part in this window. In a much larger window a jump over its whole width moves more data and takes longer.

## Importing on all cores (P-51)

Measured on 2027-01-01 with `budgets.rs`, release build, on the machine of Q-06 and with the same scan. "Before" is the old writer on the same day, except where Q-06 is named. Median / worst of 5 runs, "before" and the exports of the scan of 3.

| Limit | 6 cores, before | 6 cores, after | 4 cores, before (Q-06) | 4 cores, after |
|---|---|---|---|---|
| Import a scan with infrared, <= 8 s | 10.9 / 10.9 s | 1.08 / 1.15 s | 10.8 to 11.0 / 11.1 s | 1.14 / 1.22 s |
| Import a camera triplet, <= 10 s | 5.0 / 5.2 s | 3.0 / 3.1 s | 4.9 to 5.0 / 5.3 s | 3.5 / 3.5 s |
| Export the scan as TIFF, <= 10 s | 4.5 / 4.5 s | 1.6 / 1.7 s | 4.8 / 5.1 s | 2.0 / 2.1 s |
| The same, every tool on | 6.0 / 6.0 s | 2.9 / 2.9 s | 6.4 / 6.6 s | 3.4 / 3.5 s |

- **What changed.** The strips of about 1 MB are compressed on all cores and written in order, laid out as before. At one level the file is byte for byte the one the `tiff` crate writes, whatever the number of threads.
- **The level.** Stored sizes, the default level against the fast one, both on all cores:

| Original | Default level | Fast level | Import, 6 cores |
|---|---|---|---|
| Scan and infrared plane (188 MB raw) | 141.2 MB | **139.9 MB** | 2.35 s, fast **1.08 s** |
| Three planes of a camera triplet (145 MB raw) | **57.6 MB** | 74.4 MB | **3.0 s**, fast 2.1 s |

- So scans and exports use the fast level, and camera planes and unconverted negatives the default one (bold). On 3 scans and 8 finished pictures the fast level gave files from 1.3 % smaller to 0.1 % larger.
- **Memory** did not change: at most 870 MB private bytes during the import of a scan before, and 885 MB after; 1.67 and 1.68 GB for the triplets with their exports.
- **Another reader.** Windows' own TIFF decoder (WIC) opens a stored scan and its infrared plane, and every value is identical.
- **Editing during an import** is a little slower, since both now want all cores. A 1024 px preview in the service, 6 cores, while three scans are imported (4.2 s instead of 41 s): median 35 ms instead of 27 with the automatic recipe, and 90 ms instead of 59 with every tool on, worst 167 ms.

## Exports within 1.5 GB of memory (P-52)

Measured on 2027-01-01 in the real window with `measure-window.mjs --only export`, on the machine of Q-06 (6 cores) and with the same scan; "before" is the version after P-51. Highest private bytes of the app's own process while it exports as 16-bit TIFF, median / worst of 3 runs. The limit is 1500 MB, and since P-52 it counts this process only.

| Recipe and view | Before | After |
|---|---|---|
| Automatic, from the Library | 863 / 864 MB | 696 / 697 MB |
| Automatic, 1:1 picture open | 1299 / 1299 MB | 783 / 786 MB |
| Automatic, edited at 1:1 during the export | 1467 / 1614 MB | 849 / 872 MB |
| Every tool, from the Library | 1489 / 1490 MB | 1205 / 1208 MB |
| Every tool, 1:1 picture open | 1928 / 1928 MB | 1288 / 1289 MB |
| Every tool, edited at 1:1 during the export | 2476 / 2515 MB | **1415 / 1418 MB** |

- **What changed.** The render works on the scan itself instead of on a copy beside it (282 MB), and frees the infrared plane after the dust stage. Each exported frame releases the 1:1 view's two pictures (384 MB) first. Exported frames and 1:1 renders take turns.
- **Editing during an export** is new in this table: one job exports the frame three times while the exposure is changed by one step after another at 1:1. The price of taking turns is the wait for the frame being exported. A step is on screen after 2.6 s instead of 0.5 s with the automatic recipe (worst 2.9 s), and after 5.3 s instead of 1.5 s with every tool on (worst 5.4 s). After the export it is as before, 0.3 s and 1.0 s.
- **Time and files.** One export takes 1.6 s (automatic) and 2.9 s (every tool), not more than before, and the pixels are identical.
- **With its WebView2 processes** the peak is 901 to 1205 MB with the automatic recipe and 1411 to 1748 MB with every tool on (medians). Those processes hold 200 to 400 MB, before the change and after it.
- **Where the peak is.** Noise reduction, about 900 MB on top of the picture it works on.
- **Not covered:** opening another frame, making thumbnails or importing while an export runs. Each reads a full-size scan and does not wait for the export, so the limit can be passed then. This was not measured.

## Memory after scrolling a large library (U-42)

Looked into on 2027-01-01 in the real window, on the machine of Q-06 and with the same artificial library of 5,000 frames, at commit eccac8a (after P-52). Counted as in Q-06: private working set of the app and its WebView2 processes. **The owner raised the limit from 300 to 400 MB; the app was not changed.**

Ten seconds after scrolling, six runs of the full scroll test gave 302 to 307 MB. Right after it they were at 397 to 406 MB. One run of a shorter test (a single pass through the grid) was still at 369 MB after ten seconds, and the highest figure of Q-06 was 386 MB.

Three things add up. The app's page leaks nothing: the number of elements in it stays the same, and a forced clean-up after WebView2's own frees nothing more.

| What | Process | After the start | Ten seconds after scrolling |
|---|---|---|---|
| About 2,000 thumbnails uploaded for drawing. WebView2 keeps that many, though at most about 60 are in the page | graphics | 25 to 30 MB | 100 to 107 MB |
| The last 600 thumbnails as files, which the app keeps on purpose (34 MB) | browser | 26 to 30 MB | 67 to 71 MB |
| What laying out the cells leaves behind, until WebView2 cleans up | page | 35 to 40 MB | 104 to 107 MB cleaned up, about 160 MB before |

- **Why some runs were much higher.** WebView2 decides itself when to clean up, usually within ten seconds. The runs of 369 to 386 MB were read before that.
- **Graphics memory.** The graphics process holds about 840 MB of private bytes after scrolling, 130 MB after the start. WebView2 reports 263 MB of uploaded pictures in it. On a computer without a graphics card of its own, these pictures are in normal memory. This was not measured.

What was tried, on a test copy (one to three runs each, ten seconds after scrolling):

| Change | Result | Why not |
|---|---|---|
| Two start options of WebView2: at most 64 MB of uploaded pictures (`--force-gpu-mem-discardable-limit-mb`), and a clean-up asked for by the page (`--js-flags=--expose-gc`) | 248 to 259 MB, scrolling and Develop as fast as before | works, but Microsoft advises against such options in finished apps; the owner chose the higher limit |
| Thumbnails drawn on canvases at the size they are shown, 120 to 600 files kept | 196 to 346 MB | not reliable, and after a jump the thumbnails come 20 to 30 ms later |
| WebView2's low memory target for a moment | 275 to 299 MB | moves the page's memory out and frees almost none of it |
| Rows used again, a simpler cell layout | no less left behind | no use |

Not measured: a Mac, and a window much larger than 1280 x 800.
