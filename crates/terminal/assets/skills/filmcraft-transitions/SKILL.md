---
name: filmcraft-transitions
description: Add and adjust transitions between clips in FilmCraft (dissolves, dips, audio crossfades) so cuts feel smooth. Use for "add transitions", "make the cuts smoother", "crossfade".
---

# Transitions

1. `sequence_inspect` lists edits and any transitions already there. A transition needs handle (extra source media) on both sides of the cut; check `sourceIn`/`sourceOut` against the media length.
2. `command_list` filter `transition` shows `sequence.applyVideoTransition`, `sequence.applyAudioTransition`, `sequence.setTransition` and `sequence.removeTransition` with their parameters.
3. Default choice: a short cross dissolve (about 0.5 s) between scenes, nothing on cuts inside one scene, a dip to black at the end. Do not put a transition on every cut.
4. Select the edit with `timeline.select` (or `trim.selectEditPoint`), apply, then check with `render_frame` at the middle of the transition.
5. Audio: apply a short audio crossfade at the same edits so dialogue does not pop.
6. Premiere transition packs are not supported yet; use the built-in ones.
