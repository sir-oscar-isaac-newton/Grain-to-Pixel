# nkscan (LS-50 driver)

Source: https://github.com/activexray/nkscan (crate: https://docs.rs/crate/nkscan/latest). Decision: [ADR 0003](../../decisions/0003-ls-50-via-nkscan.md).

## Desk research (from public docs)
- Open-source, cross-platform driver + CLI for Nikon Coolscan scanners; Rust crate and PyPI package. Version tested: **0.17.0** (MIT OR Apache-2.0).
- Written from Nikon's wire-protocol spec; reads the scanner's advertised capabilities instead of hard-coding models. Its README lists the **Coolscan V (LS-50 ED) as supported and tested on real hardware with SA-21, IA-20/21, MA-20/21, SA-30 and SF-210/200**.
- USB goes through `nusb` (pure Rust, libusb-like). On Windows the device must use the **WinUSB** driver (Zadig); macOS "should just work".
- CLI (0.17): subcommands `list`, `scan`, `dump` (read-only INQUIRY pages), `eject`. `scan` options include `--frames`, `--ir`, `--clean` (IR dust removal), `--lock-ae`, `--samples`, `--dpi`, `--film negative|positive|kodachrome|mono`, `--no-eject`, `--basename`.
- Output: `<basename>_<n>.tiff` and `<basename>_<n>_IR.tiff`, tagged with an ICC profile derived from Nikon Scan 4's (gamma composed into the profile curves). The **pixels themselves are linear** (`src/bin/nkscan/io.rs`: "the samples are linear").
- 0.17.0 made the Rust API `async` (blocking natively via `pollster::block_on`); the CLI did not change.

## Spike results (2026-10-30, Windows 10 x64, the author's LS-50)

Hardware: LS-50 with coolscan-mods firmware and an SA-21 jumpered as SA-30 (whole-roll). Installed with `cargo install nkscan --version 0.17.0 --features cli --locked --root .cache/nkscan` (project-local, git-ignored).

| Check | Result |
|---|---|
| Device on Windows with VueScan's driver (Hamrick Software, `oem53.inf`) | `nkscan list` shows `LS-50 (in use)`; `nkscan dump` fails with **"incompatible driver is installed for this device"**. VueScan was not running. nkscan cannot use VueScan's driver. |
| Device on Windows with WinUSB (Zadig, `oem62.inf`, libwdi) | Listed as **Nikon LS-50 ED**, firmware **2.04**. `dump` reads 17 INQUIRY pages. |
| Holder | Scanner reports **`max_frames: 40`** (the SA-30 roll adapter; the SA-21 strip holder carries 6) and adapter id 49; page 01h names it "36Strip". **The modded adapter is recognised as a roll adapter.** |
| Capabilities | 4000 dpi optical (90 to 4000), 3946-pixel CCD line, 14-bit ADC, RGB plus a 4th component (infrared), autofocus, exposure per channel. |
| Load and roll detection | `scan` loads the film (about 42 s), detects **35 mm (F135, frame length 5959 lines)** and **25 frames** on the test roll. |
| One frame, 4000 dpi, IR | **5959 x 3946 px**, 4.6 min end to end (load, detect, focus, meter, scan). Files: 16-bit RGB TIFF (141 MB, uncompressed) and a separate 16-bit IR TIFF (47 MB). |
| Three consecutive frames (2, 3, 4), 2000 dpi, IR, `--lock-ae` | **Works**: 2979 x 1973 px each, 6.5 min. Each frame refocused (positions 213, 219, 218), the locked exposure was reused identically, and the three images are distinct (grid correlation 0.20 to 0.50 between them, 0.32 to 0.55 against frame 1). nkscan numbers its output files from 1 regardless of the frame numbers asked for. |
| Eject | `nkscan eject`: 12 s. |
| File layout (`gtp-io` `tiff_info`) | RGB: 16 bit x 3, photometric RGB, uncompressed, **no ExtraSamples tag**. IR: 16-bit gray. `gtp-io::read_tiff16` reads both (RGB values 8 to 65535, a few samples clipped at the top; IR 32 to 57563). |
| Driver revert | Device Manager roll back: back to "Nikon LS-50" on `oem53.inf` (Hamrick Software); the libwdi package `oem62.inf` stays in the driver store until removed with `pnputil /delete-driver oem62.inf`. |
| macOS: device (macOS 27.0.1, Apple M1 Pro, 2026-10-31) | **Listed with no driver setup** (`usb:01-1.4`). `dump` matches Windows: firmware 2.04, 17 INQUIRY pages, `max_frames: 40`, adapter 49, page 01h "36Strip", 4000 dpi, 3946-pixel CCD, 14-bit, focus range 0 to 323. The extra probe of the unlisted page E3h is refused by the scanner, which is expected. |
| macOS: one frame, 2000 dpi, IR | **Works**: 2979 x 1973 px, `frame_1.tiff` plus `frame_1_IR.tiff`, 3 min 18 s end to end with ejection (load and detect 41 s, focus 27 s, metering 1 min 55 s, scan and write under 1 s after metering). F135, 25 frames detected, as on Windows. Two runs metered within 0.4 % of each other (red 208151 vs 208274). nkscan **does not create the output folder**: the first run failed with "No such file or directory" until it was made with `mkdir -p`. The scanner ejects after a scan unless `--no-eject` is given. |

