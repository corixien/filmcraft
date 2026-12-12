---
name: filmcraft-tighten-pacing
description: Tighten the pacing of the active FilmCraft sequence: cut pauses, dead air, repeated takes and slow starts, keeping audio in sync. Use for "make it tighter", "remove the silence", "jump cuts", "shorter".
---

# Tighten pacing

1. `sequence_inspect` and note each clip's `start`/`end`, `sourceIn`/`sourceOut` and linked audio.
2. Find candidates: use `clip.audioPeak` on suspected quiet stretches, and `render_frame` to check the picture. Ask for the target length if the user gave none.
3. Cut with `timeline.razor` at the exact times (frames, not ticks), select the unwanted piece with `timeline.select`, remove with `edit.rippleDelete` so later clips move up. Linked audio and video go together; check `sequence.linkedSelection`.
4. Hide jump cuts when the speaker stays in frame: a small punch-in with `effects.apply` on alternate clips, or a short `sequence.setTransition`.
5. Re-run `sequence_inspect`; confirm no gaps (`sequence.closeGap`) and nothing out of sync. Report old vs new length.
6. Keep a copy first when the cut is aggressive: duplicate the sequence, then work on the copy.
