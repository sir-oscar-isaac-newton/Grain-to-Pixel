# 0036. Colour negative scans are cleaned by nkscan's dust cleaner

- Status: Accepted
- Date: 2026-12-31

## Context

The app removes dust with its own fill (`gtp-edit`, `remove_dust`). [R-09](../docs/research/dust-cleaning.md) compared it with the cleaner of the nkscan library, which the app already depends on ([ADR 0032](0032-nkscan-as-a-library.md)): on colour negative film nkscan leaves far fewer visible spots. It damages silver film, and it needs the whole scan at full size. The owner approved using it, with the choices below. This replaces point 4 of ADR 0032.

## Decision

1. **The recipe says which cleaner:** `dust.cleaner`, `nkscan` or `fill`, `nkscan` by default. A recipe saved before the field existed means `nkscan`, so **frames already edited switch too**. `threshold` and `grow_px` keep their saved values and are used by `fill` only.
2. **The Dust panel offers both**, named "nkscan" and "Simple fill".
3. **nkscan works on the scan at full size**, before any smaller copy is made, so the preview shows what the export gives. The wrapper is `gtp_ingest::clean_dust` (only `gtp-ingest` depends on nkscan); `gtp-app` decides when it runs (`services::dust`).
4. **Automatic values do not depend on the cleaner.** Film base, automatic levels, frame detection and the histogram of the analysis are measured on the scan as stored. The negative export (P-46) is not cleaned by either.
5. **The simple fill runs instead, and the panel says why:**
   - black-and-white rolls, silver or chromogenic;
   - nkscan finds no clear film to measure the infrared against;
   - nkscan would rewrite more than **half of the picture**. Measured: 27 to 43 % on 24 colour scans (2000 and 4000 dpi); in R-09's simulations on one scan, 76 % on silver film and 64 % on weak silver;
   - the scan has fewer pixels than a 35 mm frame at **1900 dpi** along its long edge.
6. **The resolution is read from the size of the scan** (5959 pixels of a 35 mm frame at 4000 dpi), not from a stored value or the TIFF tag: the app's own files carry no resolution, and nkscan's result hardly depends on the number.

The lowest resolution with real scans is 2000 dpi. There, of the light spots that the infrared plane shows in flat surroundings (830 on six scans), the simple fill at its default left 51 % visible and nkscan 2 %. The app can also scan at 1000 dpi, but no such scan was at hand. On halved 2000 dpi scans nkscan still removed all 39 spots, but that is not what the scanner does at 1000 dpi, so 1000 dpi scans get the simple fill until a real one is measured.

## Consequences

- **Pictures already edited change slightly** when they are next shown or exported: less dust, and nkscan also lowers the noise of the pixels it rewrites.
- A frame opens later: on a 4000 dpi scan, about 0.3 s became 0.9 s (release build). The cleaner runs at opening whatever the recipe says, and its result is kept beside the uncleaned copy, so changing the choice is as quick as any slider. Each of the four cached frames holds about 34 MB more.
- A full export took 5.0 s instead of 4.4 s, and the first 1:1 view 1.1 s instead of 0.6 s. Peak memory stayed under 1 GB.
- A thumbnail of a frame that is not open now decodes and cleans the full scan: 1.0 s instead of 0.35 s on a 4000 dpi scan. A change that redraws a whole roll, such as its film type, takes about three times as long in the background.
- nkscan can correct a long, opaque hair too far: in one of six frames looked at, a light line became a thin dark one in the dark parts of the picture. The simple fill leaves parts of the same hair light.
- A small or tightly cropped scan of another program counts as low resolution.
- A scan or an import stores a thumbnail of the uncleaned scan first, so it is not slowed down. When the job finishes, the new frames with an infrared plane get a cleaned thumbnail in the background, about a second each. Thumbnails stored before this change stay as they are until the frame is saved or rendered again.
- The doubt about the origin of nkscan's cleaner (ADR 0032, point 5) now concerns code the app runs.
