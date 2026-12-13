---
name: filmcraft-preset-packs
description: Install and use Premiere Pro preset packs (.prfpset, transition packs) in FilmCraft: install from a ZIP, folder, file or address, list and remove packs, apply presets to clips and cuts. Use for "install this transition pack", "use these presets", "add a seamless transition".
---

# Preset packs

1. Find the pack: a path the user gives (ZIP, folder or `.prfpset`), or an https address they name. Never fetch an address the user did not give.
2. `presets.installPack {path}` (or `{url}`); name it with `name` when the folder name is unclear. To update, repeat with `replace: true`. Report how many presets loaded and how many were skipped because FilmCraft lacks an effect they use.
3. `presets.packs` and `presets.list` show what is available. Names look like `Folder ▸ Name`.
4. Apply to the clips at a cut: place the playhead on the cut (or pass `seconds`/`frame`/`timecode`), then `presets.applyAtCut`:
   - one preset for both clips: `{preset}`;
   - seamless packs with an Out and an In preset: `{outPreset, inPreset}`;
   - a pack that works on an adjustment layer: `{preset, adjustment: true}`; presets whose name says their timing ("Start 4 Frames Before Cut") are placed that way by themselves.
5. Check with `render_frame` at the middle of the cut and a few frames before and after. If it looks wrong, `edit.undo`, and say which effects were missing.
6. Remove a pack with `presets.removePack {name}` when the user asks.
