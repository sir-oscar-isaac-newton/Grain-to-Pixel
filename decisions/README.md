# decisions

Architecture Decision Records (ADRs), numbered, immutable once accepted (supersede instead of editing).

| # | Title | Status |
|---|---|---|
| [0001](0001-monorepo.md) | Single monorepo | Accepted |
| [0002](0002-tech-stack.md) | Tauri + Rust core + TypeScript UI | Accepted |
| [0003](0003-ls-50-via-nkscan.md) | Drive the LS-50 with nkscan | Accepted |
| [0004](0004-guided-rgb-capture.md) | Guided RGB capture: Scanlight serial control and two camera backends | Accepted for macOS; Windows capture open, not required for v0.1.0 |
| [0005](0005-application-layer.md) | Application layer crate (`gtp-app`) | Accepted |
| [0006](0006-e2e-debugging-port.md) | The e2e test reaches WebView2 through a debugging port set in the window config | Accepted |
| [0007](0007-nef-decoder.md) | Decoder for the D600's NEF files (rawler, LGPL-2.1) | Accepted |
| [0008](0008-film-log-look.md) | The Film log look: a log start for editing | Accepted |
| [0009](0009-frontier-look.md) | The Frontier-style look, fitted to Trichroma Lab | Accepted |
| [0010](0010-flat-field.md) | A flat field per roll, applied when a camera frame is read | Accepted |
| [0011](0011-colour-balance.md) | One colour balance per roll of scanner frames, the median of their mid-tone estimates | Superseded by 0035 |
| [0012](0012-colour-mixer.md) | The colour mixer works in Oklch, with eight smoothly weighted hue bands | Accepted; cube root superseded by 0022, red and orange bands amended by 0030 |
| [0013](0013-noise-reduction.md) | Noise reduction is a guided filter in Oklab, between the inversion and the colour stage | Accepted; luminance method superseded by 0020, colour amount amended by 0030 |
| [0014](0014-detail-view.md) | The detail view renders the whole picture at full size and cuts regions from one cached copy | Accepted |
| [0015](0015-one-colour-conversion.md) | The screen converts as the sRGB export does: each Rec.2020 channel is clipped before the matrix | Accepted |
| [0016](0016-kept-noise-picture.md) | The detail view keeps the picture after noise reduction, so an edit to a later stage skips the decode and the first five stages | Accepted |
| [0017](0017-black-and-white-conversion.md) | A black-and-white frame is inverted from one combined density with inverse-variance channel weights, and skips the colour stages | Accepted |
| [0018](0018-greyscale-export.md) | An untoned black-and-white frame is exported as a one-channel grey file with an sRGB-curve grey profile | Accepted |
| [0019](0019-highlights-above-white.md) | Colours above white keep their hue and roll off to white by one rule shared by the screen and every export | Accepted |
| [0020](0020-wavelet-noise-reduction.md) | Wavelet shrinkage replaces the guided filter for the luminance of the noise reduction; the colour stays guided | Accepted |
| [0021](0021-flat-field-ignores-the-carrier.md) | The flat field leaves the film carrier out of its cell means and fills covered cells from open ones; a rebuild action applies it to old flat fields | Accepted |
| [0022](0022-own-cube-root.md) | The Oklab conversion uses our own cube root, the same on every platform | Accepted |
| [0023](0023-tone-near-black.md) | The tone stage fades a pixel linearly to the mapped grey below a luma of 1e-4, so there is no jump near black | Accepted |
| [0024](0024-film-base-and-negative-points.md) | Black and white points go from -10 to 10, and the film base is read from the border of the film area; a wrong base cannot move the crop, and a better base for a roll moves its points with it | Accepted; hand-set bases moving no points superseded by 0026 |
| [0025](0025-levels-on-film-only.md) | Camera captures leave the unlit carrier (straight dark bands on opposite sides) out of the automatic levels and balance; scanner frames are measured as before | Accepted; amended by 0028 and 0034 |
| [0026](0026-hand-set-bases-move-the-points.md) | A film base set by hand moves the black and white points, so the picture stays the same; only auto levels fit them again | Accepted |
| [0027](0027-compared-frames-guard.md) | The quality guard for LS-50 scans with the Frontier look asks for 8 of 12 compared frames instead of 9 | Superseded by 0034 |
| [0028](0028-clear-light-on-scans.md) | Scans leave clear scanner light along the sides of the crop out of the automatic levels and balance when the film base can be relied on; holder strips still count | Accepted; amended by 0034 |
| [0029](0029-camera-crop-without-carrier.md) | A confident rebate crop of a camera capture with the unlit carrier in it gives way to the window of the frame's size; scans are detected as before | Accepted |
| [0030](0030-tuned-editing-constants.md) | Editing tools tuned on real scans: strong split toning hues are limited, red and orange of the mixer move lower, and the colour noise amount blends in one fixed filter | Accepted |
| [0031](0031-daylight-correction.md) | A daylight correction for tungsten film shifts the red and blue densities before the inversion, fading out at the film base; automatic levels set it to 0 | Accepted |
| [0032](0032-nkscan-as-a-library.md) | The scanner is driven by the nkscan library inside the app instead of its command line, so that a frame can be scanned where the user puts it; its dust cleaner was not used (changed by 0036) | Accepted |
| [0033](0033-no-points-rule-from-nikon-scan.md) | No rule for the automatic points comes close enough to Nikon Scan to be built; leaving the holder strips out of the levels of scans is recommended as an issue of its own | Accepted |
| [0034](0034-holder-strips-out-of-scan-levels.md) | A scan's automatic levels and balance leave out the film holder's strips, and its white points get a margin of 0.10 in density | Accepted; guards set again by 0035 |
| [0035](0035-no-roll-balance.md) | Scans get no automatic colour balance; a balance stored on a roll is ignored | Accepted |
| [0036](0036-nkscan-dust-cleaner.md) | Colour negative scans are cleaned by nkscan's dust cleaner, at full size; the app's own fill runs for black-and-white film, small scans and where nkscan refuses, and stays a choice | Accepted |

New ADR: copy [0000-template.md](0000-template.md), take the next number, add a row above.
