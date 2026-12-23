# 0026. A film base set by hand moves the black and white points

- Status: Accepted
- Date: 2026-12-22

## Context

Black and white points are densities above the film base, so they belong to the base they were fitted to: with another base and the same points the picture changes, the more the further apart the two are. ADR 0024 moved them when an import replaced a guessed roll base, but not when the user set the base: "Pick film base", "Use the roll's base" and "Use as the roll's default" left the points where they were, and the picture came out washed or dark until auto levels was run on each frame. Pictures of synthetic negatives differ by 0.27 to 0.66 of full scale (linear) that way, and by about 0.000002 with the points moved.

## Decision

Setting a base by hand moves the black and white points by `log10(new / old)` (a combined black-and-white inversion by the weighted mean, as in ADR 0024), so the picture stays the same. Only auto levels fit them again.

- **The old base is the one the frame is shown on**, not the label on its recipe: its own when it has one, else the roll's. A never-fitted or mislabelled recipe would be moved from the wrong base otherwise.
- **"Use as the roll's default"** moves all frames that follow the roll in one transaction, without marking them edited (`set_roll_film_base_by_hand`). The replacement is remembered as an automatic one is, so held edits, presets and frames analyzed on the old base are moved too, and the Develop view moves the undo and redo steps that follow the roll.
- **"Pick film base" and "Use the roll's base"** move the open frame's points and are one undo step each. The command `recipe_change_base` does the move and saves nothing, so the screen keeps no maths of its own.
- **Reset of one level** on a frame with its own base goes back to the automatic level moved to that base.
- **Copying Levels without Film base** between two frames of one roll, from or onto a frame with its own base, moves the copied points from the source's base to the target's: there both bases belong to the same light. Between two frames that follow the roll they are copied as they are.
- **Levels from another roll, or from a preset** (which carries no roll), are copied as they are. Two rolls may have been captured with different light, and then the points of each are right for its own base: made-up film captured twice with light a factor 2 apart gets the same automatic points, and moving them by the difference of the two bases made the picture about twice as bright. Levels that came from a picked base get the roll's base of now as their label, for the reason in the next point.
- **"Film base" copied without "Levels"** onto a frame with its own base, which then follows the roll, keeps the frame's points and gives it the roll's base of now as its label. Its old base may be one the roll has replaced since the app started, and left as the label it would move the points then and not after a restart.
- **Clearing** the roll's base moves nothing: the frames that followed it are then shown on the base each recipe carries. The next base set by hand moves each from that one (a never-fitted recipe stays), and remembers what it replaced as above.
- **Measuring the base again after a flat field** moves nothing: the flat field changed the pixels, so there is no picture to keep.

## Consequences

- Correcting a wrong roll base no longer changes how the other frames look, so it does not repair them: auto levels is run on each frame.
- A frame whose base was picked before this change keeps its unmoved points, so "Use the roll's base" now keeps its look instead of restoring the old one. Auto levels repairs it.
- The limits of ADR 0024 apply: samples of exactly 0 turn darker than white when the new base is much brighter, and points stop at -10 and 10.
- Replacements are kept in memory only, so a preset saved before a hand change and applied after a restart is applied as it is.
- A preset applied to the open edit, where either has a picked base that the roll had before, and that sets the film base without the levels or the levels without the film base, moves the points with that replacement when the edit is saved, until the app is restarted. The merge knows no frame, so it cannot label the edit with the roll's base of now.
- After the base was cleared, a held edit is moved only if a stored recipe carried the same base.
- A frame with no saved recipe holds a never-fitted default that nothing moves in the Develop view's undo steps. Imports always store a recipe.
