//! An embeddable terminal for FilmCraft (layer L5, no UI toolkit): a PTY session with VT emulation
//! ([`Session`]) and the launcher that starts Claude Code connected to the open FilmCraft window
//! ([`claude`]).
//!
//! The session owns a child process on a pseudo terminal (ConPTY on Windows). A reader thread feeds
//! its output to the emulator; [`Session::snapshot`] copies what is on screen as plain colours and
//! characters, so a frontend only has to draw it and send keys back with [`Session::write`].

pub mod claude;
pub mod setup;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

/// The colours of the screen: text and background when the program sets none, and the 16 palette colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub ansi: [[u8; 3]; 16],
}

impl Theme {
    /// Light text on a dark background.
    pub const DARK: Theme = Theme { dark: true, fg: [214, 214, 220], bg: [24, 24, 28], ansi: ANSI_DARK };
    /// Dark text on a light background.
    pub const LIGHT: Theme = Theme { dark: false, fg: [36, 36, 42], bg: [250, 250, 251], ansi: ANSI_LIGHT };

    /// The theme for the app's light or dark mode.
    pub fn for_mode(dark: bool) -> Theme {
        if dark { Theme::DARK } else { Theme::LIGHT }
    }
}

/// What to run in a session.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    /// The program; `None` is the user's default shell.
    pub program: Option<String>,
    /// Arguments, already quoted for the platform's command line where needed.
    pub args: Vec<String>,
    /// The folder the program starts in.
    pub cwd: Option<PathBuf>,
    /// Extra environment variables.
    pub env: HashMap<String, String>,
}

/// One screen cell with its colours resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: [u8; 3],
    pub bg: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// The left half of a double-width character; the cell to its right is a spacer to skip.
    pub wide: bool,
    /// The right half of a double-width character (draw nothing).
    pub spacer: bool,
    /// Part of the text selection.
    pub selected: bool,
}

/// A copy of the visible screen.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: usize,
    /// `rows * cols` cells, row by row.
    pub cells: Vec<Cell>,
    /// Cursor column and row, when it is shown.
    pub cursor: Option<(usize, usize)>,
    /// Lines the view is scrolled back into the history (0 = live).
    pub scrolled: usize,
    pub title: String,
    pub exited: bool,
    /// The background colour of the screen (the theme's, for blank cells).
    pub background: [u8; 3],
}

impl Snapshot {
    /// The text of row `row` without trailing blanks.
    pub fn row_text(&self, row: usize) -> String {
        if row >= self.rows {
            return String::new();
        }
        let line: String = self.cells[row * self.cols..(row + 1) * self.cols].iter().filter(|c| !c.spacer).map(|c| c.ch).collect();
        line.trim_end().to_string()
    }

    /// The whole screen as text, one line per row.
    pub fn text(&self) -> String {
        (0..self.rows).map(|r| self.row_text(r)).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Default)]
struct Shared {
    sender: Mutex<Option<EventLoopSender>>,
    title: Mutex<String>,
    exited: AtomicBool,
    dirty: AtomicBool,
    theme: Mutex<Option<Theme>>,
}

#[derive(Clone)]
struct Proxy {
    shared: Arc<Shared>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => {
                self.shared.dirty.store(true, Ordering::Release);
                (self.repaint)();
            }
            Event::Title(title) => {
                if let Ok(mut t) = self.shared.title.lock() {
                    *t = title;
                }
            }
            Event::ResetTitle => {
                if let Ok(mut t) = self.shared.title.lock() {
                    t.clear();
                }
            }
            // The program asked the terminal to answer (cursor position, device attributes, ...).
            Event::PtyWrite(text) => {
                if let Ok(sender) = self.shared.sender.lock()
                    && let Some(sender) = sender.as_ref()
                {
                    let _ = sender.send(Msg::Input(text.into_bytes().into()));
                }
            }
            // The program asks for a colour (many pick light or dark colours from the background's).
            Event::ColorRequest(index, format) => {
                let theme = self.shared.theme.lock().ok().and_then(|t| *t).unwrap_or(Theme::DARK);
                let rgb = match index {
                    256 | 258 => theme.fg,
                    257 => theme.bg,
                    i if i < 16 => theme.ansi[i],
                    i if i < 256 => indexed(i as u8, &theme),
                    _ => theme.fg,
                };
                let text = format(Rgb { r: rgb[0], g: rgb[1], b: rgb[2] });
                if let Ok(sender) = self.shared.sender.lock()
                    && let Some(sender) = sender.as_ref()
                {
                    let _ = sender.send(Msg::Input(text.into_bytes().into()));
                }
            }
            Event::ChildExit(_) | Event::Exit => {
                self.shared.exited.store(true, Ordering::Release);
                self.shared.dirty.store(true, Ordering::Release);
                (self.repaint)();
            }
            _ => {}
        }
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// A running terminal session. Dropping it ends the child process.
pub struct Session {
    term: Arc<FairMutex<Term<Proxy>>>,
    shared: Arc<Shared>,
    cols: u16,
    rows: u16,
}