## Spike checklist
- [x] Windows 10/11: device listed? **Yes.** Driver: **WinUSB via Zadig is required**; VueScan's driver gives "incompatible driver".
- [x] macOS: device listed? **Yes**, with no driver setup; a 2000 dpi frame with IR scans to the same RGB plus IR TIFF pair (2026-10-31, macOS 27.0.1, Apple M1 Pro).
- [x] Output format and bit depth: 16-bit linear RGB TIFF plus a separate 16-bit IR TIFF per frame.
- [x] Scan time and resolution: 4000 dpi single frame with IR 4.6 min end to end; 2000 dpi about 1.6 min per frame after the first. Multi-sample (`--samples`) not timed.
- [ ] Crate API stable enough, or use CLI: the CLI is stable; the crate API had a breaking change in 0.17 (now async). Decide in H-01.
- [x] Modified whole-roll LS-50: advance to frame N and scan 3+ consecutive frames: **yes** (frames 2 to 4).
- [x] SA-30 holder recognised: **yes** (`max_frames: 40`); `--frames` selects frames.
- [x] Windows driver with VueScan's driver installed: **no**; nkscan needs WinUSB. The firmware flasher needs VueScan's driver, so Windows users switch with Zadig and switch back with Roll Back Driver.

## Result and recommendation
- **Use nkscan for the LS-50.** It recognises the modded roll adapter, advances across consecutive frames, and writes exactly what the library stores (linear 16-bit RGB plus a separate IR plane).
- **Windows needs WinUSB.** The app cannot switch drivers itself; the scanner setup docs must explain Zadig and the roll-back. Users who prefer VueScan's driver can keep importing VueScan or Nikon Scan TIFFs instead.
- **Integration:** start with the pinned CLI (stable interface, progress on stderr); move to the crate when its async API settles. Pin the exact version.
- **For the importer (L/H issues):** nkscan names the IR file `<base>_<n>_IR.tiff` (upper case, `.tiff`); the import pairing rule must accept it, not only `*_ir.tif`.
- **macOS needs nothing installed** beyond nkscan itself: the scanner is used straight away.
- **For H-02 (the nkscan adapter):** create the output folder before calling `scan` (nkscan does not), and pass `--no-eject` when more frames follow.
- **Open:** time `--samples 2/4`; check how much of the top clipping is the rebate.

## The adapter (H-02)

