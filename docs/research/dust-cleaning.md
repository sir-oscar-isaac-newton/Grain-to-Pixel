# Dust cleaning: ours and nkscan's (R-09)

Issue 455. Question: which infrared dust cleaner gives the better picture on the owner's LS-50 scans, and should ours change?

**Recommendation: offer nkscan's cleaner in the app, for colour film with an infrared plane.** The owner preferred it in a blind comparison, and it leaves the least dust. Ours stays for scans nkscan's refuses. nkscan's must be blocked for silver black and white film, which it damages. The change to the app gets an issue of its own.

## The two cleaners

| | Ours (`gtp_edit::remove_dust`) | nkscan 0.22.0 (`nkscan::dust`, normal quality) |
|---|---|---|
| Finds dust | infrared under `clear × (1 − threshold)`, widened by `grow` pixels | calibrates on clear film with red and infrared, then weighs every pixel (follows Digital ICE, with LS-50 settings) |
| Repairs | fills the marked pixels from their surroundings | divides the shadow out and keeps what is under it; blends with neighbours where it is deep |
| Touches | only the marked pixels | on average 24 to 33 % of the clean pixels by over 2 %, mostly grain |
| Settings | threshold and grow (app defaults 0.5 and 2) | none used here |

## How it was tested

The tool is [`tools/spikes/dust-probe`](../../tools/spikes/dust-probe/README.md); its README defines every measure. Both cleaners got the same raw linear scan at full size, before inversion, and both results the same conversion.

- **Scans:** 12 VueScan scans at 4000 dpi with infrared (Ektacolor 160 and 400, Ektar, Gold, Ultramax, Vision3 250D and 500T) and 2 app scans of one further frame (1x and 2x). They hold light dust, dense fields of small specks, hairs, fine detail and the holder edge. Six scans chose our setting (tuning half); the other six gave the figures below (scoring half).
- **Real dust left:** spots found in infrared alone, in flat surroundings, that are over 3 L* lighter than the ring around them. "Left" means still over 3 L* off the original ring after cleaning.
- **Damage:** share of pixels away from dust and holder that change by over Delta E 2.
- **Artificial dust** on the same scans, fitted to the real dust of the tuning half.
- **Blind comparison:** 12 sheets chosen by the original picture, not by the results. Each showed the uncleaned crop and four versions, numbered 1 to 4 and shuffled on every sheet. The key was opened after the owner had answered. The crops stay private.

## Blind comparison

| Sheet | Picture | Picked as best |
|---|---|---|
| 1 | hair, `250d-0036` | nkscan |
| 2 | fine detail, `ec160-0002` | same (no dust seen) |
| 3 | speck, `250d-0036` | nkscan |
| 4 | fine detail, `ektar-0004` | same (no dust seen) |
| 5 | long hair, `gold-0004` | ours 0.3/1 and 0.2/1 |
| 6 | fine detail, `gold-0004` | nkscan |
| 7 | holder edge, `ec400-0003` | nkscan |
| 8 | speck, `ec400-0003` | nkscan |
| 9 | speck, `ec160-0002` | nkscan and ours 0.3/1 |
| 10 | many specks, `250d-0036` | nkscan |
| 11 | flat area, `ektar-0004` | nkscan |
| 12 | many specks, `500t-0002` | nkscan |

| Version | Best alone | Best, shared |
|---|---|---|
| nkscan | 8 | 1 |
| ours 0.3/1 (threshold/grow) | 0 | 2 |
| ours 0.2/1 | 0 | 1 |
| ours 0.5/2 (app default) | 0 | 0 |

**Sheet 5 is a failure of all four.** The owner could not tell whether the mark was a hair, and preferred the two versions that left it alone. It is a hair: its infrared falls to 8 % of clear film. nkscan's removes it but leaves a thin dark line. Our default fills it with visible steps. Our two stronger settings do not touch it: at threshold 0.3 it grows to 13,214 pixels, over the limit of 0.05 % of the picture (11,749), so it counts as holder and is skipped. A stronger setting of ours therefore loses long hairs.

## Figures (scoring half)

| Cleaner | Real dust left, 7,144 spots | Left, spots of 10 px and up | Untouched pixels over Delta E 2 |
|---|---|---|---|
| ours 0.5/2 (app default) | 79.8 % | 48.5 % | 0.00 % |
| ours 0.2/0 (best by the rule) | 35.0 % | 35.7 % | 0.22 % |
| ours 0.3/1 | 33.5 % | 9.6 % | 0.15 % |
| ours 0.2/1 | 4.1 % | 2.5 % | 1.67 % |
| nkscan | 0.9 % | 0.5 % | 25.8 % |