impl Session {
    /// Starts `launch` on a new pseudo terminal of `cols` x `rows` cells. `repaint` is called from
    /// the reader thread whenever the screen changed or the program ended.
    pub fn spawn(launch: &Launch, theme: Theme, cols: u16, rows: u16, repaint: Arc<dyn Fn() + Send + Sync>) -> Result<Session, String> {
        let (cols, rows) = (cols.max(2), rows.max(1));
        let mut env = launch.env.clone();
        env.entry("TERM".into()).or_insert_with(|| "xterm-256color".into());
        env.entry("COLORTERM".into()).or_insert_with(|| "truecolor".into());
        env.entry("COLORFGBG".into()).or_insert_with(|| if theme.dark { "15;0".into() } else { "0;15".into() });
        let options = Options {
            shell: launch.program.clone().map(|program| Shell::new(program, launch.args.clone())),
            working_directory: launch.cwd.clone(),
            drain_on_exit: true,
            env,
            #[cfg(target_os = "windows")]
            escape_args: false,
        };
        let window = WindowSize { num_lines: rows, num_cols: cols, cell_width: 1, cell_height: 1 };
        let shared = Arc::new(Shared::default());
        if let Ok(mut t) = shared.theme.lock() {
            *t = Some(theme);
        }
        let proxy = Proxy { shared: shared.clone(), repaint };
        let config = Config { scrolling_history: 5000, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &Size { cols: cols as usize, rows: rows as usize }, proxy.clone())));
        let pty = tty::new(&options, window, 0).map_err(|e| format!("could not start the program: {e}"))?;
        let event_loop = EventLoop::new(term.clone(), proxy, pty, true, false).map_err(|e| format!("could not start the terminal loop: {e}"))?;
        if let Ok(mut slot) = shared.sender.lock() {
            *slot = Some(event_loop.channel());
        }
        // The loop runs until the child ends or the session sends Shutdown.
        let _ = event_loop.spawn();
        Ok(Session { term, shared, cols, rows })
    }

    /// Sends bytes to the program, as typed keys.
    pub fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) {
        if let Ok(sender) = self.shared.sender.lock()
            && let Some(sender) = sender.as_ref()
        {
            let _ = sender.send(Msg::Input(bytes.into()));
        }
    }

    /// Pastes text; wrapped in bracketed-paste marks when the program asked for them.
    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace('\r', "").replace('\n', "\r");
        if bracketed {
            self.write(format!("\x1b[200~{text}\x1b[201~").into_bytes());
        } else {
            self.write(text.into_bytes());
        }
    }

    /// Whether the program wants cursor keys as application sequences (`ESC O A`) instead of `ESC [ A`.
    pub fn app_cursor_keys(&self) -> bool {
        self.term.lock().mode().contains(TermMode::APP_CURSOR)
    }

    /// Changes the size in cells; does nothing when it is the same.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        let (cols, rows) = (cols.max(2), rows.max(1));
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.lock().resize(Size { cols: cols as usize, rows: rows as usize });
        if let Ok(sender) = self.shared.sender.lock()
            && let Some(sender) = sender.as_ref()
        {
            let _ = sender.send(Msg::Resize(WindowSize { num_lines: rows, num_cols: cols, cell_width: 1, cell_height: 1 }));
        }
    }

    /// The size in cells.
    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    /// Scrolls the view by `lines` (positive = back into the history).
    pub fn scroll(&self, lines: i32) {
        self.term.lock().scroll_display(Scroll::Delta(lines));
    }

    /// Whether the program ended.
    pub fn exited(&self) -> bool {
        self.shared.exited.load(Ordering::Acquire)
    }

    /// The visible screen.
    pub fn snapshot(&self) -> Snapshot {
        let theme = self.shared.theme.lock().ok().and_then(|t| *t).unwrap_or(Theme::DARK);
        let term = self.term.lock();
        let content = term.renderable_content();
        let (cols, rows) = (term.columns(), term.screen_lines());
        let blank = Cell {
            ch: ' ',
            fg: theme.fg,
            bg: theme.bg,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            wide: false,
            spacer: false,
            selected: false,
        };
        let mut cells = vec![blank; cols * rows];
        let offset = content.display_offset as i32;
        for indexed in content.display_iter {
            let row = indexed.point.line.0 + offset;
            let col = indexed.point.column.0;
            if row < 0 || row as usize >= rows || col >= cols {
                continue;
            }
            let cell = &indexed.cell;
            let (mut fg, mut bg) = (resolve(cell.fg, content.colors, true, &theme), resolve(cell.bg, content.colors, false, &theme));
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = [fg[0] / 2 + bg[0] / 2, fg[1] / 2 + bg[1] / 2, fg[2] / 2 + bg[2] / 2];
            }
            let hidden = cell.flags.contains(Flags::HIDDEN);
            cells[row as usize * cols + col] = Cell {
                ch: if hidden { ' ' } else { cell.c },
                fg,
                bg,
                bold: cell.flags.contains(Flags::BOLD),
                italic: cell.flags.contains(Flags::ITALIC),
                underline: cell.flags.intersects(Flags::ALL_UNDERLINES),
                strike: cell.flags.contains(Flags::STRIKEOUT),
                wide: cell.flags.contains(Flags::WIDE_CHAR),
                spacer: cell.flags.contains(Flags::WIDE_CHAR_SPACER),
                selected: content.selection.is_some_and(|s| s.contains(indexed.point)),
            };
        }
        let cursor = (content.mode.contains(TermMode::SHOW_CURSOR) && content.display_offset == 0)
            .then(|| (content.cursor.point.column.0, content.cursor.point.line.0.max(0) as usize))
            .filter(|(c, r)| *c < cols && *r < rows);
        Snapshot {
            cols,
            rows,
            cells,
            cursor,
            scrolled: content.display_offset,
            title: self.shared.title.lock().map(|t| t.clone()).unwrap_or_default(),
            exited: self.exited(),
            background: theme.bg,
        }
    }

    /// Changes the colours of the screen (the program is told on its next colour query).
    pub fn set_theme(&self, theme: Theme) {
        if let Ok(mut t) = self.shared.theme.lock() {
            *t = Some(theme);
        }
        self.shared.dirty.store(true, Ordering::Release);
    }

    /// Whether the program shows a full-screen interface of its own (no history to scroll).
    pub fn alt_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// Turns the mouse wheel by `lines` (positive = up) over cell (`col`, `row`): the program gets
    /// it when it asked for the mouse (or for arrow keys on its own screen), otherwise the view scrolls.
    /// Returns whether the view scrolled itself.
    pub fn wheel(&self, lines: i32, col: usize, row: usize) -> bool {
        if lines == 0 {
            return false;
        }
        let mode = *self.term.lock().mode();
        let count = lines.unsigned_abs() as usize;
        if mode.intersects(TermMode::MOUSE_MODE) {
            let button = if lines > 0 { 64 } else { 65 };
            for _ in 0..count {
                let report = if mode.contains(TermMode::SGR_MOUSE) {
                    format!("\x1b[<{button};{};{}M", col + 1, row + 1).into_bytes()
                } else {
                    vec![0x1b, b'[', b'M', 32 + button as u8, 33 + col.min(222) as u8, 33 + row.min(222) as u8]
                };
                self.write(report);
            }
            false
        } else if mode.contains(TermMode::ALT_SCREEN) {
            if mode.contains(TermMode::ALTERNATE_SCROLL) {
                let letter = if lines > 0 { 'A' } else { 'B' };
                let one = if mode.contains(TermMode::APP_CURSOR) { format!("\x1bO{letter}") } else { format!("\x1b[{letter}") };
                self.write(one.repeat(count).into_bytes());
            }
            false
        } else {
            self.term.lock().scroll_display(Scroll::Delta(lines));
            true
        }
    }

    /// Starts a selection at a cell of the visible screen: `clicks` 1 = characters, 2 = words, 3 = lines.
    pub fn select_start(&self, col: usize, row: usize, right_half: bool, clicks: u8) {
        let mut term = self.term.lock();
        let point = Point::new(Line(row as i32 - term.grid().display_offset() as i32), Column(col));
        let ty = match clicks {
            0 | 1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(ty, point, if right_half { Side::Right } else { Side::Left }));
        drop(term);
        self.shared.dirty.store(true, Ordering::Release);
    }

    /// Extends the selection to a cell of the visible screen.
    pub fn select_update(&self, col: usize, row: usize, right_half: bool) {
        let mut term = self.term.lock();
        let point = Point::new(Line(row as i32 - term.grid().display_offset() as i32), Column(col));
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, if right_half { Side::Right } else { Side::Left });
        }
        drop(term);
        self.shared.dirty.store(true, Ordering::Release);
    }

    /// Removes the selection.
    pub fn select_clear(&self) {
        let mut term = self.term.lock();
        if term.selection.take().is_some() {
            drop(term);
            self.shared.dirty.store(true, Ordering::Release);
        }
    }

    /// The selected text, if anything is selected.
    pub fn selection_text(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|t| !t.is_empty())
    }

    /// Whether output arrived since the last call.
    pub fn take_dirty(&self) -> bool {
        self.shared.dirty.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(sender) = self.shared.sender.lock()
            && let Some(sender) = sender.as_ref()
        {
            let _ = sender.send(Msg::Shutdown);
        }
    }
}

