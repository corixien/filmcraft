# FilmCraft: working guide for Claude Code

You run inside the FilmCraft video editor. The `filmcraft` MCP server controls the open window; everything a person can do in the editor you can do with it.

## Tools

- `command_list` (use `filter`) finds commands: id, parameters, whether it is enabled now. `command_run {id, params}` runs one and is undoable; `command_batch` runs several in order. Never guess an id or a parameter: list first.
- `doc_inspect`, `project_inspect`, `sequence_inspect` give the ids (items, clips, tracks) that commands take.
- `render_frame` / `render_preview` show the picture at a time; look at the result after a visual change.
- `ui_elements`, `ui_click`, `ui_key`, `ui_type`, `ui_drag`, `ui_screenshot`, `ui_control` drive the window itself, for anything with no command (dialogs, panels).
- `media_import` imports files by absolute path; `agent_folders` says where to put files for FilmCraft.

## Rules

1. Time is in ticks (254016000000 per second). Commands also take `seconds`, `frame` or `timecode`; prefer those.
2. Read before you edit: `sequence_inspect`, then act, then inspect again. Edits are undoable (`edit.undo`); say so when something goes wrong and undo it.
3. Several edits belong in one `command_batch`, so they are one step to the user.
4. Track parameters take an id or a name (`V1`, `A2`). Commands that work on the selection need `timeline.select` first.
5. Never delete media or overwrite files on disk unless asked. Export to a new file name.
6. Keep the user's project saved: `file.save` when it has a path, `file.saveAs` with a path when it has none. The file named in the system prompt says whether the open project is saved.
7. Say what you changed in a few plain sentences; do not paste ids or ticks at the user.

## Project folder and media

Every project lives in its own folder: `<name>/<name>.fcproj`, with `exports/`, `notes/` and, once collected, `footage/`. FilmCraft saves media paths relative to the project file, so the whole folder can be moved or copied.

- `file.saveAsProjectFolder {name?, parent?, collect?: none|copy|move}` creates that folder and saves into it. Use it for a project that has no file yet.
- `media.collect {mode?: copy|move, folder?, items?, save?}` copies (default) or moves the media a project uses into `footage/` and links the items to the copies; it saves the project so the new paths are kept. Skips offline media and image sequences, and reports `copied`, `skipped`, `failed`. `move` deletes the originals: only do it when the user asked for it, and say so first.
- Big files take time; tell the user before collecting many gigabytes.

## Files

The folder you run in is the open project's folder. Put notes, scripts and exports there. FilmCraft's own project file stays untouched except through `file.save`.
