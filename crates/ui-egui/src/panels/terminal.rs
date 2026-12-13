//! The Terminal panel: Claude Code (or a shell) running inside FilmCraft, connected to the open window.
//!
//! Opening the panel lets agents in (the agent link, saved in Settings ▸ AI Integrations so that
//! `filmcraft-cli mcp` finds the window), then starts `claude` in the project's folder with an MCP
//! configuration that holds FilmCraft's server, so Claude Code controls this very session without any
//! linking by hand. A small file keeps Claude Code told which project is open and whether it is saved.
//!
//! While the screen has the keyboard focus, the app's input hook ([`State::capture_keys`]) takes the
//! keyboard events out of the frame before the editor sees them, so typing never fires a shortcut;
//! the panel sends them to the program. The session itself is `filmcraft_terminal`.

use crate::FilmcraftApp;

/// Per-app terminal state (the running session, the last start error and the captured keys).
#[derive(Default)]
pub struct State {
    #[cfg(not(target_arch = "wasm32"))]
    live: Option<native::Live>,
    error: Option<String>,
    /// Keyboard events taken out of the frames while the screen has focus, for the panel to send.
    #[cfg(not(target_arch = "wasm32"))]
    captured: Vec<egui::Event>,
    /// The frame the screen last had the keyboard focus in.
    #[cfg(not(target_arch = "wasm32"))]
    focus_frame: Option<u64>,
}

impl State {
    /// Called by the app's input hook before the frame's input is used: while the terminal screen has the
    /// keyboard focus, its keyboard events (keys, text, copy, cut, paste) are moved to the panel, so no
    /// editor shortcut and no focus movement sees them.
    pub(crate) fn capture_keys(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(frame) = self.focus_frame else { return };
            // The panel was not drawn for a while (another tab, closed): the keys are the editor's again.
            if ctx.cumulative_frame_nr().saturating_sub(frame) > 2 {
                self.focus_frame = None;
                return;
            }
            let is_key = |e: &egui::Event| {
                matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) | egui::Event::Ime(_))
            };
            if raw.events.iter().any(is_key) {
                let (keys, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut raw.events).into_iter().partition(is_key);
                raw.events = rest;
                // Sent right here, not when the panel is next drawn: a key costs no frame of waiting.
                match self.live.as_mut() {
                    Some(live) => native::send_keys(ctx, live, &keys),
                    None => self.captured.extend(keys),
                }
                ctx.request_repaint();
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (ctx, raw);
    }
}

/// Settings ▸ AI Integrations: the switches for the MCP servers Claude Code gets in the Terminal.
#[cfg(not(target_arch = "wasm32"))]
pub fn mcp_settings(app: &FilmcraftApp, ui: &mut egui::Ui) {
    native::mcp_settings(app, ui);
}

