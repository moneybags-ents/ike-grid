//! Terminal I/O with std only: raw mode through the C library that std already
//! links (Unix) or kernel32 (Windows), keys from VT escape sequences, and a cell
//! buffer that is diffed against the last frame before writing.

use std::io::Write;
use std::time::Duration;

// ---------------------------------------------------------------- keys

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    Char(char),
    Ctrl(char),
    Enter,
    Esc,
    Backspace,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    ShiftUp,
    ShiftDown,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    Unknown,
}

impl Key {
    /// Name used in the rc file and help: `j`, `J`, `Space`, `C-z`, `S-Up`, `Enter`.
    pub fn name(self) -> String {
        match self {
            Key::Char(' ') => "Space".into(),
            Key::Char(c) => c.to_string(),
            Key::Ctrl(c) => format!("C-{c}"),
            Key::Enter => "Enter".into(),
            Key::Esc => "Esc".into(),
            Key::Backspace => "Backspace".into(),
            Key::Tab => "Tab".into(),
            Key::BackTab => "S-Tab".into(),
            Key::Up => "Up".into(),
            Key::Down => "Down".into(),
            Key::Left => "Left".into(),
            Key::Right => "Right".into(),
            Key::ShiftUp => "S-Up".into(),
            Key::ShiftDown => "S-Down".into(),
            Key::Home => "Home".into(),
            Key::End => "End".into(),
            Key::PageUp => "PgUp".into(),
            Key::PageDown => "PgDn".into(),
            Key::Delete => "Del".into(),
            Key::Unknown => "?".into(),
        }
    }

    pub fn from_name(s: &str) -> Option<Key> {
        let s = s.trim();
        let s = s.strip_prefix('<').and_then(|t| t.strip_suffix('>')).unwrap_or(s);
        let mut chars = s.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return Some(Key::Char(c));
        }
        let lower = s.to_ascii_lowercase();
        for p in ["c-", "ctrl-", "ctrl+", "^"] {
            if let Some(rest) = lower.strip_prefix(p) {
                let mut c = rest.chars();
                if let (Some(ch @ 'a'..='z'), None) = (c.next(), c.next()) {
                    return Some(Key::Ctrl(ch));
                }
                return None;
            }
        }
        Some(match lower.as_str() {
            "space" => Key::Char(' '),
            "enter" | "cr" | "return" => Key::Enter,
            "esc" | "escape" => Key::Esc,
            "backspace" | "bs" => Key::Backspace,
            "tab" => Key::Tab,
            "s-tab" | "shift+tab" | "backtab" => Key::BackTab,
            "up" => Key::Up,
            "down" => Key::Down,
            "left" => Key::Left,
            "right" => Key::Right,
            "s-up" | "shift+up" => Key::ShiftUp,
            "s-down" | "shift+down" => Key::ShiftDown,
            "home" => Key::Home,
            "end" => Key::End,
            "pgup" | "pageup" => Key::PageUp,
            "pgdn" | "pagedown" => Key::PageDown,
            "del" | "delete" => Key::Delete,
            "lt" => Key::Char('<'),
            _ => return None,
        })
    }
}

