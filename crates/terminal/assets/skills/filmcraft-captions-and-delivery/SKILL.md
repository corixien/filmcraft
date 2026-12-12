---
name: filmcraft-captions-and-delivery
description: Create captions and export a finished FilmCraft sequence for delivery (web, social, archive). Use for "add subtitles", "export", "render for YouTube/Instagram".
---

# Captions and delivery

1. Captions: `command_list` filter `caption` for transcribe, import and style commands. Check the result with `render_frame` on a caption.
2. Before export: `sequence_inspect` (no gaps, no offline media), play through key points with `render_frame`, and save the project (`file.save`).
3. Export with `file.exportMedia` and an absolute `path` in the project folder; `command_list` filter `export` and `export.resolve` show presets, sizes and frame counts. Use `wait: true` and do not start a second export while one runs (`jobs.list`).
4. Typical targets: 16:9 H.264 for web, 9:16 for vertical social (reframe the sequence first), a high-quality master for archive.
5. Read `warnings` and `offlineMedia` in the result and tell the user. Report the output path and file size.
