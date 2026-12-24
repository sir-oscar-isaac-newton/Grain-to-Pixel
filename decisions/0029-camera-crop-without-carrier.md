# 0029. A camera capture's rebate crop with the unlit carrier in it gives way to the window of the frame's size

- Status: Accepted
- Date: 2026-12-24

## Context

Frame detection first searches by rebate, and only when that is not confident (below 0.5) does it place a window of the frame's size on the film. Since P-35 the flat field leaves the film carrier black ([ADR 0021](0021-flat-field-ignores-the-carrier.md)). On frames 01 and 02 of the sample roll the search by rebate then finds no left or right edge and returns the full width, with the carrier in it, at a confidence of 0.687 and 0.600. The carrier counts as picture inside the rectangle, so the search by frame size never runs, and the carrier shows as white strips in the inverted picture (P-41, "Why the limits moved" in [benchmark.md](../docs/research/benchmark.md)).

## Decision

On camera captures (`FrameKind::RgbTriplet`), when a frame hint is given, a confident rebate result whose rectangle still has carrier along its sides does not count as found. The test is the one the automatic levels use, `gtp_negative::unlit_edges` on the cut-out rectangle with the whole picture around it ([ADR 0025](0025-levels-on-film-only.md)). Then the window of the frame's size is taken **if its confidence is at least 0.5**, even when that is below the rebate's (0.621 and 0.588 on the two frames). Two windows are not taken: one that holds carrier itself by the same test, and one that covers less than half the area of the rebate's rectangle. In every other case the rebate result stays as it was.

The first guard is there because the two searches do not agree on what carrier is: the window search counts only a profile value of 0.02 or less as black, the carrier test anything up to about a fifth of the light. Carrier with stray light on it, between the two, would be picture to the window, which then sits in the wrong place and cuts the picture on one side. The second is there because any window that lies on picture is confident, whatever its size, so a wrong frame size on the roll would cut a crop that ignored it until now.

`gtp_negative::detect_camera_frame` does this; `detect_frame_with` is unchanged and is what scans use. The window search runs only where carrier was found.

**Camera captures only.** A scan has dark holder strips down both sides, which pass for carrier. As a trial the rule was also run on the reference scans with a frame hint (the 645 format's aspect, as they have no frame size of their own): the crop gap of all 12 went from 2.0 to 3.5 % to 8.1 to 8.9 %. Without the rule their crops are the better ones.

**Alternatives considered:**

- **The same rule for scans.** Rejected on the numbers above.
- **Taking the window only when it is more confident than the rebate.** It leaves both frames as they are: 0.621 against 0.687, and 0.588 against 0.600.
- **Cutting the carrier off the rebate's rectangle.** Rejected without a trial: the mask is made for the levels, in cells with a margin, and it is no frame of a known size.
- **Counting carrier black against the confidence of the search by rebate.** Rejected without a trial: it would move scans as well, and darkness alone does not tell carrier from a dense sky.

## Consequences

- On the sample roll the crop gap of frames 01 and 02 goes from 8.2 to 0.8 % and from 9.4 to 1.2 % (Frontier look). The other 13 frames and all scans give the same report lines ([benchmark.md](../docs/research/benchmark.md), "After P-43").
- A frame placed by the window measures no frame size, so it does not add to the roll's.
- **Known limits:**
  - Frames already imported keep their crop until they are detected again.
  - Carrier with none on the opposite side, in the crop or in the whole picture, stays: the carrier test asks for both.
  - Without a flat field the search by rebate was not confident on these two frames, so nothing changes there.
  - Without a hint (35 mm without a frame size) nothing changes.
  - Where the window is not taken the rebate's crop stays, carrier and all. That includes a carrier with stray light on it, brighter than 0.02 of the film base.
  - A wrong frame size that is more than half the rebate's rectangle is still used.
  - With the format's aspect only, the window does not keep a top and bottom edge that the rebate did measure, so on a frame of another shape some rebate can come into the crop.
  - A picture that is dark along two opposite sides of the crop, with no lit film beyond them, would be taken for carrier, and the window would replace a right crop. In a made-up picture of this kind that cost 12.5 % of the width.
  - Measured on one roll: in the benchmark, and with a real import of the two frames by the app's import code.