/// Decode raw terminal input. A lone ESC byte is the Esc key; ESC followed by
/// a non-sequence character is Esc then that key (vim users type Esc j quickly).
pub fn parse_keys(bytes: &[u8]) -> Vec<Key> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        match b {
            0x1b => {
                match bytes.get(i) {
                    Some(b'[') => {
                        let start = i + 1;
                        let mut j = start;
                        while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                            j += 1;
                        }
                        if j >= bytes.len() {
                            out.push(Key::Unknown);
                            i = bytes.len();
                            continue;
                        }
                        let params = std::str::from_utf8(&bytes[start..j]).unwrap_or("");
                        let shift = params.split(';').nth(1) == Some("2");
                        out.push(match bytes[j] {
                            b'A' if shift => Key::ShiftUp,
                            b'B' if shift => Key::ShiftDown,
                            b'A' => Key::Up,
                            b'B' => Key::Down,
                            b'C' => Key::Right,
                            b'D' => Key::Left,
                            b'H' => Key::Home,
                            b'F' => Key::End,
                            b'Z' => Key::BackTab,
                            b'~' => match params.split(';').next().unwrap_or("") {
                                "1" | "7" => Key::Home,
                                "4" | "8" => Key::End,
                                "3" => Key::Delete,
                                "5" => Key::PageUp,
                                "6" => Key::PageDown,
                                _ => Key::Unknown,
                            },
                            _ => Key::Unknown,
                        });
                        i = j + 1;
                    }
                    Some(b'O') if i + 1 < bytes.len() => {
                        out.push(match bytes[i + 1] {
                            b'A' => Key::Up,
                            b'B' => Key::Down,
                            b'C' => Key::Right,
                            b'D' => Key::Left,
                            b'H' => Key::Home,
                            b'F' => Key::End,
                            _ => Key::Unknown,
                        });
                        i += 2;
                    }
                    _ => out.push(Key::Esc),
                }
            }
            b'\r' | b'\n' => out.push(Key::Enter),
            b'\t' => out.push(Key::Tab),
            0x7f | 0x08 => out.push(Key::Backspace),
            0x01..=0x1a => out.push(Key::Ctrl((b - 1 + b'a') as char)),
            0x00..=0x1f => {}
            _ => {
                let len = match b {
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    0xf0..=0xf7 => 4,
                    _ => 1,
                };
                let end = (i - 1 + len).min(bytes.len());
                match std::str::from_utf8(&bytes[i - 1..end]).ok().and_then(|s| s.chars().next()) {
                    Some(c) => out.push(Key::Char(c)),
                    None => out.push(Key::Unknown),
                }
                i = end;
            }
        }
    }
    out
}

/// The numbers of each `ESC [ … <end>` reply in `bytes`.
fn replies(bytes: &[u8], end: char) -> Option<Vec<u32>> {
    let text = String::from_utf8_lossy(bytes);
    text.split("\x1b[").skip(1).find_map(|part| {
        let at = part.find(|c: char| c.is_ascii_alphabetic())?;
        let nums = part[..at].trim_start_matches('?').split(';').map(|n| n.parse().unwrap_or(0)).collect();
        part[at..].starts_with(end).then_some(nums)
    })
}

fn device_attributes(bytes: &[u8]) -> Option<Vec<u32>> {
    replies(bytes, 'c')
}

/// (width, height) from the `ESC [ 6 ; height ; width t` reply.
fn cell_size(bytes: &[u8]) -> Option<(u16, u16)> {
    match replies(bytes, 't')?.as_slice() {
        [6, h @ 1..=200, w @ 1..=200] => Some((*w as u16, *h as u16)),
        _ => None,
    }
}

// ---------------------------------------------------------------- screen buffer

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    /// ANSI palette colour 0-7, so the terminal's own theme decides the shade.
    pub fg: Option<u8>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub rev: bool,
}

pub const RED: u8 = 1;
pub const GREEN: u8 = 2;
pub const YELLOW: u8 = 3;
pub const BLUE: u8 = 4;
pub const MAGENTA: u8 = 5;
pub const CYAN: u8 = 6;

impl Style {
    pub const fn new() -> Style {
        Style { fg: None, bold: false, dim: false, italic: false, rev: false }
    }
    pub const fn fg(mut self, c: u8) -> Style {
        self.fg = Some(c);
        self
    }
    pub const fn bold(mut self) -> Style {
        self.bold = true;
        self
    }
    pub const fn dim(mut self) -> Style {
        self.dim = true;
        self
    }
    pub const fn italic(mut self) -> Style {
        self.italic = true;
        self
    }
    pub const fn rev(mut self) -> Style {
        self.rev = true;
        self
    }