- **Our best setting:** the rule, fixed before tuning, was the least dust left with damage of at most 0.25 %. It gives 0.2/0, but narrowly. 0.3/1 is as good overall and much better on larger spots, so the sheets showed 0.3/1 and 0.2/1.
- **What nkscan changes outside dust:** it smooths. Texture at 1 pixel, which is grain and the finest detail together, keeps 80 % of its energy in flat areas and 86 % in detailed ones; at 4 pixels in detailed areas it keeps 91 %. On the app scans it keeps less: 69 %, 70 % and 77 %. Sharp edges keep their slope (0.998). The picture gets 0.46 L* darker.
- **Does that count as visible damage?** Nothing the owner saw says so: of the four sheets with next to no dust, it was picked on two (6 and 11) and the other two (2 and 4) were called the same. "Same" meant that no dust was visible even in the uncleaned crop, so those two are weak evidence.
- **Holder:** nkscan rewrites 3.5 % of the holder's pixels. Sheet 7 shows a coloured line along the holder edge, where the crop normally cuts.

### Artificial dust

| Infrared density against visible | ours 0.5/2, left | ours 0.2/0, left | nkscan, left | nkscan, over-corrected |
|---|---|---|---|---|
| mixed 0.9 to 1.6 | 67.1 % | 39.1 % | 1.9 % | 1.4 % |
| 0.9 | 86.4 % | 59.8 % | 0.6 % | 0.1 % |
| 1.0 | 82.4 % | 52.8 % | 0.7 % | 0.2 % |
| 1.3 | 63.1 % | 36.2 % | 2.0 % | 1.8 % |
| 1.6 | 43.0 % | 26.1 % | 4.3 % | 4.0 % |

The order is the same at every ratio. Compared pixel by pixel with the known clean picture, the cleaners are close: Delta E on dusty pixels falls from 9.81 to 7.96 (ours 0.5/2), 7.80 (ours 0.2/0) and 8.33 (nkscan). The few large pieces decide that figure, and nkscan over-corrects some of them. The artificial spots are also larger than the real ones (median 20 pixels against 5).

### Time and memory (one frame, 5959 × 3946, 12 threads)

| | Ours | nkscan |
|---|---|---|
| Time | 126 to 130 ms | 110 to 136 ms, plus 33 to 47 ms to turn the planes |
| Extra memory at the peak | 69 to 72 MiB | 92 to 128 MiB |

## Where they refuse or fail

No cleaner refused any of the 14 real scans. The cases below are artificial.

| Case | Ours 0.5/2 | nkscan |
|---|---|---|
| Silver black and white (silver blocks infrared) | ignores the plane, picture untouched | **does not refuse; rewrites 75 % of the scan and 77 % of clean pixels change by over 2** |
| Weak silver | works; 1.9 % of clean pixels over 2 | 52 % of clean pixels over 2 |
| Infrared like Kodachrome | works; 0.4 % over 2 | 66 % of clean pixels over 2 |
| Infrared mostly dark | ignores the plane | rewrites 72 % of the scan |
| Infrared at 10 % of normal | works | refuses |
| Infrared empty | ignores the plane | refuses |

At threshold 0.2 ours ignores the plane on weak silver and Kodachrome-like infrared too.

## What was missing

- Scans with really heavy dust: only artificial dust covers that case.
- A confirmed scratch in the emulsion. The artificial one is a guess: ours ignores it, nkscan makes it worse.
- Real silver black and white film and slides.
- nkscan's fine quality and its film types other than colour negative.
- One person judged 12 small crops, enlarged twice. That is enough to choose, not to measure how big the difference is.

## For the follow-up issue

1. Use nkscan's cleaner on colour film with an infrared plane, before inversion, at the step where ours runs now.
2. Never run it on black and white or Kodachrome. It does not refuse them by itself, so the app has to know the film type. It should also fall back when the cleaner wants to rewrite far more than the 25 to 40 % seen on colour negatives.
3. Fall back to ours when nkscan's refuses.
4. Decide whether finished rolls keep the cleaner they were edited with. That needs a recipe field and an ADR.
5. Separately, ours should tell a long hair from the holder by shape or by touching the edge, not by area alone.