/// Draws the Terminal panel.
pub fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: egui::Rect) {
    #[cfg(not(target_arch = "wasm32"))]
    native::show(app, ui, rect);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (app, rect);
        ui.label(tl!("The Terminal is available in the desktop app only."));
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::path::PathBuf;
    use std::sync::Arc;

    use egui::{Align2, Color32, FontId, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, vec2};
    use filmcraft_terminal::{Session, Snapshot, Theme, claude, setup};
    use serde_json::json;

    use crate::FilmcraftApp;

    pub(super) struct Live {
        session: Session,
        /// The folder Claude Code was started in.
        project_dir: PathBuf,
        /// The open project's path when it was started: a change means Claude Code runs in the wrong folder.
        started_for: Option<String>,
        session_file: PathBuf,
        snap: Snapshot,
        /// The screen must be copied again (output arrived, a resize, a scroll).
        stale: bool,
        /// Whether the screen colours are the dark ones.
        dark: bool,
        /// The Claude Code conversation this session runs (kept beside the saved project).
        claude_id: String,
        /// Wheel movement not yet worth a whole line.
        scroll_rest: f32,
    }

    /// The folder Claude Code starts in: the open project's folder; for a project that is not saved yet,
    /// `Documents/FilmCraft/Claude` (made on first use), never the whole home folder.
    fn project_dir(path: Option<&str>) -> PathBuf {
        // A project saved loose in a shared folder (Documents, Desktop, ...) is no project folder: Claude Code
        // must not roam through everything in there.
        let saved = path.and_then(|p| std::path::Path::new(p).parent().map(std::path::Path::to_path_buf)).filter(|p| p.is_dir() && !is_shared_folder(p));
        saved.unwrap_or_else(|| {
            let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            let dir = home.join("Documents").join("FilmCraft").join("Claude");
            let _ = std::fs::create_dir_all(&dir);
            if dir.is_dir() { dir } else { home }
        })
    }

    /// Whether `dir` is a folder every kind of file lands in: the home folder, its Documents, Desktop,
    /// Downloads, Videos, Movies or Music, or the root of a drive.
    fn is_shared_folder(dir: &std::path::Path) -> bool {
        let norm = |p: &std::path::Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
        if dir.parent().is_none() {
            return true;
        }
        let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) else { return false };
        let dir = norm(dir);
        [None, Some("Documents"), Some("Desktop"), Some("Downloads"), Some("Videos"), Some("Movies"), Some("Music"), Some("Pictures")]
            .into_iter()
            .any(|sub| dir == norm(&sub.map_or_else(|| home.clone(), |s| home.join(s))))
    }

    fn filmcraft_cli() -> Option<PathBuf> {
        let name = if cfg!(windows) { "filmcraft-cli.exe" } else { "filmcraft-cli" };
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| d.join(name)))
            .filter(|p| p.is_file())
            .or_else(|| claude::find_program("filmcraft-cli"))
    }

    /// The installed preset files (transition and effect packs): their folder names in the preset tree
    /// and how many presets each holds, so Claude Code knows what there is without being told.
    fn preset_packs(app: &FilmcraftApp) -> Vec<serde_json::Value> {
        app.session
            .presets
            .library_entries()
            .into_iter()
            .map(|(file, names)| {
                let folders: std::collections::BTreeSet<&str> = names.iter().filter_map(|n| n.rsplit_once(" ▸ ").map(|(folder, _)| folder)).collect();
                let file = std::path::Path::new(&file).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or(file.clone());
                json!({"file": file, "folders": folders, "presets": names.len()})
            })
            .collect()
    }

    /// What Claude Code is told about the open project, as JSON.
    fn session_info(app: &FilmcraftApp, folder: &std::path::Path) -> serde_json::Value {
        let status = app.agents.status();
        json!({
            "project": {
                "name": app.session.project.name,
                "path": app.session.path,
                "saved": app.session.path.is_some(),
                "unsavedChanges": app.session.is_dirty(),
            },
            "presetPacks": preset_packs(app),
            "claudeStartedIn": folder.display().to_string(),
            "agentLinkPort": status.port,
            "note": "path is null while the project has never been saved; save it with the file.save / file.saveAs commands.",
        })
    }

    /// Lets agents use this window and keeps that, because `filmcraft-cli mcp` reads the saved Settings
    /// ▸ AI Integrations to decide between the open window and an empty session of its own.
    fn allow_agents(app: &mut FilmcraftApp) -> Result<(), String> {
        if !app.agents.can_take_agents() || app.agents.mcp_flag() || app.session.prefs.integrations.connect_agents {
            return Ok(());
        }
        let mut prefs = app.session.prefs.clone();
        prefs.integrations.connect_agents = true;
        app.session.set_prefs(prefs).map_err(|e| format!("could not save Settings ▸ AI Integrations: {e}"))
    }

    fn start(app: &mut FilmcraftApp, ctx: &egui::Context, dark: bool) {
        app.terminal.error = None;
        if let Err(e) = allow_agents(app) {
            app.terminal.error = Some(e);
            return;
        }
        let started_for = app.session.path.clone();
        let dir = project_dir(started_for.as_deref());
        let Some(cli) = filmcraft_cli() else {
            app.terminal.error = Some(tl!("filmcraft-cli was not found next to FilmCraft, so Claude Code cannot be connected.").to_string());
            return;
        };
        let data_dir = app.session.prefs_path.as_ref().and_then(|p| p.parent()).map(std::path::Path::to_path_buf);
        let session_file = claude::session_file();
        let _ = claude::write_session_info(&session_file, &session_info(app, &dir));
        let config_dir = app.session.prefs_path.as_ref().and_then(|p| p.parent()).map(std::path::Path::to_path_buf);
        // A saved project reopens its own conversation; an unsaved one starts a new one.
        let claude_id = started_for.as_deref().and_then(|p| setup::read_session_id(std::path::Path::new(p))).unwrap_or_else(setup::new_session_id);
        let extra_mcp = config_dir.as_deref().map(|c| setup::selected_mcp(c, &dir)).unwrap_or_default();
        let opts = claude::Options {
            filmcraft_cli: cli,
            project_dir: dir.clone(),
            data_dir,
            extra_mcp,
            session_file: session_file.clone(),
            config_dir,
            session_id: Some(claude_id.clone()),
        };
        let launch = match claude::launch(&opts) {
            Ok(launch) => launch,
            Err(e) => {
                app.terminal.error = Some(e);
                return;
            }
        };
        let repaint = ctx.clone();
        match Session::spawn(&launch, Theme::for_mode(dark), 100, 30, Arc::new(move || repaint.request_repaint())) {
            Ok(session) => {
                app.terminal.live = Some(Live {
                    session,
                    project_dir: dir,
                    started_for,
                    session_file,
                    snap: Snapshot::default(),
                    stale: true,
                    dark,
                    claude_id,
                    scroll_rest: 0.0,
                });
                remember_session(app);
            }
            Err(e) => app.terminal.error = Some(e),
        }
    }

    /// Saves the running conversation's id beside the open project, so the project reopens it.
    fn remember_session(app: &FilmcraftApp) {
        if let (Some(live), Some(path)) = (&app.terminal.live, &app.session.path) {
            let _ = setup::write_session_id(std::path::Path::new(path), &live.claude_id);
        }
    }

    /// Settings ▸ AI Integrations: which of the user's other MCP servers Claude Code in the Terminal gets
    /// (FilmCraft's own is always on). The choice is saved at once and applies at the next Restart.
    pub(super) fn mcp_settings(app: &FilmcraftApp, ui: &mut egui::Ui) {
        let Some(config) = app.session.prefs_path.as_ref().and_then(|p| p.parent()).map(std::path::Path::to_path_buf) else { return };
        ui.separator();
        ui.strong(tl!("Claude Code in the Terminal: MCP servers"));
        ui.weak(tl!("FilmCraft's own server is always on. These are your other servers; all are off until you switch them on. Press Restart in the Terminal panel to apply."));
        let folder = app.terminal.live.as_ref().map(|l| l.project_dir.clone()).unwrap_or_else(|| project_dir(app.session.path.as_deref()));
        let servers = setup::available_mcp(&folder);
        if servers.is_empty() {
            ui.weak(tl!("No other MCP servers were found in your Claude Code settings."));
            return;
        }
        let enabled = setup::enabled_mcp(&config);
        for server in servers {
            let mut on = enabled.contains(&server.name);
            let label = format!("{}  ·  {}", server.name, server.summary());
            if ui.checkbox(&mut on, label).changed() {
                let _ = setup::set_mcp_enabled(&config, &server.name, on);
            }
        }
    }

    pub(super) fn show(app: &mut FilmcraftApp, ui: &mut egui::Ui, rect: Rect) {
        let ctx = ui.ctx().clone();
        if app.terminal.live.is_none() && app.terminal.error.is_none() {
            start(app, &ctx, ui.visuals().dark_mode);
        }
        // Claude Code keeps reading which project is open from its file; it is rewritten only when that changes.
        if let Some(live) = &app.terminal.live {
            let info = session_info(app, &live.project_dir);
            let _ = claude::write_session_info(&live.session_file, &info);
        }
        let mut restart = false;
        // A project opened or closed: Claude Code goes back to that project's own conversation. A project
        // saved for the first time keeps the conversation it has and just remembers it.
        if let Some(live) = app.terminal.live.as_mut()
            && live.started_for != app.session.path
        {
            if live.started_for.is_none() && app.session.path.is_some() {
                live.started_for = app.session.path.clone();
                remember_session(app);
            } else {
                restart = true;
            }
        }
        let moved = false;
        let link = app.agents.status().port;
        ui.horizontal(|ui| {
            ui.label(tl!("Claude Code"));
            if let Some(live) = &app.terminal.live {
                ui.weak(live.project_dir.display().to_string());
            }
            match link {
                Some(port) => {
                    ui.weak(tlf!("· linked, port {port}", port = port));
                }
                None => {
                    ui.colored_label(ui.visuals().warn_fg_color, tl!("· not linked: agents are off for this window"));
                }
            }
            if moved {
                ui.colored_label(ui.visuals().warn_fg_color, tl!("The project moved: Restart to work in its folder."));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tl!("Restart")).clicked() {
                    restart = true;
                }
            });
        });
        if restart {
            app.terminal.live = None;
            app.terminal.error = None;
            start(app, &ctx, ui.visuals().dark_mode);
        }
        if let Some(error) = &app.terminal.error {
            ui.colored_label(ui.visuals().error_fg_color, error.clone());
            return;
        }
        let Some(live) = app.terminal.live.as_mut() else { return };

        let font = FontId::monospace(14.0);
        let (cell_w, cell_h) = ui.fonts_mut(|f| (f.glyph_width(&font, 'M').max(1.0), f.row_height(&font).max(1.0)));
        let avail = ui.available_rect_before_wrap().intersect(rect.expand(1.0));
        let area = Rect::from_min_size(avail.min, avail.size().max(vec2(cell_w * 4.0, cell_h * 2.0)));
        let cols = (area.width() / cell_w).floor().max(2.0) as u16;
        let rows = (area.height() / cell_h).floor().max(1.0) as u16;
        if live.session.size() != (cols, rows) {
            live.session.resize(cols, rows);
            live.stale = true;
        }

        let id = egui::Id::unique("filmcraft.terminal.screen");
        let response = ui.interact(area, id, Sense::click_and_drag());
        if response.clicked() || response.drag_started() {
            response.request_focus();
        }
        // Tab, the arrows and Escape belong to the program, not to egui's focus movement.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(id, egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
        });
        let focused = response.has_focus();
        // The input hook takes the keyboard events away from the editor while this frame number is recent.
        app.terminal.focus_frame = focused.then(|| ctx.cumulative_frame_nr());
        if focused {
            let mut events = std::mem::take(&mut app.terminal.captured);
            // Events an agent injected through the control channel arrive in the frame itself.
            events.extend(ui.input(|i| {
                i.events.iter().filter(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Paste(_))).cloned().collect::<Vec<_>>()
            }));
            send_keys(&ctx, live, &events);
        } else {
            app.terminal.captured.clear();
        }
        let dark = ui.visuals().dark_mode;
        if live.dark != dark {
            live.dark = dark;
            live.session.set_theme(Theme::for_mode(dark));
            live.stale = true;
        }
        // The cell under a pointer position, and whether the position is in the cell's right half.
        let cell_at = |pos: egui::Pos2| {
            let x = ((pos.x - area.min.x) / cell_w).max(0.0);
            let y = ((pos.y - area.min.y) / cell_h).max(0.0);
            ((x.floor() as usize).min(cols as usize - 1), (y.floor() as usize).min(rows as usize - 1), x.fract() >= 0.5)
        };
        if response.hovered() {
            live.scroll_rest += ui.input(|i| i.smooth_scroll_delta.y) / cell_h;
            let lines = live.scroll_rest.trunc() as i32;
            if lines != 0 {
                live.scroll_rest -= lines as f32;
                let (col, row, _) = ui.input(|i| i.pointer.hover_pos()).map_or((0, 0, false), cell_at);
                live.session.wheel(lines, col, row);
                live.stale = true;
            }
        }
        // Select text with the mouse: drag, double click for a word, triple click for a line.
        if let Some(pos) = response.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.interact_pos())) {
            let (col, row, right) = cell_at(pos);
            if response.drag_started_by(egui::PointerButton::Primary) {
                live.session.select_start(col, row, right, 1);
                live.stale = true;
            } else if response.triple_clicked() {
                live.session.select_start(col, row, right, 3);
                live.stale = true;
            } else if response.double_clicked() {
                live.session.select_start(col, row, right, 2);
                live.stale = true;
            } else if response.dragged_by(egui::PointerButton::Primary) {
                live.session.select_update(col, row, right);
                // Dragging above or below the screen scrolls it.
                if pos.y < area.min.y {
                    live.session.wheel(1, col, row);
                } else if pos.y > area.max.y {
                    live.session.wheel(-1, col, row);
                }
                live.stale = true;
                ctx.request_repaint();
            } else if response.clicked_by(egui::PointerButton::Primary) {
                live.session.select_clear();
                live.stale = true;
            }
        }
        if response.secondary_clicked()
            && let Some(text) = live.session.selection_text()
        {
            ctx.copy_text(text);
            live.session.select_clear();
            live.stale = true;
        }

        // Copy the screen only when something changed; otherwise draw the last copy.
        if live.session.take_dirty() || live.stale || live.snap.cells.is_empty() {
            live.snap = live.session.snapshot();
            live.stale = false;
        }
        paint(ui, area, &live.snap, &font, (cell_w, cell_h), focused, dark);
        ui.allocate_rect(area, Sense::hover());
    }

    fn paint(ui: &egui::Ui, area: Rect, snap: &Snapshot, font: &FontId, (cell_w, cell_h): (f32, f32), focused: bool, dark: bool) {
        let painter = ui.painter_at(area);
        let color = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
        let default_bg = snap.background;
        painter.rect_filled(area, 0.0, color(default_bg));
        let selection_bg = if dark { Color32::from_rgb(58, 84, 140) } else { Color32::from_rgb(173, 205, 250) };
        let rows_fit = (area.height() / cell_h).floor() as usize;
        for row in 0..snap.rows.min(rows_fit.max(1)) {
            let y = area.min.y + row as f32 * cell_h;
            let line = &snap.cells[row * snap.cols..(row + 1) * snap.cols];
            // Backgrounds: one rectangle per run of equal colour.
            let mut col = 0;
            while col < line.len() {
                let (bg, selected) = (line[col].bg, line[col].selected);
                let start = col;
                while col < line.len() && line[col].bg == bg && line[col].selected == selected {
                    col += 1;
                }
                if selected || bg != default_bg {
                    let r = Rect::from_min_size(egui::pos2(area.min.x + start as f32 * cell_w, y), vec2((col - start) as f32 * cell_w, cell_h));
                    painter.rect_filled(r, 0.0, if selected { selection_bg } else { color(bg) });
                }
            }
            // Text: one string per run of equal foreground and weight.
            let mut col = 0;
            while col < line.len() {
                let first = line[col];
                if first.spacer || first.ch == ' ' {
                    col += 1;
                    continue;
                }
                let start = col;
                let mut text = String::new();
                while col < line.len() {
                    let c = line[col];
                    if c.spacer {
                        col += 1;
                        continue;
                    }
                    if c.fg != first.fg || c.bold != first.bold || c.underline != first.underline || c.strike != first.strike {
                        break;
                    }
                    text.push(c.ch);
                    col += 1;
                }
                let fg = match (first.bold, dark) {
                    (false, _) => color(first.fg),
                    (true, true) => color(first.fg.map(|v| v.saturating_add(40))),
                    (true, false) => color(first.fg.map(|v| v.saturating_sub(40))),
                };
                let x = area.min.x + start as f32 * cell_w;
                painter.text(egui::pos2(x, y), Align2::LEFT_TOP, text, font.clone(), fg);
                let width = (col - start) as f32 * cell_w;
                if first.underline {
                    painter.line_segment([egui::pos2(x, y + cell_h - 1.0), egui::pos2(x + width, y + cell_h - 1.0)], Stroke::new(1.0, fg));
                }
                if first.strike {
                    painter.line_segment([egui::pos2(x, y + cell_h * 0.5), egui::pos2(x + width, y + cell_h * 0.5)], Stroke::new(1.0, fg));
                }
            }
        }
        if let Some((c, r)) = snap.cursor {
            let r = Rect::from_min_size(egui::pos2(area.min.x + c as f32 * cell_w, area.min.y + r as f32 * cell_h), vec2(cell_w, cell_h));
            if focused {
                painter.rect_filled(
                    r,
                    0.0,
                    if dark { Color32::from_rgba_unmultiplied(220, 220, 230, 150) } else { Color32::from_rgba_unmultiplied(40, 40, 50, 140) },
                );
            } else {
                painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_gray(160)), StrokeKind::Inside);
            }
        }
        if snap.exited {
            let banner = Rect::from_min_size(area.min, vec2(area.width(), cell_h + 6.0));
            painter.rect_filled(banner, 0.0, Color32::from_rgba_unmultiplied(0, 0, 0, 190));
            painter.text(
                banner.left_center() + vec2(8.0, 0.0),
                Align2::LEFT_CENTER,
                tl!("The program ended. Press Restart to start it again."),
                font.clone(),
                Color32::WHITE,
            );
        }
    }

    /// Sends keyboard events to the program: keys and text as bytes, pastes through the session.
    pub(super) fn send_keys(ctx: &egui::Context, live: &mut Live, all: &[egui::Event]) {
        if all.is_empty() {
            return;
        }
        // Ctrl+C (and Ctrl+Shift+C) copies while text is selected instead of interrupting the program.
        let is_copy = |e: &egui::Event| match e {
            egui::Event::Copy => true,
            egui::Event::Key { key: Key::C, pressed, modifiers, .. } => modifiers.ctrl && (*pressed || modifiers.shift),
            _ => false,
        };
        let copy = all.iter().any(is_copy);
        let events: Vec<egui::Event> = if copy {
            if let Some(text) = live.session.selection_text() {
                ctx.copy_text(text);
                live.session.select_clear();
                live.stale = true;
            }
            // With nothing selected, a plain Ctrl+C still reaches the program; Ctrl+Shift+C never does.
            let shift = all.iter().any(|e| matches!(e, egui::Event::Key { key: Key::C, modifiers, .. } if modifiers.shift));
            all.iter().filter(|e| !(shift && is_copy(e))).cloned().collect()
        } else {
            all.to_vec()
        };
        let events = &events[..];
        if events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_))) {
            live.session.select_clear();
        }
        let app_cursor = live.session.app_cursor_keys();
        for bytes in encode_events(events, app_cursor) {
            live.session.write(bytes);
        }
        for event in events {
            if let egui::Event::Paste(text) = event {
                live.session.paste(text);
            }
        }
        // Typing may scroll the view back to the live screen; copy it again.
        live.stale = true;
    }

    /// The bytes a frame's keyboard events send to the program (pastes go through the session).
    fn encode_events(events: &[egui::Event], app_cursor: bool) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let ctrl_key = |key: Key| events.iter().any(|e| matches!(e, egui::Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && modifiers.ctrl));
        for event in events {
            match event {
                egui::Event::Text(text) => out.push(text.clone().into_bytes()),
                egui::Event::Key { key, pressed: true, modifiers, .. } => {
                    if let Some(bytes) = encode_key(*key, *modifiers, app_cursor) {
                        out.push(bytes);
                    }
                }
                // Ctrl+C and Ctrl+X reach egui as copy and cut; the program wants the control characters.
                egui::Event::Copy if !ctrl_key(Key::C) => out.push(vec![0x03]),
                egui::Event::Cut if !ctrl_key(Key::X) => out.push(vec![0x18]),
                _ => {}
            }
        }
        out
    }

    fn encode_key(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
        let csi = |tail: &str| format!("\x1b[{tail}").into_bytes();
        let arrow = |c: char| if app_cursor { format!("\x1bO{c}").into_bytes() } else { format!("\x1b[{c}").into_bytes() };
        let with_mod = |base: &str, c: char| {
            let n = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
            if n > 1 { format!("\x1b[1;{n}{c}").into_bytes() } else { format!("{base}{c}").into_bytes() }
        };
        Some(match key {
            Key::Enter if m.shift || m.alt => b"\x1b\r".to_vec(),
            Key::Enter => b"\r".to_vec(),
            Key::Backspace if m.ctrl => vec![0x17],
            Key::Backspace => vec![0x7f],
            Key::Tab if m.shift => csi("Z"),
            Key::Tab => b"\t".to_vec(),
            Key::Escape => vec![0x1b],
            Key::ArrowUp if m.shift || m.alt || m.ctrl => with_mod("", 'A'),
            Key::ArrowDown if m.shift || m.alt || m.ctrl => with_mod("", 'B'),
            Key::ArrowRight if m.shift || m.alt || m.ctrl => with_mod("", 'C'),
            Key::ArrowLeft if m.shift || m.alt || m.ctrl => with_mod("", 'D'),
            Key::ArrowUp => arrow('A'),
            Key::ArrowDown => arrow('B'),
            Key::ArrowRight => arrow('C'),
            Key::ArrowLeft => arrow('D'),
            Key::Home => csi("H"),
            Key::End => csi("F"),
            Key::PageUp => csi("5~"),
            Key::PageDown => csi("6~"),
            Key::Insert => csi("2~"),
            Key::Delete => csi("3~"),
            Key::F1 => b"\x1bOP".to_vec(),
            Key::F2 => b"\x1bOQ".to_vec(),
            Key::F3 => b"\x1bOR".to_vec(),
            Key::F4 => b"\x1bOS".to_vec(),
            Key::F5 => csi("15~"),
            Key::F6 => csi("17~"),
            Key::F7 => csi("18~"),
            Key::F8 => csi("19~"),
            Key::F9 => csi("20~"),
            Key::F10 => csi("21~"),
            Key::F11 => csi("23~"),
            Key::F12 => csi("24~"),
            // Ctrl+A .. Ctrl+Z are the control characters 1 .. 26; Alt adds an escape in front.
            k if m.ctrl => {
                let letter = k.name().chars().next().filter(|c| c.is_ascii_alphabetic() && k.name().len() == 1)?;
                let byte = (letter.to_ascii_uppercase() as u8) - b'A' + 1;
                if m.alt { vec![0x1b, byte] } else { vec![byte] }
            }
            _ => return None,
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Control letters become control characters and a plain arrow follows the program's cursor mode.
        #[test]
        fn keys_become_the_bytes_a_terminal_program_expects() {
            assert_eq!(encode_key(Key::C, Modifiers::CTRL, false), Some(vec![3]));
            assert_eq!(encode_key(Key::Enter, Modifiers::NONE, false), Some(b"\r".to_vec()));
            assert_ne!(encode_key(Key::ArrowUp, Modifiers::NONE, true), encode_key(Key::ArrowUp, Modifiers::NONE, false));
            assert_eq!(encode_key(Key::A, Modifiers::NONE, false), None, "printable keys arrive as text");
        }
    }
}