    fn sgr(self) -> String {
        let mut s = String::from("\x1b[0");
        if self.bold {
            s.push_str(";1");
        }
        if self.dim {
            s.push_str(";2");
        }
        if self.italic {
            s.push_str(";3");
        }
        if self.rev {
            s.push_str(";7");
        }
        if let Some(c) = self.fg {
            s.push_str(&format!(";3{c}"));
        }
        s.push('m');
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Rect {
    pub fn new(x: u16, y: u16, w: u16, h: u16) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn inner(self) -> Rect {
        Rect::new(self.x + 1, self.y + 1, self.w.saturating_sub(2), self.h.saturating_sub(2))
    }
    pub fn bottom(self) -> u16 {
        self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Bar,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub w: u16,
    pub h: u16,
    cells: Vec<(char, Style)>,
    pub cursor: Option<(u16, u16, CursorShape)>,
    /// Clickable spans (OSC 8): column, row, width, URI.
    pub links: Vec<(u16, u16, u16, String)>,
    pub images: Vec<Image>,
}

/// A Sixel picture drawn over the blank cells of `area`.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub area: Rect,
    pub sixel: std::sync::Arc<str>,
}

impl Screen {
    pub fn new(w: u16, h: u16) -> Screen {
        let cells = vec![(' ', Style::new()); w as usize * h as usize];
        Screen { w, h, cells, cursor: None, links: Vec::new(), images: Vec::new() }
    }

    pub fn set(&mut self, x: u16, y: u16, c: char, st: Style) {
        if x < self.w && y < self.h {
            self.cells[y as usize * self.w as usize + x as usize] = (c, st);
        }
    }

    /// Write `s` at (x, y), clipped to `max` columns. Returns columns used.
    /// Every char counts as one column; wide CJK/emoji glyphs may misalign.
    pub fn put(&mut self, x: u16, y: u16, s: &str, st: Style, max: u16) -> u16 {
        let mut n = 0;
        for c in s.chars() {
            if n >= max {
                break;
            }
            let c = if c.is_control() { ' ' } else { c };
            self.set(x + n, y, c, st);
            n += 1;
        }
        n
    }

    pub fn fill(&mut self, r: Rect, st: Style) {
        for y in r.y..r.bottom() {
            for x in r.x..r.x + r.w {
                self.set(x, y, ' ', st);
            }
        }
    }

    pub fn restyle_row(&mut self, x: u16, y: u16, w: u16, f: impl Fn(Style) -> Style) {
        for cx in x..(x + w).min(self.w) {
            if y < self.h {
                let cell = &mut self.cells[y as usize * self.w as usize + cx as usize];
                cell.1 = f(cell.1);
            }
        }
    }

    /// Plain text of the screen (tests).
    #[cfg(test)]
    pub fn text(&self) -> String {
        (0..self.h)
            .map(|y| {
                let row = &self.cells[y as usize * self.w as usize..(y as usize + 1) * self.w as usize];
                row.iter().map(|c| c.0).collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Escape sequences that turn `prev` (or a blank screen) into this one.
    pub fn render(&self, prev: Option<&Screen>) -> String {
        let prev = prev.filter(|p| p.w == self.w && p.h == self.h);
        let w = self.w as usize;
        let same_row = |p: &Screen, y: usize| p.cells[y * w..(y + 1) * w] == self.cells[y * w..(y + 1) * w];
        // Text written over a picture erases it, and a picture that moved leaves
        // pixels behind: start afresh in both cases, else leave pictures alone.
        let prev = prev.filter(|p| {
            p.images == self.images
                && (self.images.is_empty() || p.links == self.links)
                && self.images.iter().all(|i| (i.area.y..i.area.bottom().min(self.h)).all(|y| same_row(p, y as usize)))
        });
        let mut out = String::from("\x1b[?25l");
        if prev.is_none() {
            out.push_str("\x1b[0m\x1b[2J");
        }
        for y in 0..self.h as usize {
            let row = &self.cells[y * w..(y + 1) * w];
            if prev.is_some_and(|p| same_row(p, y) && p.links == self.links) {
                continue;
            }
            out.push_str(&format!("\x1b[{};1H", y + 1));
            let mut cur: Option<Style> = None;
            for &(c, st) in row {
                if cur != Some(st) {
                    out.push_str(&st.sgr());
                    cur = Some(st);
                }
                out.push(c);
            }
            // Rewrite the linked spans of this row inside their hyperlinks.
            for (lx, _, len, uri) in self.links.iter().filter(|l| l.1 as usize == y) {
                out.push_str(&format!("\x1b[{};{}H\x1b]8;;{uri}\x1b\\", y + 1, lx + 1));
                for &(c, st) in row.iter().skip(*lx as usize).take(*len as usize) {
                    out.push_str(&st.sgr());
                    out.push(c);
                }
                out.push_str("\x1b]8;;\x1b\\");
            }
        }
        out.push_str("\x1b[0m");
        if prev.is_none() {
            for i in &self.images {
                out.push_str(&format!("\x1b[{};{}H{}", i.area.y + 1, i.area.x + 1, i.sixel));
            }
        }
        if let Some((x, y, shape)) = self.cursor {
            let code = match shape {
                CursorShape::Block => 2,
                CursorShape::Bar => 6,
            };
            out.push_str(&format!("\x1b[{} q\x1b[{};{}H\x1b[?25h", code, y + 1, x + 1));
        }
        out
    }
}

// ---------------------------------------------------------------- terminal

pub struct Term {
    prev: Option<Screen>,
    pending: std::collections::VecDeque<Key>,
}

const ENTER_SEQ: &str = "\x1b[?1049h\x1b[?25l";
const LEAVE_SEQ: &str = "\x1b[0m\x1b[0 q\x1b[?25h\x1b[?1049l";

impl Term {
    pub fn new() -> Result<Term, String> {
        sys::raw_on().map_err(|e| format!("cannot set up the terminal: {e}"))?;
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore();
            prev_hook(info);
        }));
        write_out(ENTER_SEQ);
        Ok(Term { prev: None, pending: Default::default() })
    }

    pub fn size(&self) -> (u16, u16) {
        sys::size().unwrap_or((80, 24))
    }

    pub fn draw(&mut self, s: Screen) {
        if self.prev.as_ref() == Some(&s) {
            return;
        }
        write_out(&s.render(self.prev.as_ref()));
        self.prev = Some(s);
    }

    /// The pixel size of a cell if the terminal draws Sixel, else None.
    /// `IKE_GRID_IMAGES=off` turns pictures off, `=sixel` skips the question.
    pub fn graphics(&mut self) -> Option<(u16, u16)> {
        let forced = std::env::var("IKE_GRID_IMAGES").unwrap_or_default();
        if forced == "off" {
            return None;
        }
        // Cell size, then device attributes: every terminal answers the last.
        write_out("\x1b[16t\x1b[c");
        let mut reply = Vec::new();
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_millis(500) && device_attributes(&reply).is_none() {
            reply.extend(sys::read(Duration::from_millis(50)));
        }
        let sixel = forced == "sixel" || device_attributes(&reply).is_some_and(|a| a.contains(&4));
        sixel.then(|| cell_size(&reply).unwrap_or((10, 20)))
    }

    /// Next key, waiting at most `timeout`.
    pub fn key(&mut self, timeout: Duration) -> Option<Key> {
        if self.pending.is_empty() {
            let bytes = sys::read(timeout);
            self.pending.extend(parse_keys(&bytes));
        }
        self.pending.pop_front()
    }

    /// Give the terminal back (to run an external editor), then take it again.
    pub fn suspend<T>(&mut self, f: impl FnOnce() -> T) -> T {
        write_out(LEAVE_SEQ);
        sys::raw_off();
        let r = f();
        let _ = sys::raw_on();
        write_out(ENTER_SEQ);
        self.prev = None;
        r
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        restore();
    }
}

fn restore() {
    write_out(LEAVE_SEQ);
    sys::raw_off();
}

fn write_out(s: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(s.as_bytes());
    let _ = o.flush();
}

#[cfg(unix)]
mod sys {
    use std::os::raw::{c_int, c_short, c_ulong, c_void};
    use std::sync::Mutex;
    use std::time::Duration;

    /// Opaque `struct termios`; larger than any platform's (Linux 60, macOS 72 bytes).
    #[derive(Clone, Copy)]
    #[repr(C, align(8))]
    struct Termios([u8; 256]);

    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: c_short,
        revents: c_short,
    }

    #[repr(C)]
    #[derive(Default)]
    struct WinSize {
        row: u16,
        col: u16,
        xpix: u16,
        ypix: u16,
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    type NFds = c_ulong;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    type NFds = std::os::raw::c_uint;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    const TIOCGWINSZ: c_ulong = 0x5413;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const TIOCGWINSZ: c_ulong = 0x40087468; // macOS and the BSDs

    unsafe extern "C" {
        fn tcgetattr(fd: c_int, t: *mut Termios) -> c_int;
        fn tcsetattr(fd: c_int, action: c_int, t: *const Termios) -> c_int;
        fn cfmakeraw(t: *mut Termios);
        fn poll(fds: *mut PollFd, n: NFds, timeout: c_int) -> c_int;
        fn ioctl(fd: c_int, req: c_ulong, ...) -> c_int;
        #[link_name = "read"]
        fn c_read(fd: c_int, buf: *mut c_void, n: usize) -> isize;
    }

    static SAVED: Mutex<Option<Termios>> = Mutex::new(None);

    pub fn raw_on() -> Result<(), String> {
        let mut t = Termios([0; 256]);
        if unsafe { tcgetattr(0, &mut t) } != 0 {
            return Err("stdin is not a terminal".into());
        }
        let orig = t;
        unsafe { cfmakeraw(&mut t) };
        if unsafe { tcsetattr(0, 0, &t) } != 0 {
            return Err("tcsetattr failed".into());
        }
        let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
        if saved.is_none() {
            *saved = Some(orig);
        }
        Ok(())
    }

    pub fn raw_off() {
        let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(t) = saved {
            unsafe { tcsetattr(0, 0, &t) };
        }
    }

    pub fn size() -> Option<(u16, u16)> {
        let mut ws = WinSize::default();
        let ok = unsafe { ioctl(1, TIOCGWINSZ, &mut ws as *mut WinSize) } == 0;
        (ok && ws.col > 0 && ws.row > 0).then_some((ws.col, ws.row))
    }

    pub fn read(timeout: Duration) -> Vec<u8> {
        let mut fd = PollFd { fd: 0, events: 1, revents: 0 };
        let ready = unsafe { poll(&mut fd, 1, timeout.as_millis().min(i32::MAX as u128) as c_int) };
        if ready <= 0 {
            return Vec::new();
        }
        let mut buf = [0u8; 1024];
        let n = unsafe { c_read(0, buf.as_mut_ptr() as *mut c_void, buf.len()) };
        if n <= 0 { Vec::new() } else { buf[..n as usize].to_vec() }
    }
}

#[cfg(windows)]
mod sys {
    use std::os::raw::c_void;
    use std::sync::Mutex;
    use std::time::Duration;

    type Handle = *mut c_void;

    #[repr(C)]
    #[derive(Default)]
    struct Coord {
        x: i16,
        y: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct SmallRect {
        left: i16,
        top: i16,
        right: i16,
        bottom: i16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Csbi {
        size: Coord,
        cursor: Coord,
        attrs: u16,
        window: SmallRect,
        max: Coord,
    }
    /// INPUT_RECORD with the KEY_EVENT_RECORD arm of the union laid out flat.
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct InputRecord {
        event_type: u16,
        _pad: u16,
        key_down: i32,
        repeat: u16,
        vk: u16,
        scan: u16,
        ch: u16,
        ctrl_state: u32,
    }

    const STD_INPUT: u32 = -10i32 as u32;
    const STD_OUTPUT: u32 = -11i32 as u32;
    const KEY_EVENT: u16 = 1;

    unsafe extern "system" {
        fn GetStdHandle(n: u32) -> Handle;
        fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: Handle, mode: u32) -> i32;
        fn GetConsoleScreenBufferInfo(h: Handle, info: *mut Csbi) -> i32;
        fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
        fn ReadConsoleInputW(h: Handle, buf: *mut InputRecord, n: u32, read: *mut u32) -> i32;
        fn SetConsoleOutputCP(cp: u32) -> i32;
    }

    static SAVED: Mutex<Option<(u32, u32)>> = Mutex::new(None);

    pub fn raw_on() -> Result<(), String> {
        unsafe {
            let (hin, hout) = (GetStdHandle(STD_INPUT), GetStdHandle(STD_OUTPUT));
            let (mut min, mut mout) = (0u32, 0u32);
            if GetConsoleMode(hin, &mut min) == 0 || GetConsoleMode(hout, &mut mout) == 0 {
                return Err("not a console".into());
            }
            // input: no line buffering/echo/ctrl-c processing; VT sequences for special keys
            let rin = (min & !(0x0001 | 0x0002 | 0x0004 | 0x0010)) | 0x0200;
            // output: process VT sequences, no auto CR on LF
            let rout = mout | 0x0004 | 0x0008;
            if SetConsoleMode(hin, rin) == 0 || SetConsoleMode(hout, rout) == 0 {
                return Err("this console does not support VT sequences".into());
            }
            SetConsoleOutputCP(65001);
            let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
            if saved.is_none() {
                *saved = Some((min, mout));
            }
        }
        Ok(())
    }

    pub fn raw_off() {
        let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((min, mout)) = saved {
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT), min);
                SetConsoleMode(GetStdHandle(STD_OUTPUT), mout);
            }
        }
    }