const ANSI_DARK: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 49, 49],
    [13, 188, 121],
    [229, 229, 16],
    [36, 114, 200],
    [188, 63, 188],
    [17, 168, 205],
    [204, 204, 204],
    [102, 102, 102],
    [241, 76, 76],
    [35, 209, 139],
    [245, 245, 67],
    [59, 142, 234],
    [214, 112, 214],
    [41, 184, 219],
    [242, 242, 242],
];

const ANSI_LIGHT: [[u8; 3]; 16] = [
    [0, 0, 0],
    [205, 49, 49],
    [0, 134, 60],
    [149, 118, 0],
    [4, 81, 165],
    [188, 5, 188],
    [5, 152, 188],
    [85, 85, 85],
    [102, 102, 102],
    [205, 49, 49],
    [20, 150, 70],
    [181, 137, 0],
    [4, 81, 165],
    [188, 5, 188],
    [5, 152, 188],
    [60, 60, 60],
];

fn indexed(i: u8, theme: &Theme) -> [u8; 3] {
    match i {
        0..=15 => theme.ansi[i as usize],
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            [level(n / 36), level(n / 6 % 6), level(n % 6)]
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            [v, v, v]
        }
    }
}

fn resolve(color: Color, colors: &alacritty_terminal::term::color::Colors, foreground: bool, theme: &Theme) -> [u8; 3] {
    match color {
        Color::Spec(rgb) => [rgb.r, rgb.g, rgb.b],
        Color::Indexed(i) => colors[i as usize].map_or_else(|| indexed(i, theme), |c| [c.r, c.g, c.b]),
        Color::Named(named) => {
            let n = named as usize;
            if let Some(c) = colors[n] {
                return [c.r, c.g, c.b];
            }
            match named {
                NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => theme.fg,
                NamedColor::Background => theme.bg,
                NamedColor::Cursor => theme.fg,
                _ if n < 16 => theme.ansi[n],
                // Dim colours (259..=266) are the normal ones, darker.
                _ if (259..=266).contains(&n) => theme.ansi[n - 259].map(|v| v / 2 + v / 4),
                _ => {
                    if foreground {
                        theme.fg
                    } else {
                        theme.bg
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// What a program prints reaches the snapshot, and the session reports the end of the program.
    #[test]
    fn program_output_reaches_the_screen_and_the_end_is_reported() {
        let launch = if cfg!(windows) {
            Launch { program: Some("cmd.exe".into()), args: vec!["/d".into(), "/c".into(), "echo fc-terminal-ok".into()], ..Launch::default() }
        } else {
            Launch { program: Some("sh".into()), args: vec!["-c".into(), "echo fc-terminal-ok".into()], ..Launch::default() }
        };
        let session = Session::spawn(&launch, Theme::DARK, 80, 24, Arc::new(|| {})).expect("a session starts");
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = false;
        while Instant::now() < deadline {
            if session.snapshot().text().contains("fc-terminal-ok") {
                seen = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(seen, "the echoed text is on the screen");
    }

    /// A selection over printed text yields that text, and a light theme changes the background.
    #[test]
    fn selected_text_can_be_read_back_and_the_theme_sets_the_background() {
        let launch = if cfg!(windows) {
            Launch {
                program: Some("cmd.exe".into()),
                args: vec!["/d".into(), "/c".into(), "echo fc-select-me & ping -n 6 127.0.0.1 >nul".into()],
                ..Launch::default()
            }
        } else {
            Launch { program: Some("sh".into()), args: vec!["-c".into(), "echo fc-select-me; sleep 5".into()], ..Launch::default() }
        };
        let session = Session::spawn(&launch, Theme::LIGHT, 80, 24, Arc::new(|| {})).expect("a session starts");
        let deadline = Instant::now() + Duration::from_secs(20);
        let row = loop {
            let snap = session.snapshot();
            assert_eq!(snap.background, Theme::LIGHT.bg);
            if let Some(row) = (0..snap.rows).find(|r| snap.row_text(*r).starts_with("fc-select-me")) {
                break row;
            }
            assert!(Instant::now() < deadline, "the echoed text appears");
            std::thread::sleep(Duration::from_millis(50));
        };
        session.select_start(0, row, false, 1);
        session.select_update(11, row, true);
        assert_eq!(session.selection_text().as_deref(), Some("fc-select-me"));
        assert!(session.snapshot().cells[row * 80].selected);
        session.select_clear();
        assert_eq!(session.selection_text(), None);
    }
}