> Replaced by the library adapter of H-27 (last section). This section and the timing notes stay as the record of the command line; the code is in the history at [`4f02b1f`](https://github.com/sir-oscar-isaac-newton/Grain-to-Pixel/blob/4f02b1ff2bc631dee1bc93e353d4cbd608647f27/crates/gtp-ingest/src/nkscan.rs).

`gtp-ingest::NkscanSource` runs the pinned CLI (`nkscan 0.17.0`; any other version is refused as
`ScannerUnavailable`) and reads what it writes. The choices follow the spike:

- **CLI, not the crate:** the crate's API went async in 0.17. The `ScannerSource` port hides the
  difference, so a later move to the crate changes one file. The program is `GTP_NKSCAN` or `nkscan`
  on `PATH`.
- **One process per scan,** `scan <device> --frames 2,3,4 --dpi N --samples N --lock-ae --no-eject
  [--ir] --basename <folder>/frame`, in a folder the adapter makes (nkscan does not) and removes.
  `--lock-ae` keeps one exposure for the whole range; `--no-eject` leaves the film in, so a roll can be
  scanned in parts. `NkscanSource::eject()` runs `nkscan eject`.
- **Frame by frame:** the folder is watched; when `frame_<n>.tiff` (and `frame_<n>_IR.tiff`) are
  whole and have stopped growing, the frame is read, handed to `on_frame` and its files deleted.
  nkscan numbers files from 1 whatever frames were asked for, so file `n` is the `n`-th frame of the
  range. Cancel kills the process; an error on frame k keeps frames 1 to k-1.
- **Errors:** the program missing, another version, no scanner, a scanner "in use" or "incompatible
  driver" (Windows without WinUSB) are `ScannerUnavailable`; any other failure is `ScanFailed` with
  the last lines nkscan said.
- **Not possible:** `ScanParams.autofocus` has no switch in the CLI; nkscan always focuses each
  frame. There is no way to preview the roll before scanning in what the spike found.

**Tested without the scanner** against `examples/fake_nkscan.rs`, which writes TIFFs the way nkscan
names them. **Tested on the scanner on Windows (2026-11-02)**, see the results below; macOS is still to
do. `nkscan list` prints `Nikon LS-50 ED       usb:PCIROOT(0)#PCI(0102)#PCI(0000)#USBROOT(0)-7.2`
(the name, spaces, then an id with no spaces); `parse_list` splits it at the `usb:` token, and the id
is accepted by `scan`.

### Hardware checklist for H-02 (Windows with WinUSB, and macOS)

1. `cargo run --release -p gtp-ingest --example nkscan_roll -- 1 3 2000` prints the scanner, three
   frames with size, colour range and infrared range, and the time. Paste the output into the table
   below. If the scanner is not found or the device id is refused, paste `nkscan list` too.
2. `nkscan list` output with the scanner attached (the lines under "Attached scanners").
3. Thumbnails, for a possible roll preview: `nkscan scan --thumbnail --frames 1,2,3 --basename t/frame
   --no-eject` in an existing folder `t`: are `frame_<n>_thumbnail.tiff` files written, how big, and
   how long before the first one appears?
4. `nkscan eject` after step 1.

| OS | Frames | dpi | Result | Time |
|---|---|---|---|---|
| Windows 10 | 1 to 3 | 2000 | Through `NkscanSource` (example `nkscan_roll`): three frames of 2979 x 1973, colour 0 to 65535, infrared 92 to 65131, handed over after 175 s, 251 s and 327 s (76 s per frame after the first). Progress 0, 33, 67, 100 %. Exit 0. | 5 min 27 s |
| Windows 10, thumbnails | 1 to 3 | 1000 | `nkscan scan --thumbnail`: three frames of 1489 x 986 (9.0 MB each) in 275 s (65 to 70 s per frame after the first). **One** thumbnail, `frame_1_thumbnail.tiff`, 5153 x 96, 16-bit RGB, 3.0 MB, written 59 s after the start, right after the film is loaded and the frames are detected (36 on this roll), before focusing and metering. | 4 min 35 s |
| macOS | | | | |

**Thumbnails and a roll preview.** nkscan writes one framing thumbnail per scan run (not one per
frame), a 5153 x 96 strip, about a minute after the film is loaded and before any frame is metered.
Whether that strip shows the whole roll or only the holder's window was not looked at yet; if it
shows the roll, a preview of the frames costs about a minute and needs no scan. Otherwise a preview
has to be a low-resolution scan (about 65 s a frame at 1000 dpi, so about 40 minutes for 36 frames).

Two things seen in the log: nkscan reports `detected frames frames=36` as soon as the film is
loaded (the frame count of the roll for free), and a frame is refocused every time (positions 212 to
215).

## The roll preview (H-12)

> `NkscanSource` and the `nkscan_roll` example named here were removed with H-27 (last section). This section stays as the record of the command line.

`ScannerSource::preview(device, cancel)` returns the scanner's framing thumbnail of the whole roll
and the number of frames it found, without scanning a frame. `NkscanSource` runs
`scan --thumbnail --frames 1 --dpi 1000 --lock-ae --no-eject` in a folder of its own, reads the frame
count from the log line `detected frames frames=N`, waits for `frame_1_thumbnail.tiff` to stop
growing, and stops the process; the film stays in. It gives up after 180 s (`PREVIEW_TIMEOUT`) and a
cancel stops it at once.

`gtp-app::services::scan_preview` turns the strip into a positive: the pipeline's automatic base and
levels over the whole strip (no crop; the strip is the roll, rebate and all), rendered at full width
and encoded as a JPEG. The strip comes back whole with the pitch of evenly spaced frames (strip
width divided by the frame count; 143 px on the author's roll) and, since H-13, with where each frame
and each column of the strip lies on the film (`RollFraming`), so frames can be moved without asking
the scanner again. The command is
`scan_preview(device_id)`, with `scan_preview_cancel()`; one preview runs at a time.

Run on the author's thumbnail (36 frames, 5149 x 96) the strip is a recognisable positive with a
green cast: it has no colour balance of its own (automatic colour balance is not built yet), which
is enough to see which frames are exposed and how they lie, not to judge colour.

### Hardware checklist for H-12 (Windows and macOS)

1. Run a preview from the app code on the LS-50 with a roll loaded (the scan-preview command, or
   `nkscan scan --thumbnail --frames 1 --dpi 1000 --no-eject --basename t/frame` stopped once
   `t/frame_1_thumbnail.tiff` exists): the frame count and the strip match the roll.
2. **Right after a preview, run a normal scan** (`nkscan_roll 1 3 2000`). nkscan is killed while the
   scanner may be in the middle of focusing; this checks that the next scan still works. Record the
   result below, and whether the scanner needed to be switched off and on.
3. Time from the start to the strip.

| OS | Preview | Scan right after | Time |
|---|---|---|---|
| Windows 10 (2026-11-02) | Through `NkscanSource::preview` (`nkscan_roll preview`): 36 frames, strip 5144 x 96. | **Works**: frame 1 at 1000 dpi (1489 x 986, with infrared) scanned normally right after, 184 s with the film load. Straight after the kill, `nkscan list` showed the scanner as `LS-50 (no answer)` once; the next listing was normal. | 58 s |
| macOS | | | |

Seen once, cause not known: some twenty minutes after a preview that had been stopped by killing
nkscan, the next preview found "load a film strip" (the scanner reported no film) and waited for one
until the timeout; the film had to be put back by hand. A scan started straight after a kill is not
affected (above). If the film is gone after a longer pause, the preview now times out with that
message in its details instead of hanging.

## The roll-scan job (H-03)

`scan_start(roll_id, request)` runs `ScannerSource::scan` as a `Scan` job (`gtp-app::services::scan`).
Each frame the scanner finishes is stored before the next is scanned, by the same code as a TIFF
import (`store_frame`: originals with read-back check and hash, starting recipe with the Starting
look, thumbnail, catalog row), so a cancel or an error on frame k keeps frames 1 to k-1 and leaves
nothing of frame k on disk. A failed scan is counted (`scans_failed`); a cancel is not. The first
scanned frame of a roll sets its film base (L-10). The result is an `ImportResult`, so the UI reads
it as it reads an import's.

The scanner's frame number is kept with the frame (`frame.scan_number`, with `scan_info`: device,
dpi, samples, autofocus, infrared), because `index_in_roll` is the order of storing, not the frame
of the roll: scanning frames 5 to 9 alone gives indexes 1 to 5. `scan_resume_point(roll_id)` is the
highest scanner number plus one (1 for a roll with none); `scan_numbers(roll_id)` lists them all;
frames imported from files have no number. One scan at a time, and no roll preview while a scan runs and no scan while one runs.

Tested end to end with the fixture scanner. It ran on the LS-50 through the job with H-27 (last section).

## Frame positions (R-06)

Can the grid of the contact sheet (H-13) reach the scanner, so that a frame the detection got wrong is scanned where the user put it? Yes, through the library: a moved frame scans, at most 0.45 mm early. Part 1 below is from reading the nkscan 0.17.0 source (the crate archive, 2026-11-03). Part 2 is the probe that measured what part 1 predicts, and its result.

### What the source says

- **The command line cannot place a frame.** `nkscan scan --frames 2,3` indexes into the rectangles that `framing::discover_with` found (`discovery.frames`) and hands each to `frame::scan_frame_with`. No flag changes a rectangle, and the scan is of exactly that rectangle: there is no margin to crop from either.
- **The library can.** `scan::frame::scan_frame(session, &Recipe, frame: Rect, Options, &mut Samples)` takes any `Rect { top, left, bottom, right }` and returns the pass "over the rectangle that was asked for". `top` and `bottom` run along the film (stage addresses at the unit's optical resolution, 4000 per inch here), `left` and `right` across it. `Options` can reuse an exposure, as `--lock-ae` does. Cancel is a callback that returns `Break`, so a scan stops without killing a process, and the planes arrive as `Samples` in memory, with no temporary TIFF.
- **How the LS-50 on the SA-30 finds its frames.** The line `frame length format=F135 length=5959` in the log of the spike is the message of the perforation mechanism (`Framing::Perforation`): a thumbnail pass, a read of the perforations, and a frame table written back to the unit (`BoundaryType2`). The probe prints the mechanism to confirm it.
- **What that means for a moved frame.** A unit that positions the film by its frame table reads a rectangle that is not in the table "as an offset into the frame that holds its top, and sends black data past the end of that frame" (the comment of `framing::register`). `scan_frame` calls `register` itself: it adds an entry made from the perforation record at or before the rectangle's top, scans, and puts the measured table back. It fails with "no perforation reading of the last pass is at or before {top}" when there is no such record. So a moved frame is supported, but needs a perforation record at or before it: a small move inside the roll should work, and a move before the first perforation record (frame 1 towards the start) may not. **To be measured.**
- **Thumbnail columns and scanner addresses.** `Discovery` carries the thumbnail (the pass the command line saves with `--thumbnail`), `line_pitch` (the addresses between two thumbnail lines: the optical resolution over the thumbnail's, rounded down; `None` when the columns are not evenly spaced) and `column_addresses` (the feed address of each column, never decreasing). With perforation framing the thumbnail is resampled to the columns it keeps, `line_pitch` is `None` and the columns are not evenly spaced.

### What this changes in what was built

- **The pitch of the roll preview (H-12) is an approximation.** The strip width divided by the frame count assumes even columns. The width of the strip of one roll was 5153, 5149 and 5144 pixels on three runs, which is the resampling at work. H-13 should map a strip pixel to an address through `column_addresses`, not through the pitch.
- **The grid cannot be turned into positions by the command line.** Moving a frame needs the library (or a change to the command line).

### The options for H-13

| | What it takes | What it gives |
|---|---|---|
| **A. The adapter uses the nkscan crate** | The async API (through `pollster`) in `gtp-ingest`, pinned to the exact version, in one module; what `scan.rs` of the command line does around the call (wait for film, stage, exposure locking, infrared) is written again; the licence notices are regenerated. | Any rectangle; the column addresses for an exact strip-to-address mapping; cancel without killing the process; no temporary files; no preview hack (the preview is `discover` and then a stop). |
| **B. A flag in the command line** (upstream or a fork) | A `--rect` or offset flag; a fork to keep, or a wait for upstream. | Any rectangle, with the adapter as it is; but still a process per scan, a kill to cancel, and no column addresses. |
| **C. Keep the command line as it is** | Nothing. | The grid only selects frames. A frame cut at the wrong place stays cut at the wrong place. |

**Decision (2026-12-26): A**, recorded in [ADR 0032](../../decisions/0032-nkscan-as-a-library.md), after the probe showed that a moved frame scans (result below). It is the larger change, but it also replaces two workarounds (killing the process to cancel and to stop a preview) and gives the exact mapping that H-13 needs.

### Newer nkscan releases (read 2026-12-25)

The reading above is of 0.17.0, the version the app ran until H-27. What changed up to 0.22.0 that matters here, from its changelog and source; none of it has been run on the scanner:

- **Moving a frame is unchanged for the LS-50 on the SA-30.** `framing::register` gained a path for units with the other kind of frame table; the perforation path, and the rule that a record must exist at or before the frame's top, are the same.
- **Autofocus aimed at the left edge** of the frame on the LS-50 until 0.21.0, which aims at the middle. Scans made through the app before H-27 (0.17.0) are affected. The same release keeps the left edge of a crop across the film.
- **The frames of a film are kept until eject** (0.19.0), by the command line in a cache file and by the library through `Discovery::to_bytes` and `scan::cache::resume`. Two runs put a frame 0.01 px apart on an LS-50, where they used to be up to 4 px apart.
- **The LS-50 can multi-sample** (0.18.0), and `--focus hold` or a lens position is possible (0.22.0).
- **The library needs a newer Rust than the workspace's 1.99.0:** 0.21 was built with 1.100 and 0.22.0 with 1.101 (`Vec::from_fn`). 0.20.0 is the last that builds with 1.99. The probe uses 0.22.0 with a `rust-toolchain.toml` of its own (1.101.0), which leaves the workspace alone. The command line comes as a ready-made program for Windows and macOS, so this only weighs on option A.

### The probe

`tools/spikes/nkscan-probe` (outside the workspace, see its README) prints the framing mechanism, the frame table and the column addresses, scans frames as found and moved, and measures how far the picture moved. One run of `all` does everything below, reuses the first scan's exposure, and goes on when a moved scan is refused. `precision` makes small moves and prints next to each the move that the perforation readings predict.

Hardware checklist for R-06 (Windows with WinUSB; a roll loaded that can be spared):

- [ ] `cargo run --release -- all` ran to "done"; the output is in `probe-out/report.txt`
- [ ] The film sat normally in the scanner afterwards, and nothing sounded wrong
- [ ] The driver was rolled back and VueScan sees the scanner again

| Scan | Expected | Result |
|---|---|---|
| Middle frame, +400 addresses (towards the end of the film) | the picture moves by 400 | moved by 340 |
| Middle frame, -400 | the picture moves by -400 | moved by -444 |
| Middle frame, half a frame (+2979) | the picture moves by the same; no black lines at the end | moved by 2908; no black lines |
| Middle frame, as found again | 0: the measured table was put back | 0 |
| Frame 1, -400 | may be refused: "no perforation reading of the last pass is at or before" | not tried: the probe stopped it, because frame 1 starts at 322 and -400 is before address 0 |
| Frame 1, -300 (`precision`, top 336 to 36) | the same | refused by nkscan with that message; the first reading is at 42 |

### Result (2026-12-26, Windows 10, WinUSB, nkscan 0.22.0, a strip of 6 frames in the SA-21 jumpered as SA-30)

**A frame can be scanned at a position of our choosing.** The mechanism is `Perforation`, as expected. Every moved scan that reached the scanner came back complete, without black lines and with the focus as before (213 to 219), and a scan of the frame as found afterwards was in its old place.

**The picture lands a little early, never late.** All nine moves, in addresses (4000 per inch, 157 per mm):

| Asked | Measured | Off | Predicted from the readings |
|---|---|---|---|
| +2979 | +2908 | -71 | |
| +400 | +340 | -60 | |
| -400 | -444 | -44 | |
| +200 | +132 | -68 | +112 |
| +100 | +88 | -12 | +70 |
| +50 | +48 | -2 | +28 |
| -50 | -80 | -30 | -84 |
| -100 | -116 | -16 | -126 |
| -200 | -268 | -68 | -224 |

- The error is 2 to 71 addresses, at most 0.45 mm. The scans are at 1000 dpi, so one measured line is 4 addresses.
- **Part of the cause is nkscan's rounding:** `record_at` takes the last perforation reading at or before the top. The readings are mostly 42 addresses apart (up to 126, and some run backwards by up to 56), so the frame starts at or before the place asked for.
- **It is not the whole cause.** The last column is the move if only that rounding counted. It is within 20 addresses for five of the six moves and 44 off for the sixth, so the exact error cannot be worked out beforehand.
- **What H-13 can do:** ask for a top about 35 addresses later, which would put these nine moves within about 36 addresses (0.23 mm) on either side. The frame rectangle is 5959 addresses long and a 36 mm picture 5669, so about 145 (0.9 mm) are spare on each side. This correction has not been tried on the scanner.
- **The start of the film is a limit.** Nothing can start before the first reading (address 42, 0.27 mm into the range). nkscan refuses it with a clear error and the scanner is not touched.
- **Finding the frames again moves them a little:** two discoveries of the same strip put a frame up to 28 addresses (0.18 mm) apart. A stored grid should therefore be used with the discovery it was made on, or allow for that.
- **Thumbnail to address:** 862 and 863 columns for 6 frames, 143 or 144 columns a frame, steps of 0 to 126 addresses. `column_addresses` is needed; an even pitch is not exact.

Not tested: positions far into a long roll, a moved frame at 4000 dpi or with infrared, and macOS.

## The library adapter (H-27)

`gtp-ingest::CoolscanSource` drives the scanner with the `nkscan` crate 0.22.0 ([ADR 0032](../../decisions/0032-nkscan-as-a-library.md)). How it behaves is in the [specification](../specification.md) (section 6, "Scanner abstraction"); this is what was found while building it.

- **Exposure is unchanged from 0.17.0.** Both versions assume a colour negative unless told otherwise and meter it by the same rules. The film base density comes off the thumbnail in both.
- **The picture is written as the command line wrote it:** red, green and blue by channel name, not by position, the empty columns at the end of a pass cut off, nothing rotated.
- **A change of film is reported once,** to the next command of any program. The measured frames are therefore kept only when a job has checked that they still fit.
- **The library's own time limits are long** (a scan pass 30 minutes, a stage move 3 minutes), so the adapter has its own: 60 seconds of silence during a picture, 240 seconds otherwise. On Windows the library says that a time limit cannot always be enforced.
- **Multisampling works on the LS-50 without new firmware,** according to the library (its notes name firmware 1.02 and 2.04). The unit does not announce it, and reads infrared again on every reading. Firmware 2.05 of coolscan-mods only makes the scanner announce it, for other programs. Its users report a stall in Nikon Scan with multisampling and ICE together ([issue 20](https://github.com/kosma/coolscan-mods/issues/20)).

### Hardware checklist for H-27

Windows, with the WinUSB driver, the film loaded, and the app and other scanning programs closed. `$scan` stands for `cargo run --release -p gtp-ingest --example coolscan_roll --`.

- [ ] `$scan list` shows the LS-50
- [ ] `$scan preview` gives the right number of frames
- [ ] `$scan compare 2 2000`, with `GTP_NKSCAN` naming the 0.17.0 program: same way round, the sizes and the means of the two scans agree (run on 2026-12-26; the `compare` command was then removed with the old code)
- [ ] `$scan scan 1 3 2000`: three frames with infrared, all with the exposure of the first
- [ ] `$scan scan 2 2 --cancel-after 150`: the scan stops, and the short new scan after it works without switching the scanner off
- [ ] `$scan scan 3 3 --top 3=<address>`, about 300 more than the top the preview prints for frame 3: the frame scans at 4000 dpi with infrared, and the picture is where it was asked for (compare with frame 3 as found; `--out <folder>` writes both)
- [ ] `$scan samples 2`: 2x has less noise than 1x in every channel, and the infrared is as good
- [ ] In the app: a roll preview and a scan of two frames; the pictures look as before
- [ ] In the app: a scan with the film taken out, and one with the cable unplugged half-way, each give a clear message, and the app stays usable
- [ ] The film sat normally afterwards, and nothing sounded wrong

On the Mac (no driver needed):

- [ ] In the app: a roll preview and a scan of two frames with infrared

Results of 2026-12-26 on Windows with a strip of 6 frames, run for the owner with the checklist tool. The owner found that the scanner sounded normal and that the film sat properly. The owner then checked the app on Windows (a preview and a scan of two frames, a scan without film, the cable unplugged in the middle of a scan) and found it fine. On the Mac, the same day, the owner previewed the roll and scanned with infrared in the app and found it fine. A 2x scan in the app then looked stuck to the owner: there was noise and no visible movement. The checklist tool then scanned frame 2 on the same Mac at 4000 dpi with infrared at 2x: 5959 x 3946, 247 s, all 6 frames found (the PC took 228 s). So 2x works over the Mac's USB. The app showed no progress during a frame, which is the likely reason it looked stuck, and it now does. The owner then repeated the 2x scan in the app on the Mac, and it passed. The owner saw the progress bar move on the scanner on 2026-12-27, on Windows.

| What | Result |
|---|---|
| Preview | 6 frames after 16 s; the strip shows six whole pictures |
| Old program (0.17.0) against the library, frame 2 at 2000 dpi | 2979 x 1973 in both, same way round, within one line of each other; new / old means: red 0.993, green 0.999, blue 1.023, infrared 1.006; 112 s and 113 s |
| Frames 1 to 3 at 2000 dpi with infrared | 264 s, about 76 s for each further frame |
| Cancel in the middle of a pass | back within a second; the scan started right after it worked |
| Time for a frame at 4000 dpi with infrared, frames already measured | 1x about 136 s, 2x 228 s |
| Where the moved frame landed | asked 342 addresses past the frame as found, landed about 316 past it: 26 early (0.17 mm) with the correction of 35 |

**2x multisampling runs, but on this film it gains little in the colours.** Frame 2 was scanned twice at 1x and twice at 2x. The noise is the median difference between neighbours, 1x to 2x:

| | Run 1 | Run 2 |
|---|---|---|
| Red | 421 to 416 | 428 to 414 |
| Green | 448 to 452 | 436 to 450 |
| Blue | 756 to 740 | 832 to 730 |
| Infrared | 516 to 454 | 544 to 448 |

- Infrared falls by 12 to 18 % and blue by 2 to 12 %. Red falls by 1 to 3 %, and green rises by 1 to 3 %. So the check "less noise in every channel" is not met.
- Most of the fine detail in the colours is the same in the 1x and the 2x scan (correlation 0.74 to 0.82), so it is the film's grain and not the scanner's noise, and reading a line twice cannot lower it.
- How much the scanner's own noise falls was not measured cleanly: scans from two sessions lie a fraction of a pixel apart, which hides it.
- One film and one frame. A dense, overexposed negative, where little light gets through, may gain more.
- The moved frame is compared with frame 3 of another session, and the scanner finds frames up to about 40 addresses apart from one session to the next, so its error is approximate.

### Hardware checklist for H-28

The app, with the film loaded and other scanning programs closed (Windows with the WinUSB driver).

- [ ] Scan a frame of a strip, then press **Eject film**
- [ ] The film comes out fully, and "The film is out." appears only then
- [ ] Press **Eject film** again with no film in the scanner: no error
- [ ] Load another strip and preview it: the new frames are shown
- [ ] Scan a frame of it: the progress bar moves during the frame (from H-27)

## Moving frames (H-13)

How the adapter does it, on top of what R-06 measured. None of it has been run on the scanner yet.

- **The preview gives the geometry:** the top and length of each frame and the address of each column
  of the strip (`column_addresses`, cut to the strip's width). It sends the scanner nothing extra.
  There is none when the library gives fewer addresses than the strip has columns, or when the
  measurement could not be kept, because the scan would then measure anew.
- **Positions belong to one measurement.** Each measurement gets a number, which stays while the kept
  frames resume. A scan with positions from another number is refused before the first frame: after an
  eject, another film, a job that dropped the kept frames, and also on a second start.
- **The start of the film.** The screen lets no frame start before the readings of the preview. The
  scan reads the perforations again and may get slightly other values, so a frame asked for up to 64
  addresses before the first reading starts at that reading. Further before is refused. The correction of 35 addresses and the limit at the end apply as before.
- **Not stored with the roll.** The scan keeps where each frame was found, asked for and scanned in
  `scan_info`.

### Hardware checklist for H-13

In the app, with a strip loaded and other scanning programs closed (Windows with the WinUSB driver).

- [ ] Preview, move one frame, scan it: the picture is where it was put
- [ ] Preview, move all frames (frame 1 towards the start as far as it goes), scan two: both are
      where they were put
- [ ] Preview, change the spacing, scan the first and the last frame: both are where they were put
- [ ] Scan a list with gaps (for example 1, 3-4, 6): those frames arrive, under those numbers
- [ ] Preview, move a frame, press **Eject film**: the preview and the move are gone at once. Load a
      strip and preview it: all frames are where the scanner found them

The film cannot be taken out without an eject, so the refusal of positions from another measurement
is not on the list; the tests with the simulated scanner cover it. In the app a refused scan drops the
moves, so a second start scans the chosen frames where the scanner finds them.

Results of 2026-12-27 on Windows: the owner went through these five steps in the app and all passed.
The progress bar moved during the scans.