    pub fn size() -> Option<(u16, u16)> {
        let mut info = Csbi::default();
        let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT), &mut info) } != 0;
        let w = info.window.right - info.window.left + 1;
        let h = info.window.bottom - info.window.top + 1;
        (ok && w > 0 && h > 0).then_some((w as u16, h as u16))
    }

    pub fn read(timeout: Duration) -> Vec<u8> {
        let hin = unsafe { GetStdHandle(STD_INPUT) };
        if unsafe { WaitForSingleObject(hin, timeout.as_millis().min(u32::MAX as u128 - 1) as u32) } != 0 {
            return Vec::new();
        }
        let mut recs = [InputRecord::default(); 64];
        let mut n = 0u32;
        if unsafe { ReadConsoleInputW(hin, recs.as_mut_ptr(), recs.len() as u32, &mut n) } == 0 {
            return Vec::new();
        }
        let units: Vec<u16> = recs[..n as usize]
            .iter()
            .filter(|r| r.event_type == KEY_EVENT && r.key_down != 0 && r.ch != 0)
            .flat_map(|r| std::iter::repeat_n(r.ch, r.repeat.max(1) as usize))
            .collect();
        String::from_utf16_lossy(&units).into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sequences() {
        assert_eq!(parse_keys(b"\x1b"), vec![Key::Esc]);
        assert_eq!(parse_keys(b"\x1bj"), vec![Key::Esc, Key::Char('j')]);
        assert_eq!(parse_keys(b"\x1b[A\x1b[1;2B\x1b[Z\x1b[3~"), vec![Key::Up, Key::ShiftDown, Key::BackTab, Key::Delete]);
        assert_eq!(parse_keys(b"\x1bOC"), vec![Key::Right]);
        assert_eq!(parse_keys("aé\r\x7f\x17".as_bytes()), vec![
            Key::Char('a'),
            Key::Char('é'),
            Key::Enter,
            Key::Backspace,
            Key::Ctrl('w')
        ]);
    }

    #[test]
    fn key_names_round_trip() {
        for k in [Key::Char('j'), Key::Char(' '), Key::Ctrl('z'), Key::ShiftUp, Key::BackTab, Key::Delete, Key::Enter] {
            assert_eq!(Key::from_name(&k.name()), Some(k), "{}", k.name());
        }
        assert_eq!(Key::from_name("<C-w>"), Some(Key::Ctrl('w')));
        assert_eq!(Key::from_name("bogus"), None);
    }

    #[test]
    fn reads_terminal_replies() {
        let r = b"\x1b[6;20;10t\x1b[?61;4;6;22c";
        assert_eq!(cell_size(r), Some((10, 20)));
        assert!(device_attributes(r).unwrap().contains(&4));
        assert!(!device_attributes(b"\x1b[?1;2c").unwrap().contains(&4));
        assert_eq!(device_attributes(b""), None);
    }

    #[test]
    fn pictures_are_resent_only_when_needed() {
        let mut a = Screen::new(10, 4);
        a.images.push(Image { area: Rect::new(0, 0, 4, 2), sixel: "PIC".into() });
        a.links.push((0, 3, 2, "file:///x".into()));
        assert!(a.render(None).contains("\x1b[1;1HPIC") && a.render(None).contains("\x1b]8;;file:///x"));
        let mut below = a.clone();
        below.put(0, 3, "hi", Style::new(), 10);
        assert!(!below.render(Some(&a)).contains("PIC"), "typing below leaves the picture");
        let mut over = a.clone();
        over.put(5, 1, "hi", Style::new(), 10);
        assert!(over.render(Some(&a)).contains("PIC"), "a rewritten row redraws it");
        let mut moved = a.clone();
        moved.links[0].1 = 2;
        assert!(moved.render(Some(&a)).contains("PIC"), "moved links rewrite rows, so the picture goes again");
        let gone = Screen::new(10, 4);
        assert!(gone.render(Some(&a)).contains("\x1b[2J"), "a removed picture is cleared");
    }

    #[test]
    fn render_diffs_rows() {
        let mut a = Screen::new(5, 2);
        a.put(0, 0, "hi", Style::new(), 5);
        let mut b = a.clone();
        b.put(0, 1, "yo", Style::new().bold(), 5);
        let out = b.render(Some(&a));
        assert!(out.contains("\x1b[2;1H") && !out.contains("\x1b[1;1H"), "{out:?}");
    }
}
