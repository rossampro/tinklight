use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use alacritty_terminal::Term;
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::Config as TermConfig;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::vte::ansi::{self, Color as AnsiColor, NamedColor};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSpan {
    pub text: String,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub bold: bool,
    pub is_cursor: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TerminalLine {
    pub spans: Vec<TerminalSpan>,
}

/// Convert an xterm 256-color palette index into a `0xRRGGBB` value.
pub fn ansi_256_to_rgb(idx: u8) -> u32 {
    const BASE16: [u32; 16] = [
        0x1e222a, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xdcdfe4,
        0x5c6370, 0xf27b84, 0xa8d98a, 0xf2cf8a, 0x7bc2ff, 0xd790ee, 0x6cd1de, 0xffffff,
    ];
    if idx < 16 {
        return BASE16[idx as usize];
    }
    if idx < 232 {
        let i = idx - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let lut = |v: u8| if v == 0 { 0u32 } else { 55 + 40 * v as u32 };
        return (lut(r) << 16) | (lut(g) << 8) | lut(b);
    }
    let gray = 8 + 10 * (idx - 232) as u32;
    (gray << 16) | (gray << 8) | gray
}

fn resolve_ansi_color(c: AnsiColor) -> Option<u32> {
    match c {
        AnsiColor::Spec(rgb) => Some(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | (rgb.b as u32)),
        AnsiColor::Indexed(i) => Some(ansi_256_to_rgb(i)),
        AnsiColor::Named(named) => match named {
            NamedColor::Black => Some(ansi_256_to_rgb(0)),
            NamedColor::Red => Some(ansi_256_to_rgb(1)),
            NamedColor::Green => Some(ansi_256_to_rgb(2)),
            NamedColor::Yellow => Some(ansi_256_to_rgb(3)),
            NamedColor::Blue => Some(ansi_256_to_rgb(4)),
            NamedColor::Magenta => Some(ansi_256_to_rgb(5)),
            NamedColor::Cyan => Some(ansi_256_to_rgb(6)),
            NamedColor::White => Some(ansi_256_to_rgb(7)),
            NamedColor::BrightBlack => Some(ansi_256_to_rgb(8)),
            NamedColor::BrightRed => Some(ansi_256_to_rgb(9)),
            NamedColor::BrightGreen => Some(ansi_256_to_rgb(10)),
            NamedColor::BrightYellow => Some(ansi_256_to_rgb(11)),
            NamedColor::BrightBlue => Some(ansi_256_to_rgb(12)),
            NamedColor::BrightMagenta => Some(ansi_256_to_rgb(13)),
            NamedColor::BrightCyan => Some(ansi_256_to_rgb(14)),
            NamedColor::BrightWhite => Some(ansi_256_to_rgb(15)),
            _ => None,
        },
    }
}

#[derive(Clone, Copy)]
struct SimpleSize {
    cols: usize,
    lines: usize,
}

impl Dimensions for SimpleSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

struct PtySession {
    term: Arc<Mutex<Term<VoidListener>>>,
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    dirty: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    cwd: String,
    cols: u16,
    rows: u16,
}

/// Persistent native ConPTY terminal manager. Survives hiding the right sidebar or switching tabs.
pub struct NativePtyManager {
    session: Option<PtySession>,
}

impl Default for NativePtyManager {
    fn default() -> Self {
        Self::new()
    }
}

impl NativePtyManager {
    pub fn new() -> Self {
        Self { session: None }
    }

    pub fn is_alive(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.alive.load(Ordering::Acquire))
    }

    pub fn cwd(&self) -> Option<&str> {
        self.session.as_ref().map(|s| s.cwd.as_str())
    }

    pub fn take_dirty(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.dirty.swap(false, Ordering::AcqRel))
    }

    pub fn ensure_started(&mut self, cwd: &Path, cols: u16, rows: u16) -> anyhow::Result<()> {
        if self.is_alive() {
            return Ok(());
        }
        self.spawn(cwd, cols.max(20), rows.max(5))
    }

    pub fn restart(&mut self, cwd: &Path, cols: u16, rows: u16) -> anyhow::Result<()> {
        self.session = None;
        self.spawn(cwd, cols.max(20), rows.max(5))
    }

    fn spawn(&mut self, cwd: &Path, cols: u16, rows: u16) -> anyhow::Result<()> {
        let pty_system = native_pty_system();
        let pair = pty_system.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })?;

        let shell = pick_shell();
        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(cwd);
        let mut child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;

        let term = Arc::new(Mutex::new(Term::new(
            TermConfig::default(),
            &SimpleSize {
                cols: cols as usize,
                lines: rows as usize,
            },
            VoidListener,
        )));
        let dirty = Arc::new(AtomicBool::new(true));
        let alive = Arc::new(AtomicBool::new(true));

        let term_bg = term.clone();
        let dirty_bg = dirty.clone();
        let alive_bg = alive.clone();
        thread::spawn(move || {
            let mut parser: ansi::Processor = ansi::Processor::new();
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if let Ok(mut t) = term_bg.lock() {
                            parser.advance(&mut *t, &buf[..n]);
                        }
                        dirty_bg.store(true, Ordering::Release);
                    }
                }
            }
            alive_bg.store(false, Ordering::Release);
            dirty_bg.store(true, Ordering::Release);
            let _ = child.wait();
        });

        self.session = Some(PtySession {
            term,
            writer,
            master: pair.master,
            dirty,
            alive,
            cwd: cwd.display().to_string(),
            cols,
            rows,
        });
        Ok(())
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if let Some(s) = &mut self.session {
            let _ = s.writer.write_all(bytes);
            let _ = s.writer.flush();
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(20);
        let rows = rows.max(5);
        if let Some(s) = &mut self.session {
            if s.cols == cols && s.rows == rows {
                return;
            }
            s.cols = cols;
            s.rows = rows;
            let _ = s.master.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
            if let Ok(mut t) = s.term.lock() {
                t.resize(SimpleSize {
                    cols: cols as usize,
                    lines: rows as usize,
                });
            }
            s.dirty.store(true, Ordering::Release);
        }
    }

    pub fn clear_screen(&mut self) {
        self.write_bytes(b"\x0c");
    }

    pub fn snapshot_lines(&self) -> Vec<String> {
        let Some(s) = &self.session else {
            return Vec::new();
        };
        let Ok(term) = s.term.lock() else {
            return Vec::new();
        };
        let grid = term.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let mut out = Vec::with_capacity(rows);
        for row_idx in 0..rows {
            let line = Line(row_idx as i32);
            let mut text = String::with_capacity(cols);
            for col_idx in 0..cols {
                let cell = &grid[line][Column(col_idx)];
                text.push(cell.c);
            }
            out.push(text.trim_end().to_string());
        }
        while out.last().is_some_and(String::is_empty) && out.len() > 1 {
            out.pop();
        }
        out
    }

    pub fn snapshot_styled_lines(&self) -> Vec<TerminalLine> {
        let Some(s) = &self.session else {
            return Vec::new();
        };
        let Ok(term) = s.term.lock() else {
            return Vec::new();
        };
        let grid = term.grid();
        let rows = grid.screen_lines();
        let cols = grid.columns();
        let cursor = grid.cursor.point;
        let mut out = Vec::with_capacity(rows);

        for row_idx in 0..rows {
            let line = Line(row_idx as i32);
            let mut last_keep = 0usize;
            for col_idx in 0..cols {
                let cell = &grid[line][Column(col_idx)];
                let is_cur = cursor.line == line && cursor.column.0 == col_idx;
                let has_bg = resolve_ansi_color(cell.bg).is_some()
                    || cell.flags.contains(CellFlags::INVERSE);
                if is_cur || has_bg || cell.c != ' ' {
                    last_keep = col_idx + 1;
                }
            }
            let mut spans: Vec<TerminalSpan> = Vec::new();
            for col_idx in 0..last_keep {
                let cell = &grid[line][Column(col_idx)];
                let is_cur = cursor.line == line && cursor.column.0 == col_idx;
                let bold = cell.flags.contains(CellFlags::BOLD);
                let mut fg = resolve_ansi_color(cell.fg);
                let mut bg = resolve_ansi_color(cell.bg);
                if cell.flags.contains(CellFlags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if let Some(last) = spans.last_mut()
                    && last.fg == fg
                    && last.bg == bg
                    && last.bold == bold
                    && last.is_cursor == is_cur
                {
                    last.text.push(cell.c);
                } else {
                    let mut text = String::new();
                    text.push(cell.c);
                    spans.push(TerminalSpan {
                        text,
                        fg,
                        bg,
                        bold,
                        is_cursor: is_cur,
                    });
                }
            }
            out.push(TerminalLine { spans });
        }
        while out.last().is_some_and(|l| l.spans.is_empty()) && out.len() > 1 {
            out.pop();
        }
        out
    }
}

fn pick_shell() -> String {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        for cand in ["pwsh.exe", "powershell.exe", "cmd.exe"] {
            if std::process::Command::new("where")
                .arg(cand)
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .is_ok_and(|o| o.status.success())
            {
                return cand.to_string();
            }
        }
        "powershell.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_256_palette_maps_base_cube_and_grayscale() {
        assert_eq!(ansi_256_to_rgb(15), 0xffffff);
        assert_eq!(ansi_256_to_rgb(16), 0x000000);
        assert_eq!(ansi_256_to_rgb(196), 0xff0000);
        assert_eq!(ansi_256_to_rgb(232), 0x080808);
        assert_eq!(ansi_256_to_rgb(255), 0xeeeeee);
    }
}
