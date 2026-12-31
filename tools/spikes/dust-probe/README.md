# dust-probe (R-09)

Compares the app's dust removal (`gtp_edit::remove_dust`) with the one in the nkscan library (`nkscan::dust`, 0.22.0) on stored 4000 dpi LS-50 scans. Both work on the raw linear negative, before inversion, and both results then get the same conversion. The findings are meant for `docs/research/dust-cleaning.md`.

It is outside the workspace on purpose, like `nkscan-probe`: it is a one-off measurement and must not become part of any build or CI run. `rust-toolchain.toml` here picks the Rust version nkscan needs.

No scanner is needed. The scans are only read. Everything it writes goes to `probe-out`, which git ignores, because the pictures are private.

## The list of scans

`probe-out/scans.json` names the scans:

```json
{"scans": [
  {"id": "gold-1", "path": "C:/scans/gold.tif", "role": "tune", "stock": "Gold200"},
  {"id": "app-1", "path": "C:/scans/app.tif", "ir_path": "C:/scans/app_IR.tif", "role": "extra", "stock": "app scan"}
]}
```

A scan is a 16-bit TIFF with red, green, blue and infrared, linear (not sRGB). `ir_path` is for a 3-channel scan with its infrared plane in a second file. `role` is `tune` (used to choose our setting and to fit the artificial dust), `score` (used to report) or anything else (in neither half).

## Commands

Run them from this folder, in this order. `--scans` takes `all`, `tune`, `score` or ids joined by commas. Scans are handled one at a time, so a process holds only one in memory; to go faster, run two processes on different scans, with `RAYON_NUM_THREADS` set so that they share the cores.

```bash
cd tools/spikes/dust-probe
cargo test --release
cargo run --release -- tune --scans tune    # threshold x grow on the real dust and clean areas
cargo run --release -- report               # writes summary.md and chosen.json
cargo run --release -- real --scans all     # the cleaners on the scans as they are
cargo run --release -- synth --scans all    # artificial dust, and how like the real it is
cargo run --release -- pick --scans all     # places for the blind comparison
cargo run --release -- sheet                # sheet-spots.csv and the crops
cargo run --release -- sheet --scans gold-1 --at 1200,3400   # crops of one place
cargo run --release -- bench --scans gold-1     # time and memory
cargo run --release -- limits --scans gold-1    # black and white, odd infrared planes, tiny images
cargo run --release -- report               # again, with everything in it
```

The commands after `tune` read our chosen setting from `probe-out/chosen.json`, or take it from `--chosen 0.3,1`.

## Real dust, the main removal figure

- A **spot** is a run of at least 4 pixels whose infrared, with the red light's leak taken out, is over 15 % under the middle value of its 48 px block. The **holder** is a large area, darker than 60 % of clear, that reaches the edge of the scan; spots within 60 px of it are left out.
- Its **ring** is the pixels 4 to 11 px from it, off other dust. Its surroundings are **flat** when the mean L* of the ring's eight sectors differ by at most 4.
- A spot is **visible** when its mean L* in the converted original is over 3 above its ring (darker by over 3 is counted apart).
- After cleaning: the share of visible spots still over 3 L* off the ring, the median of what is left, and the share now over 3 on the other side. The ring's level is always the ORIGINAL picture's, so a cleaner that smooths the ring gains nothing.

Given pooled, and as the mean over the scans with at least 20 spots, because a few scans hold most of them.

## Choosing our setting

Threshold 0.1 to 0.6 in steps of 0.05 and grow 0 to 3, on the tuning scans only. **Damage** is the share of pixels off natural dust and holder (12 px margin) that change by over Delta E76 2 in the undusted original. The rule: among the settings with damage of at most 0.25 % (mean over the tuning scans), the one that leaves the smallest share of visible spots (mean over the tuning scans); ties go to less damage. The report lists what limits of 0.5 % and 1 % would give.

## Outside dust

On the pixels off natural dust and holder: the energy of lightness less its 3 by 3 mean after and before, at 1 px (grain and the finest detail) and on 4 px cells (coarser than grain), in flat and in detailed blocks; the mean shift of L*, a* and b*; the change of L* averaged over blocks of 1, 5 and 16 px; and over up to 600 sharp picture edges per scan, the mean profile's steepest step and 10 to 90 % width. The edges are found once, on the original.

## The artificial dust

Dust multiplies the linear light let through: `rgb *= 1 - s * m`, `ir *= (1 - s * m_ir) ^ ratio`. 620 pieces a scan: 600 specks (radius mostly 1.5 to 4 px, a tail to 25; half round, half irregular), 12 hairs, 4 scratches on the base and 4 in the emulsion. `s`, the visible depth, is mostly 0.1 to 0.5 with a tail to opaque. `ratio`, infrared density over visible, is 0.9 to 1.6 with the median 1.2; it is also set to 0.9, 1.0, 1.3 and 1.6 for every piece for the sensitivity table. The infrared shape is 0.1 px narrower on each side, moved 0.6 px along the film, and has no further blur (the edge blur is 1.0 px in the colour planes and 0.65 px in infrared).

These edge figures were fitted on the tuning scans, by holding the artificial spots beside the real ones with the same detector and the same measures (core depths, density ratio, edge width, area ratio, offset). The measured density ratio of small real spots stays higher than the artificial one's.

The emulsion scratch (lighter towards the film base, faint in infrared) is a guess that nothing measured; it is reported apart and is in no total.

The per-pixel Delta E on artificial dust has a floor: filled pixels carry other grain than the pixels they replace. Read removal from the spot columns.

## How nkscan is fed

As `clean_frame` in the library's `scan/clean.rs`: red and infrared decimated to about 2.5 million pixels for calibration, the whole frame if that finds no clear film, and a refusal if that finds none either; LS-50, normal quality, 4000 dpi, colour negative. A stored scan that is taller than wide runs along the film downwards, so its planes are turned first: the library's own planes run along the film from left to right, and one step of it looks at neighbours in that direction.

## The blind comparison

`sheet` writes `probe-out/sheet/<name>_<cleaner>.png` for `original`, `ours-default`, `ours-chosen` and `nkscan`: 300 scan pixels square, enlarged twice by pixel repetition. The file names give the cleaner away, so show them shuffled and unnamed.

The places come from the original picture and its infrared plane only, the scoring scans first and the others where those have too few:

- specks: in each scan, the flat-surrounding visible spot (up to 300 px) at the 0.9 quantile by contrast, then 0.97: clearly visible, not the showiest
- groups: the window with the most such specks
- hairs: the longest visible spots of 80 px and more that fill under a quarter of their box
- fine detail: the window with next to no IR dust (at most 30 px) and the most energy at 4 px, at least 10
- flat: the same, light (L* 60 and up), with the least energy, at most 1
- holder: the holder's inner edge, a third and two thirds of the way along
- differ: the one exception to "the original only": the window where any two cleaners are furthest apart on average, with no view on which is right
