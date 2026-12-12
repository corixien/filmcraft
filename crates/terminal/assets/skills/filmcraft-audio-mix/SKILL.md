---
name: filmcraft-audio-mix
description: Balance and clean the audio of a FilmCraft sequence: dialogue level, music ducking, fades, loudness. Use for "fix the sound", "music too loud", "mix", "normalize".
---

# Audio mix

1. `sequence_inspect` for audio tracks and each clip's `gainDb`. Use `command_list` with filter `audio` for what is available.
2. Measure before changing: `clip.audioPeak` on dialogue and music clips.
3. Dialogue first: bring spoken clips to a consistent level with `clip.audioGain`; target roughly -16 to -12 dB peaks for speech, leaving headroom.
4. Music under speech: lower music clips with `clip.audioGain`, or keyframe volume with `effects.setKeyframe` so it dips only while someone speaks.
5. Fades: `sequence.applyAudioTransition` at the start and end of music and at cuts that click.
6. Check again with `clip.audioPeak`; nothing may clip. Report the changes as "dialogue about X dB, music about Y dB lower".
