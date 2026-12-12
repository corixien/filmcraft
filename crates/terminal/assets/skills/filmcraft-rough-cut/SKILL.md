---
name: filmcraft-rough-cut
description: Build a first rough cut in FilmCraft from imported footage: import, create a sequence, place clips in story order, trim heads and tails. Use when the user asks for a rough cut, assembly, or "put these clips together".
---

# Rough cut

1. `project_inspect` to see what is imported. Import missing files with `media_import` (absolute paths, optional bin).
2. Create the sequence with `file.newSequence` (use `fromItem` of the main clip so frame size and rate match the footage), or use the open one.
3. Ask for the intended order only if it is not obvious from names, dates or the user's brief; otherwise propose one and go.
4. Place clips one after another with `timeline.place` (`track`, `audioTrack`, `time`); the next `time` is the previous clip's end. Use `command_batch` for the whole assembly.
5. Trim heads and tails with `timeline.trim`, remove dead parts with `edit.rippleDelete`, close gaps with `sequence.closeGap`.
6. `sequence_inspect` to check order, gaps and total length; `render_frame` at the start of each clip to confirm the right shot.
7. Report the total duration and the order, and offer to tighten the pacing (skill `filmcraft-tighten-pacing`).
