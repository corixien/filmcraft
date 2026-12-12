---
name: filmcraft-color-and-look
description: Match shots and give a sequence a consistent look in FilmCraft with color effects and basic corrections. Use for "color grade", "match these shots", "make it warmer/cinematic".
---

# Color and look

1. `render_frame` at several clips; compare exposure, white balance and contrast between shots before touching anything.
2. `effects.list` and `command_list` filter `color` for what exists; read the parameter ids with `effects.list` before `effects.setParam`.
3. Correct first, style second: exposure and white balance per clip, then one shared look applied the same way to every clip (or to an adjustment layer if available).
4. Apply with `effects.apply {effect}` on the selected clips, set values with `effects.setParam`; for a change over time use `effects.setKeyframe`.
5. `render_frame` again at the same times and compare. If it got worse, `edit.undo`.
6. Describe the look in words ("warmer, lifted shadows"), not parameter values.
