//! Full-screen grid in the terminal it was started from. Keyboard-only; colours
//! come from the terminal's own palette so light and dark themes both read.
//!
//! Longer text (detail, questions, the whole item as JSON) is edited in the
//! user's own editor: the grid hands the terminal over, waits for the editor to
//! exit, reads the file back and takes the terminal again.

use crate::assets;
use crate::editor::{EdEvent, Editor, VMode};
use crate::guide;
use crate::history::{self, History};
use crate::json::Json;
use crate::keys::{self, Action, Bindings};
use crate::store::{
    parse_line, questions_from_text, questions_to_text, quadrant_name, Item, Res, Source, Store, WriteLock,
    QUADRANTS,
};
use crate::term::{self, CursorShape, Image, Key, Rect, Screen, Style, Term};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const INBOX: usize = 0;

/// What an external edit is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Detail,
    Questions,
    /// The whole item as JSON.
    Item,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Field::Detail => "detail",
            Field::Questions => "questions",
            Field::Item => "item",
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Field::Detail => "md",
            Field::Questions => "txt",
            Field::Item => "json",
        }
    }
    fn text(self, i: &Item) -> String {
        match self {
            Field::Detail => i.detail.clone(),
            Field::Questions if i.questions.is_empty() => "Q: \nA: ".into(),
            Field::Questions => questions_to_text(&i.questions),
            Field::Item => i.to_json().pretty(),
        }
    }
}

/// A pending hand-off to the external editor.
#[derive(Debug, Clone, PartialEq)]
pub struct Ext {
    pub id: u32,
    pub field: Field,
    /// Text to open the editor with.
    pub text: String,
    /// The item's text before editing: unchanged output means nothing to do.
    pub orig: String,
}

impl Ext {
    pub fn file_name(&self) -> String {
        format!("ike-grid-{}-{}.{}", self.id, self.field.name(), self.field.ext())
    }
}

pub enum Mode {
    Normal,
    /// One-line vim input at the bottom: new item (`editing` = None) or title edit.
    Input { ed: Editor, editing: Option<u32> },
    Search,
    Command(String),
    /// Edited JSON did not parse: offer to edit it again.
    Retry { ext: Ext, err: String },
    Help(Help),
    Keys { sel: usize, capture: bool },
    Task(TaskView),
}

#[derive(Default)]
pub struct Help {
    pub scroll: usize,
    /// Some while typing a search.
    pub input: Option<String>,
    pub query: String,
    pub note: String,
}

pub struct App {
    pub path: PathBuf,
    pub folder: String,
    pub store: Store,
    mtime: Option<SystemTime>,
    /// 0 = inbox, 1-4 = quadrant.
    pub list: usize,
    cursor: [usize; 5],
    pub search: String,
    pub mode: Mode,
    /// None = automatic: shown while the selected task has assets.
    pub preview: Option<bool>,
    /// Cell size in pixels when the terminal draws pictures.
    pub graphics: Option<(u16, u16)>,
    /// Assets to hand to the OS viewer; the run loop does it.
    pub to_open: Vec<String>,
    thumbs: HashMap<(PathBuf, usize, usize, Option<SystemTime>), Result<Arc<str>, String>>,
    pub keys: Bindings,
    pub history: History,
    status: Option<(String, Instant)>,
    /// Set when an edit should go to the external editor; the run loop does it.
    pub external: Option<Ext>,
    pub quit: bool,
}

fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn quad_color(q: usize) -> u8 {
    match q {
        1 => term::RED,
        2 => term::BLUE,
        3 => term::YELLOW,
        4 => term::MAGENTA,
        _ => term::CYAN,
    }
}

fn list_of(list: usize) -> Option<u8> {
    (list != INBOX).then_some(list as u8)
}

/// The full-screen task view (Space): everything about one task, plus a
/// comment box. Typing goes into the box, so OS dictation works there too.
/// The box holds the task's one draft comment; Enter is a new line.
#[derive(Debug, Default, Clone)]
pub struct TaskView {
    pub id: u32,
    pub input: Vec<char>,
    pub cursor: usize,
    pub scroll: usize,
    /// Width of the comment box at the last draw, for Up / Down.
    pub width: usize,
}

/// The comment box's visual rows: (start index, length) per row, wrapping
/// at `w` and at new lines, plus the cursor's (row, column).
fn box_rows(input: &[char], cursor: usize, w: usize) -> (Vec<(usize, usize)>, (usize, usize)) {
    let mut rows = Vec::new();
    let mut start = 0;
    for (n, &c) in input.iter().enumerate() {
        if c == '\n' {
            rows.push((start, n - start));
            start = n + 1;
        } else if n - start == w {
            rows.push((start, w));
            start = n;
        }
    }
    rows.push((start, input.len() - start));
    // The cursor is on the last row that starts at or before it.
    let r = rows.iter().rposition(|&(st, _)| st <= cursor).unwrap_or(0);
    (rows.clone(), (r, cursor - rows[r].0))
}

/// Parse an edited task. The id and archive state cannot change.
fn item_from_edit(text: &str, old: &Item) -> Res<Item> {
    let v = Json::parse(text)?;
    if !matches!(v, Json::Obj(_)) {
        return Err("expected one JSON object".into());
    }
    for k in ["quadrant", "suggest"] {
        match v.get(k) {
            None | Some(Json::Null) => {}
            Some(q) if q.as_u64().is_some_and(|q| (1..=4).contains(&q)) => {}
            Some(_) => return Err(format!("\"{k}\" must be null or 1-4")),
        }
    }
    let mut obj = v.clone();
    if let Json::Obj(kv) = &mut obj {
        kv.retain(|(k, _)| k != "id");
        kv.push(("id".into(), Json::num(old.id)));
    }
    let mut item = Item::from_json(&obj)?;
    item.title = item.title.trim().to_string();
    if item.title.is_empty() {
        return Err("\"title\" is empty".into());
    }
    item.detail = item.detail.trim_end().to_string();
    item.archived_at = old.archived_at;
    Ok(item)
}

impl App {
    pub fn new(path: PathBuf, folder: String, keys: Bindings) -> Res<App> {
        let store = Store::load(&path)?;
        let session = path.with_file_name(crate::store::SESSION);
        let (history, left) = History::new(Some(session));
        // Drafts a crashed session left behind become comments now.
        let recovered = history::commit_drafts(&path, &left)?;
        let store = if recovered > 0 { Store::load(&path)? } else { store };
        history.save();
        let mut app = App {
            mtime: mtime(&path),
            path,
            folder,
            store,
            list: INBOX,
            cursor: [0; 5],
            search: String::new(),
            mode: Mode::Normal,
            preview: None,
            graphics: None,
            to_open: Vec::new(),
            thumbs: HashMap::new(),
            keys,
            history,
            status: None,
            external: None,
            quit: false,
        };
        if !app.list_visible(INBOX) {
            app.list = 1;
        }
        let help = app.keys.keys_for(Action::Help).first().map(|k| k.name()).unwrap_or(":help".into());
        app.flash(format!("{help} for keys and help"));
        if recovered > 0 {
            app.flash(format!("saved {recovered} comment draft(s) left by the last session"));
        }
        Ok(app)
    }

    pub fn flash(&mut self, msg: impl Into<String>) {
        self.status = Some((msg.into(), Instant::now()));
    }

    /// Pick up writes from other processes (an agent running `ike-grid add`).
    pub fn reload_if_changed(&mut self) {
        let m = mtime(&self.path);
        if m == self.mtime {
            return;
        }
        if let Ok(s) = Store::load(&self.path) {
            let before = self.store.in_list(None).len();
            self.store = s;
            self.mtime = m;
            let after = self.store.in_list(None).len();
            if after > before {
                self.flash(format!("{} new in inbox", after - before));
            }
            self.clamp();
        }
    }

    /// Take the write lock and load the latest file, so the change applies
    /// on top of whatever an agent wrote meanwhile.
    fn lock_and_reload(&mut self) -> Option<WriteLock> {
        let lock = match WriteLock::take(&self.path) {
            Ok(l) => l,
            Err(e) => {
                self.flash(format!("not saved: {e}"));
                return None;
            }
        };
        match Store::load(&self.path) {
            Ok(s) => {
                self.store = s;
                self.mtime = mtime(&self.path);
                Some(lock)
            }
            Err(e) => {
                self.flash(format!("not saved: {e}"));
                None
            }
        }
    }

    /// Apply a change and record it for undo.
    fn mutate(&mut self, f: impl FnOnce(&mut Store)) {
        self.change(f);
    }

    /// `mutate`, returning whether anything changed.
    fn change(&mut self, f: impl FnOnce(&mut Store)) -> bool {
        let Some(_lock) = self.lock_and_reload() else { return false };
        let before = self.store.clone();
        f(&mut self.store);
        let step = history::diff(&before, &self.store);
        if step.is_empty() {
            self.clamp();
            return false;
        }
        self.history.record(step);
        self.persist();
        true
    }

    fn persist(&mut self) {
        match self.store.save(&self.path) {
            Ok(()) => self.mtime = mtime(&self.path),
            Err(e) => self.flash(format!("save failed: {e}")),
        }
        self.clamp();
    }

    /// Step back (`undo`) or forward through this session's changes. Only the
    /// tasks a step touched are restored; others' changes stay.
    fn undo(&mut self, undo: bool) {
        let Some(_lock) = self.lock_and_reload() else { return };
        let h = &mut self.history;
        let (from, to) = if undo { (&mut h.undo, &mut h.redo) } else { (&mut h.redo, &mut h.undo) };
        let Some(step) = from.pop() else {
            self.flash(if undo { "nothing to undo (start of the session)" } else { "nothing to redo" });
            return;
        };
        let inverse = history::apply(&mut self.store, &step);
        to.push(inverse);
        self.history.save();
        self.persist();
        let left = self.history.undo.len();
        self.flash(if undo { format!("undone ({left} more)") } else { format!("redone ({left} to undo)") });
    }

    fn matches(&self, i: &Item) -> bool {
        if self.search.is_empty() {
            return true;
        }
        let s = self.search.to_lowercase();
        i.title.to_lowercase().contains(&s) || i.detail.to_lowercase().contains(&s)
    }

    pub fn visible(&self, list: usize) -> Vec<&Item> {
        self.store.in_list(list_of(list)).into_iter().filter(|i| self.matches(i)).collect()
    }

    fn list_visible(&self, list: usize) -> bool {
        list != INBOX || !self.visible(INBOX).is_empty()
    }

    fn clamp(&mut self) {
        if !self.list_visible(self.list) {
            self.list = 1;
        }
        for p in 0..5 {
            let n = self.visible(p).len();
            self.cursor[p] = self.cursor[p].min(n.saturating_sub(1));
        }
    }

    pub fn selected(&self) -> Option<u32> {
        self.visible(self.list).get(self.cursor[self.list]).map(|i| i.id)
    }

    fn focus_list(&mut self, list: usize) {
        if self.list_visible(list) {
            self.list = list;
        }
    }

    fn move_cursor(&mut self, delta: i32) {
        let n = self.visible(self.list).len() as i32;
        let c = self.cursor[self.list] as i32 + delta;
        if c < 0 {
            let up = match self.list {
                3 => 1,
                4 => 2,
                1 | 2 => INBOX,
                p => p,
            };
            if up != self.list && self.list_visible(up) {
                self.list = up;
                self.cursor[up] = self.visible(up).len().saturating_sub(1);
            }
        } else if c >= n {
            let down = match self.list {
                INBOX => 1,
                1 => 3,
                2 => 4,
                p => p,
            };
            if down != self.list {
                self.list = down;
                self.cursor[down] = 0;
            }
        } else {
            self.cursor[self.list] = c as usize;
        }
    }

    fn move_within(&mut self, delta: i32) {
        let n = self.visible(self.list).len();
        let c = self.cursor[self.list] as i32 + delta;
        self.cursor[self.list] = c.clamp(0, n.saturating_sub(1) as i32) as usize;
    }

    fn cycle(&mut self, dir: i32) {
        let mut p = self.list as i32;
        for _ in 0..5 {
            p = (p + dir).rem_euclid(5);
            if self.list_visible(p as usize) {
                self.list = p as usize;
                return;
            }
        }
    }

    fn file(&mut self, q: Option<u8>) {
        let Some(id) = self.selected() else { return };
        self.mutate(|s| s.set_quadrant(id, q));
        self.flash(format!("→ {}", q.map(quadrant_name).unwrap_or("Inbox")));
    }

    // ---------- external editor

    fn edit_external(&mut self, field: Field) {
        let Some(item) = self.selected().and_then(|id| self.store.find(id)) else {
            self.flash("no item selected");
            return;
        };
        let text = field.text(item);
        self.external = Some(Ext { id: item.id, field, orig: text.clone(), text });
    }

    /// Result of the external editor run for `ext`.
    pub fn external_done(&mut self, ext: Ext, res: Result<String, String>) {
        let text = match res {
            Ok(t) => t,
            Err(e) => {
                self.flash(e);
                return;
            }
        };
        let text = text.trim_end_matches(['\n', '\r']).to_string();
        if text == ext.orig.trim_end_matches(['\n', '\r']) {
            self.flash("no changes");
            return;
        }
        self.reload_if_changed();
        let Some(old) = self.store.find(ext.id).cloned() else {
            self.flash(format!("#{} was deleted meanwhile; edit not saved", ext.id));
            return;
        };
        let id = ext.id;
        match ext.field {
            Field::Detail => self.mutate(|s| {
                if let Some(i) = s.find_mut(id) {
                    i.detail = text.trim_end().to_string();
                }
            }),
            Field::Questions => {
                let qs = questions_from_text(&text);
                self.mutate(|s| {
                    if let Some(i) = s.find_mut(id) {
                        i.questions = qs;
                    }
                });
            }
            Field::Item => match item_from_edit(&text, &old) {
                Ok(new) => self.mutate(|s| {
                    let target = new.quadrant;
                    if let Some(i) = s.find_mut(id) {
                        *i = Item { quadrant: old.quadrant, ..new };
                    }
                    if target != old.quadrant {
                        s.set_quadrant(id, target);
                    }
                }),
                Err(err) => {
                    self.mode = Mode::Retry { ext: Ext { text, ..ext }, err };
                    return;
                }
            },
        }
        self.flash(format!("#{id} {} saved", ext.field.name()));
    }

    // ---------- keys

    pub fn on_key(&mut self, k: Key) {
        let typing = matches!(self.mode, Mode::Input { .. } | Mode::Task(_));
        if k == Key::Ctrl('c') && !typing {
            self.quit = true;
            return;
        }
        match &mut self.mode {
            Mode::Help(_) => self.help_key(k),
            Mode::Keys { .. } => self.keys_key(k),
            Mode::Task(_) => self.task_key(k),
            Mode::Retry { ext, .. } => match k {
                Key::Enter | Key::Char('e') => {
                    self.external = Some(ext.clone());
                    self.mode = Mode::Normal;
                }
                Key::Esc | Key::Char('q') => {
                    self.mode = Mode::Normal;
                    self.flash("edit discarded");
                }
                _ => {}
            },
            Mode::Search => match k {
                Key::Esc => {
                    self.search.clear();
                    self.mode = Mode::Normal;
                    self.clamp();
                }
                Key::Enter => self.mode = Mode::Normal,
                Key::Backspace => {
                    self.search.pop();
                    self.clamp();
                }
                Key::Char(c) => {
                    self.search.push(c);
                    self.clamp();
                }
                _ => {}
            },
            Mode::Command(buf) => match k {
                Key::Esc => self.mode = Mode::Normal,
                Key::Backspace => {
                    if buf.pop().is_none() {
                        self.mode = Mode::Normal;
                    }
                }
                Key::Char(c) => buf.push(c),
                Key::Enter => {
                    let cmd = buf.trim().to_string();
                    self.mode = Mode::Normal;
                    self.run_command(&cmd);
                }
                _ => {}
            },
            Mode::Input { ed, editing } => {
                let ev = ed.key(k);
                let editing = *editing;
                match ev {
                    EdEvent::Submit | EdEvent::Save | EdEvent::SaveQuit => {
                        let line = ed.text();
                        self.mode = Mode::Normal;
                        self.submit(&line, editing);
                    }
                    EdEvent::Cancel | EdEvent::Quit | EdEvent::ForceQuit => self.mode = Mode::Normal,
                    EdEvent::None => {}
                }
            }
            Mode::Normal => self.grid_key(k),
        }
    }

    fn help_key(&mut self, k: Key) {
        let lines = self.help_lines();
        let is_help = self.keys.action(k) == Some(Action::Help);
        let Mode::Help(h) = &mut self.mode else { return };
        h.note.clear();
        let max = lines.len().saturating_sub(1);
        let jump = |h: &mut Help, dir: i32| match find_line(&lines, &h.query, h.scroll, dir) {
            Some(i) => h.scroll = i,
            None => h.note = format!("not found: {}", h.query),
        };
        if let Some(input) = &mut h.input {
            match k {
                Key::Esc => h.input = None,
                Key::Enter => {
                    h.query = h.input.take().unwrap_or_default();
                    jump(h, 0);
                }
                Key::Backspace => {
                    if input.pop().is_none() {
                        h.input = None;
                    }
                }
                Key::Char(c) => input.push(c),
                _ => {}
            }
            return;
        }
        match k {
            Key::Esc if !h.query.is_empty() => h.query.clear(),
            Key::Esc | Key::Char('q') | Key::Char('?') => self.mode = Mode::Normal,
            _ if is_help => self.mode = Mode::Normal,
            Key::Char('j') | Key::Down | Key::Enter => h.scroll = (h.scroll + 1).min(max),
            Key::Char('k') | Key::Up => h.scroll = h.scroll.saturating_sub(1),
            Key::Ctrl('d') | Key::PageDown | Key::Char(' ') => h.scroll = (h.scroll + 10).min(max),
            Key::Ctrl('u') | Key::PageUp => h.scroll = h.scroll.saturating_sub(10),
            Key::Char('g') | Key::Home => h.scroll = 0,
            Key::Char('G') | Key::End => h.scroll = max,
            Key::Char('/') => h.input = Some(String::new()),
            Key::Char('n') => jump(h, 1),
            Key::Char('N') => jump(h, -1),
            _ => {}
        }
    }

    /// Keys in the task view: typing goes to the comment box (the task's
    /// draft). Enter is a new line; Esc keeps the draft and closes.
    fn task_key(&mut self, k: Key) {
        if k == Key::Ctrl('o') {
            let Mode::Task(v) = &self.mode else { return };
            self.open_assets(v.id);
            return;
        }
        let Mode::Task(v) = &mut self.mode else { return };
        let ins = |v: &mut TaskView, c: char| {
            v.input.insert(v.cursor, c);
            v.cursor += 1;
        };
        match k {
            Key::Esc | Key::Ctrl('c') => {
                let (id, text): (u32, String) = (v.id, v.input.iter().collect());
                self.mode = Mode::Normal;
                let had = self.history.draft(id).is_some();
                self.history.set_draft(id, &text);
                match (had, text.trim().is_empty()) {
                    (_, false) => self.flash("draft kept; it becomes a comment when you quit the grid"),
                    (true, true) => self.flash("draft removed"),
                    (false, true) => {}
                }
            }
            Key::Enter => ins(v, '\n'),
            Key::Char(c) => ins(v, c),
            Key::Tab => ins(v, ' '),
            Key::Backspace if v.cursor > 0 => {
                v.cursor -= 1;
                v.input.remove(v.cursor);
            }
            Key::Delete if v.cursor < v.input.len() => {
                v.input.remove(v.cursor);
            }
            Key::Ctrl('w') => {
                let mut c = v.cursor;
                while c > 0 && v.input[c - 1].is_whitespace() {
                    c -= 1;
                }
                while c > 0 && !v.input[c - 1].is_whitespace() {
                    c -= 1;
                }
                v.input.drain(c..v.cursor);
                v.cursor = c;
            }
            Key::Ctrl('u') => {
                let start = v.input[..v.cursor].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1);
                v.input.drain(start..v.cursor);
                v.cursor = start;
            }
            Key::Left => v.cursor = v.cursor.saturating_sub(1),
            Key::Right => v.cursor = (v.cursor + 1).min(v.input.len()),
            Key::Home | Key::Ctrl('a') => {
                v.cursor = v.input[..v.cursor].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1);
            }
            Key::End | Key::Ctrl('e') => {
                v.cursor = v.input[v.cursor..].iter().position(|&c| c == '\n').map_or(v.input.len(), |p| v.cursor + p);
            }
            // Up / Down move between the box's lines; past its edge they scroll the task.
            Key::Up | Key::Down => {
                let (rows, (r, col)) = box_rows(&v.input, v.cursor, v.width.max(1));
                let up = k == Key::Up;
                if (up && r == 0) || (!up && r + 1 >= rows.len()) {
                    v.scroll = if up { v.scroll.saturating_sub(1) } else { v.scroll + 1 };
                } else {
                    let (start, len) = rows[if up { r - 1 } else { r + 1 }];
                    v.cursor = start + col.min(len);
                }
            }
            Key::PageUp => v.scroll = v.scroll.saturating_sub(10),
            Key::PageDown => v.scroll += 10,
            _ => {}
        }
    }

    fn run_command(&mut self, cmd: &str) {
        match cmd {
            "q" | "q!" | "qa" | "qa!" | "quit" | "wq" | "x" | "wqa" | "xa" => self.quit = true,
            "w" => self.flash("saved (the grid saves as you go)"),
            "keys" | "map" | "bind" => self.mode = Mode::Keys { sel: 0, capture: false },
            "help" | "h" => self.mode = Mode::Help(Help::default()),
            "" => {}
            _ => self.flash(format!("not a command: {cmd}  (:q :keys :help)")),
        }
    }

    fn keys_key(&mut self, k: Key) {
        let Mode::Keys { sel, capture } = &mut self.mode else { return };
        let action = keys::ALL[*sel];
        if *capture {
            *capture = false;
            if matches!(k, Key::Esc | Key::Ctrl('c')) {
                return;
            }
            let old = self.keys.action(k);
            self.keys.bind(k, action);
            let note = match old {
                Some(o) if o != action => format!(" (was {})", o.name()),
                _ => String::new(),
            };
            self.save_keys(format!("{} → {}{note}", k.name(), action.name()));
            return;
        }
        match k {
            Key::Char('j') | Key::Down => *sel = (*sel + 1).min(keys::ALL.len() - 1),
            Key::Char('k') | Key::Up => *sel = sel.saturating_sub(1),
            Key::Char('g') => *sel = 0,
            Key::Char('G') => *sel = keys::ALL.len() - 1,
            Key::Enter | Key::Char('a') => *capture = true,
            Key::Char('x') | Key::Delete | Key::Backspace => {
                self.keys.clear(action);
                self.save_keys(format!("{} has no keys now", action.name()));
            }
            Key::Char('r') => {
                self.keys.reset(action);
                self.save_keys(format!("{} reset", action.name()));
            }
            Key::Esc | Key::Char('q') => self.mode = Mode::Normal,
            _ => {}
        }
    }

    fn save_keys(&mut self, what: String) {
        match self.keys.save() {
            Ok(p) => self.flash(format!("{what} · saved to {}", p.display())),
            Err(e) => self.flash(format!("{what} · not saved: {e}")),
        }
    }

    fn submit(&mut self, line: &str, editing: Option<u32>) {
        let Some(p) = parse_line(line) else { return };
        match editing {
            Some(id) => self.mutate(|s| s.set_title(id, p)),
            None => {
                // New items go to the inbox unless the line says `!N`.
                let q = p.quadrant;
                let mut added = None;
                self.mutate(|s| added = s.add(p, Source::Human));
                if added.is_none() {
                    self.flash("already in the grid");
                } else {
                    self.focus_list(q.map(|q| q as usize).unwrap_or(INBOX));
                    self.cursor[self.list] = self.visible(self.list).len().saturating_sub(1);
                }
            }
        }
    }

    fn grid_key(&mut self, k: Key) {
        if k == Key::Esc {
            if !self.search.is_empty() {
                self.search.clear();
                self.clamp();
            }
            return;
        }
        let Some(action) = self.keys.action(k) else { return };
        let sel = self.selected();
        match action {
            Action::Quit => self.quit = true,
            Action::Help => self.mode = Mode::Help(Help::default()),
            Action::Search => self.mode = Mode::Search,
            Action::Command => self.mode = Mode::Command(String::new()),
            Action::Undo => self.undo(true),
            Action::Redo => self.undo(false),
            Action::Lower | Action::Raise => {
                if let Some(id) = sel {
                    let dir = if action == Action::Lower { 1 } else { -1 };
                    self.mutate(|s| {
                        s.shift(id, dir);
                    });
                    self.move_within(dir);
                }
            }
            Action::MoveDown => self.move_cursor(1),
            Action::MoveUp => self.move_cursor(-1),
            Action::MoveLeft => match self.list {
                2 => self.focus_list(1),
                4 => self.focus_list(3),
                _ => {}
            },
            Action::MoveRight => match self.list {
                1 => self.focus_list(2),
                3 => self.focus_list(4),
                _ => {}
            },
            Action::NextBox => self.cycle(1),
            Action::PrevBox => self.cycle(-1),
            Action::Top => self.cursor[self.list] = 0,
            Action::Bottom => self.cursor[self.list] = self.visible(self.list).len().saturating_sub(1),
            Action::File1 => self.file(Some(1)),
            Action::File2 => self.file(Some(2)),
            Action::File3 => self.file(Some(3)),
            Action::File4 => self.file(Some(4)),
            Action::ToInbox => self.file(None),
            Action::Accept => {
                if let Some(id) = sel {
                    let mut answered = 0;
                    if self.change(|s| answered = s.approve(id)) {
                        if self.store.find(id).is_some_and(|i| i.quadrant == Some(4)) {
                            self.flash("yes → agent later, as suggested (3 does it instead)");
                            return;
                        }
                        let yes = if answered > 0 { format!(", answered yes to {answered}") } else { String::new() };
                        self.flash(format!("yes → agent now{yes} (u undoes)"));
                    } else if self.store.find(id).is_some_and(|i| i.quadrant == Some(3)) {
                        // (Otherwise the save failed and said why.)
                        self.flash("already approved (in agent now)");
                    }
                }
            }
            Action::OpenAsset => {
                if let Some(id) = sel {
                    self.open_assets(id);
                }
            }
            Action::EditTitle => self.start_edit(),
            Action::New => self.mode = Mode::Input { ed: Editor::new("", true).insert_at_end(), editing: None },
            Action::Detail => self.edit_external(Field::Detail),
            Action::Questions => self.edit_external(Field::Questions),
            Action::EditItem => self.edit_external(Field::Item),
            Action::Preview => {
                let show = !self.preview_shown();
                // Back to automatic whenever that gives the same answer.
                self.preview = (show != self.selected_has_assets()).then_some(show);
            }
            Action::Archive => {
                if let Some(id) = sel {
                    if self.change(|s| {
                        s.archive(id);
                    }) {
                        self.flash("archived (u undoes)");
                    } else {
                        self.flash("that task is no longer on the grid");
                    }
                }
            }
            Action::Open => {
                if let Some(id) = sel {
                    let input: Vec<char> = self.history.draft(id).map(|d| d.text.chars().collect()).unwrap_or_default();
                    let cursor = input.len();
                    self.mode = Mode::Task(TaskView { id, input, cursor, ..Default::default() });
                }
            }
            Action::Delete => {
                if let Some(id) = sel {
                    self.mutate(|s| {
                        s.delete(id);
                    });
                    self.flash("deleted (u undoes)");
                }
            }
        }
    }

    fn open_assets(&mut self, id: u32) {
        let list = self.store.find(id).map(|i| i.assets.clone()).unwrap_or_default();
        if list.is_empty() {
            self.flash("this task has no assets");
            return;
        }
        self.to_open.extend(list.into_iter().take(8));
    }

    /// The folder the grid belongs to: asset paths are relative to it.
    fn root(&self) -> PathBuf {
        self.path.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default()
    }

    fn selected_has_assets(&self) -> bool {
        self.selected().and_then(|id| self.store.find(id)).is_some_and(|i| !i.assets.is_empty())
    }

    fn preview_shown(&self) -> bool {
        self.preview.unwrap_or_else(|| self.selected_has_assets())
    }

    /// The task's assets that can be pictured (at most 4, side by side).
    fn pictures(&self, id: u32) -> Vec<String> {
        if self.graphics.is_none() {
            return Vec::new();
        }
        let all = self.store.find(id).map(|i| i.assets.as_slice()).unwrap_or(&[]);
        all.iter().filter(|a| assets::has_preview(a)).take(4).cloned().collect()
    }

    fn draw_pictures(&mut self, scr: &mut Screen, area: Rect, list: &[String]) {
        let Some((cw, ch)) = self.graphics else { return };
        let each = area.w / list.len().max(1) as u16;
        if each < 3 || area.h < 2 {
            return;
        }
        for (n, a) in list.iter().enumerate() {
            let cell = Rect::new(area.x + each * n as u16, area.y, each - 1, area.h);
            let (w, h) = (cell.w as usize * cw as usize, cell.h as usize * ch as usize / 6 * 6);
            // `pictures` leaves network paths out, so none is touched here.
            let path = assets::resolve(&self.root(), a);
            let key = (path.clone(), w, h, mtime(&path));
            match self.thumbs.entry(key).or_insert_with(|| assets::thumbnail(&path, w, h).map(Arc::from)) {
                Ok(sixel) => scr.images.push(Image { area: cell, sixel: sixel.clone() }),
                Err(e) => {
                    let msg = format!("{a}: {e}");
                    scr.put(cell.x, cell.y, &msg, Style::new().dim(), cell.w);
                }
            }
        }
    }

    /// Make the asset rows among `lines` (drawn from `inner`'s top) clickable.
    fn link_assets(&self, scr: &mut Screen, id: u32, inner: Rect, lines: &[(String, Style)]) {
        let Some(i) = self.store.find(id) else { return };
        for (n, (l, _)) in lines.iter().take(inner.h as usize).enumerate() {
            if let Some(a) = i.assets.iter().find(|a| *l == asset_line(a)) {
                let len = (l.chars().count() as u16).min(inner.w);
                scr.links.push((inner.x, inner.y + n as u16, len, assets::uri(&self.root(), a)));
            }
        }
    }

    fn start_edit(&mut self) {
        let Some(item) = self.selected().and_then(|id| self.store.find(id)) else { return };
        self.mode = Mode::Input { ed: Editor::new(&item.title, true).insert_at_end(), editing: Some(item.id) };
    }

    /// End of the session: drafts become the human's comments.
    pub fn finish(&mut self) -> Res<usize> {
        let drafts = std::mem::take(&mut self.history.drafts);
        let n = history::commit_drafts(&self.path, &drafts)?;
        self.history.save();
        if let Ok(s) = Store::load(&self.path) {
            self.store = s;
        }
        Ok(n)
    }

    pub fn tick(&mut self) {
        self.reload_if_changed();
        if self.status.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(4)) {
            self.status = None;
        }
    }

    // ---------- rendering

    pub fn draw(&mut self, w: u16, h: u16) -> Screen {
        let mut scr = Screen::new(w, h);
        if w < 10 || h < 6 {
            scr.put(0, 0, "ike-grid: window too small", Style::new(), w);
            return scr;
        }
        if let Mode::Help(hp) = &self.mode {
            let lines = self.help_lines();
            draw_help(&mut scr, &lines, hp);
            return scr;
        }
        if matches!(self.mode, Mode::Task(_)) {
            self.draw_task(&mut scr);
            return scr;
        }
        let title = format!("Ike Grid · {}", self.folder);
        let tw = title.chars().count() as u16;
        scr.put(w.saturating_sub(tw) / 2, 0, &title, Style::new().bold(), w);

        let body = Rect::new(0, 1, w, h - 2);
        let inner = w.saturating_sub(2) as usize;
        let rows: usize = self.visible(INBOX).iter().map(|i| item_lines(i, inner, self.history.draft(i.id).is_some()).len()).sum();
        let inbox_h = if rows == 0 { 0 } else { (rows as u16).min((body.h / 3).max(6)) + 2 };
        let inbox_h = inbox_h.min(body.h);
        if inbox_h > 0 {
            self.draw_list(&mut scr, INBOX, Rect::new(0, body.y, w, inbox_h));
        }
        let rest = Rect::new(0, body.y + inbox_h, w, body.h - inbox_h);

        let shown = self.preview_shown();
        let preview_lines = if shown { self.preview_lines(inner) } else { Vec::new() };
        let pictures = if shown { self.selected().map(|id| self.pictures(id)).unwrap_or_default() } else { Vec::new() };
        let (pv_h, grid) = if shown {
            let want = (preview_lines.len() as u16 + 2).max(4);
            // A picture needs room: give the preview up to two thirds then.
            let (want, most) = if pictures.is_empty() { (want, rest.h / 2) } else { (want + 12, rest.h * 2 / 3) };
            let mut ph = want.min(most).max(4).min(rest.h);
            // Opened by itself, it must leave the four boxes on screen.
            if self.preview.is_none() {
                ph = ph.min(rest.h.saturating_sub(8));
                if ph < 4 {
                    ph = 0;
                }
            }
            if self.preview.is_some() && rest.h - ph < 8 {
                ph = rest.h; // too short for both: the preview takes it all
            }
            (ph, Rect::new(0, rest.y + ph, w, rest.h - ph))
        } else {
            (0, rest)
        };
        if pv_h > 0 {
            self.draw_preview(&mut scr, Rect::new(0, rest.y, w, pv_h), &preview_lines, &pictures);
        }
        if grid.h >= 4 {
            if grid.w >= 70 {
                let (hw, hh) = (grid.w / 2, grid.h / 2);
                for (n, r) in [
                    Rect::new(0, grid.y, hw, hh),
                    Rect::new(hw, grid.y, grid.w - hw, hh),
                    Rect::new(0, grid.y + hh, hw, grid.h - hh),
                    Rect::new(hw, grid.y + hh, grid.w - hw, grid.h - hh),
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_list(&mut scr, n + 1, r);
                }
            } else {
                let qh = grid.h / 4;
                for n in 0..4u16 {
                    let hgt = if n == 3 { grid.h - qh * 3 } else { qh };
                    self.draw_list(&mut scr, n as usize + 1, Rect::new(0, grid.y + qh * n, grid.w, hgt));
                }
            }
        }

        // bottom line
        let by = h - 1;
        let mut cursor = None;
        match &mut self.mode {
            Mode::Input { ed, editing } => {
                let hint = if editing.is_none() && ed.text().is_empty() { "new task …  !1-!4 files it" } else { "" };
                scr.put(0, by, "> ", Style::new().bold(), w);
                let shape = if ed.mode == VMode::Insert { CursorShape::Bar } else { CursorShape::Block };
                let mode = ed.status();
                let mw = mode.chars().count() as u16;
                let area = Rect::new(2, by, w.saturating_sub(4 + mw), 1);
                let c = ed.draw(&mut scr, area, Style::new(), true);
                if !hint.is_empty() {
                    scr.put(3, by, hint, Style::new().dim(), w.saturating_sub(3));
                }
                scr.put(w.saturating_sub(mw), by, &mode, Style::new().dim(), mw);
                cursor = match ed.mode {
                    VMode::Command(_) => Some((w.saturating_sub(1), by, CursorShape::Bar)),
                    _ => c.map(|(x, y)| (x, y, shape)),
                };
            }
            Mode::Search => {
                let n = scr.put(0, by, &format!("/{}", self.search), Style::new().bold(), w);
                cursor = Some((n, by, CursorShape::Bar));
            }
            Mode::Command(buf) => {
                let n = scr.put(0, by, &format!(":{buf}"), Style::new().bold(), w);
                cursor = Some((n, by, CursorShape::Bar));
            }
            Mode::Retry { err, .. } => {
                let msg = format!("invalid JSON: {err} · Enter edit again · Esc discard");
                scr.put(0, by, &msg, Style::new().fg(term::RED).bold(), w);
            }
            _ => {
                let mut x = 0;
                if !self.search.is_empty() {
                    x += scr.put(0, by, &format!("/{}  ", self.search), Style::new().dim(), w);
                }
                if let Some((msg, _)) = &self.status {
                    scr.put(x, by, msg, Style::new(), w - x);
                }
            }
        }
        if let Mode::Keys { sel, capture } = &self.mode {
            let (s, c) = (*sel, *capture);
            self.draw_keys(&mut scr, s, c);
            // Pictures and links would show through the dialog.
            scr.images.clear();
            scr.links.clear();
            cursor = None;
        }
        scr.cursor = cursor;
        scr
    }

    /// Everything about one task, wrapped to `w`: the task view and the preview.
    fn task_lines(&self, id: u32, w: usize, full: bool) -> Vec<(String, Style)> {
        let Some(i) = self.store.find(id) else {
            return vec![("this task was deleted".into(), Style::new().dim())];
        };
        let head = Style::new().bold();
        let mut out = Vec::new();
        if full {
            out.extend(wrap_text(&i.title, w).into_iter().map(|l| (l, head)));
            let place = match (i.quadrant, i.suggest) {
                (Some(q), _) => format!("#{} · {q} {}", i.id, quadrant_name(q)),
                (None, Some(q)) => format!("#{} · Inbox · suggested: {q} {}", i.id, quadrant_name(q)),
                (None, None) => format!("#{} · Inbox", i.id),
            };
            out.push((place, Style::new().dim()));
            out.push((String::new(), Style::new()));
            out.push(("DETAIL".into(), head));
        }
        if i.detail.trim().is_empty() {
            out.push(("no detail (d adds one)".into(), Style::new().dim()));
        } else {
            out.extend(wrap_text(&i.detail, w).into_iter().map(|l| (l, Style::new())));
        }
        if !i.assets.is_empty() {
            out.push((String::new(), Style::new()));
            if full {
                out.push(("ASSETS".into(), head));
            }
            out.extend(i.assets.iter().map(|a| (asset_line(a), Style::new().fg(term::CYAN))));
        }
        if !i.questions.is_empty() {
            out.push((String::new(), Style::new()));
            if full {
                out.push(("QUESTIONS".into(), head));
            }
            for q in &i.questions {
                for (n, l) in wrap_text(&format!("Q: {}", q.question), w).into_iter().enumerate() {
                    let st = if n == 0 { Style::new().fg(term::MAGENTA).bold() } else { Style::new().fg(term::MAGENTA) };
                    out.push((l, st));
                }
                if q.answer.trim().is_empty() {
                    let how = if crate::store::is_yes_no(&q.question) { "Enter in the grid = yes, q to answer" } else { "q to answer" };
                    out.push((format!("A: (unanswered — {how})"), Style::new().dim()));
                } else {
                    out.extend(wrap_text(&format!("A: {}", q.answer), w).into_iter().map(|l| (l, Style::new())));
                }
            }
        }
        if !i.comments.is_empty() || full || self.history.draft(i.id).is_some() {
            out.push((String::new(), Style::new()));
            if full {
                out.push(("COMMENTS".into(), head));
            }
            if i.comments.is_empty() {
                out.push(("none yet: type below; it is saved when you quit the grid".into(), Style::new().dim()));
            }
            for c in &i.comments {
                let who = match c.by {
                    Source::Human => "you",
                    Source::Agent => "agent",
                };
                let text = format!("{who} · {}: {}", crate::store::fmt_time(c.at), c.text);
                for (n, l) in wrap_text(&text, w).into_iter().enumerate() {
                    out.push((l, if n == 0 { Style::new().fg(term::GREEN) } else { Style::new() }));
                }
            }
            // In the task view the draft is in the box at the bottom.
            if let (false, Some(d)) = (full, self.history.draft(i.id)) {
                for l in wrap_text(&format!("you (draft): {}", d.text), w) {
                    out.push((l, Style::new().fg(term::GREEN).italic()));
                }
            }
        }
        out
    }

    fn preview_lines(&self, w: usize) -> Vec<(String, Style)> {
        match self.selected() {
            Some(id) => self.task_lines(id, w, false),
            None => vec![("no task selected".into(), Style::new().dim())],
        }
    }

    fn draw_task(&mut self, scr: &mut Screen) {
        let Mode::Task(v) = &self.mode else { return };
        let (w, h) = (scr.w, scr.h);
        let iw = w.saturating_sub(2).max(1) as usize;
        let (rows, (cur_row, cur_col)) = box_rows(&v.input, v.cursor, iw);
        // The box grows with the comment, up to half the screen.
        let in_rows = (rows.len() as u16).clamp(1, (h / 2).saturating_sub(2).max(1));
        let ih = in_rows + 2;
        let main = Rect::new(0, 0, w, h.saturating_sub(ih + 1));
        let id = v.id;
        let lines = self.task_lines(id, main.inner().w as usize, true);
        let pictures = self.pictures(id);
        // Pictures take the lower half of the task box.
        let pic_h = if pictures.is_empty() { 0 } else { main.inner().h / 2 };
        let view = (main.inner().h - pic_h) as usize;
        let scroll = v.scroll.min(lines.len().saturating_sub(view));
        let input = v.input.clone();
        if let Mode::Task(v) = &mut self.mode {
            v.scroll = scroll;
            v.width = iw;
        }
        let border = Style::new().fg(term::CYAN).bold();
        let more = if lines.len() > view { " PgUp PgDn scroll " } else { "" };
        draw_box(scr, main, &[(" Task ".into(), border)], Some((more.into(), Style::new().dim())), border, true);
        let inner = main.inner();
        for (n, (l, st)) in lines.iter().skip(scroll).take(view).enumerate() {
            scr.put(inner.x, inner.y + n as u16, l, *st, inner.w);
        }
        let text = Rect::new(inner.x, inner.y, inner.w, view as u16);
        self.link_assets(scr, id, text, &lines[scroll.min(lines.len())..]);
        if pic_h > 0 {
            self.draw_pictures(scr, Rect::new(inner.x, inner.y + view as u16, inner.w, pic_h), &pictures);
        }
        let ib = Rect::new(0, main.bottom(), w, ih);
        let title = [(" Comment ".to_string(), Style::new().fg(term::GREEN).bold())];
        let hint = (" Enter new line · Esc keeps it and closes ".to_string(), Style::new().dim());
        draw_box(scr, ib, &title, Some(hint), Style::new().fg(term::GREEN), false);
        let ii = ib.inner();
        // Show the rows around the cursor when the comment is longer than the box.
        let first = (cur_row + 1).saturating_sub(in_rows as usize);
        for (r, &(start, len)) in rows.iter().skip(first).take(in_rows as usize).enumerate() {
            let t: String = input[start..start + len].iter().collect();
            scr.put(ii.x, ii.y + r as u16, &t, Style::new(), ii.w);
        }
        if input.is_empty() {
            let hint = "type a note for the agent, or dictate (OS shortcut). Saved when you quit the grid";
            scr.put(ii.x, ii.y, hint, Style::new().dim(), ii.w);
        }
        scr.cursor = Some((ii.x + cur_col.min(iw) as u16, ii.y + (cur_row - first) as u16, CursorShape::Bar));
        if let Some((msg, _)) = &self.status {
            scr.put(0, h - 1, msg, Style::new(), w);
        }
    }

    fn draw_preview(&mut self, scr: &mut Screen, r: Rect, lines: &[(String, Style)], pictures: &[String]) {
        let label = self.selected().and_then(|id| self.store.find(id)).map(|i| (i.id, i.title.clone()));
        let title = match &label {
            Some((id, l)) => vec![
                (format!(" #{id} "), Style::new().fg(term::GREEN).bold()),
                (format!("{l} "), Style::new().dim()),
            ],
            None => vec![(" Preview ".into(), Style::new().fg(term::GREEN).bold())],
        };
        let open = if self.selected_has_assets() { "o open assets · " } else { "" };
        let hint = (format!(" {open}Space open · d detail · q questions "), Style::new().dim());
        draw_box(scr, r, &title, Some(hint), Style::new().fg(term::GREEN).dim(), false);
        let mut inner = r.inner();
        // The text comes first (up to half the box); pictures get the rest.
        let pic_h = if pictures.is_empty() {
            0
        } else {
            inner.h.saturating_sub((lines.len() as u16).min(inner.h / 2))
        };
        inner.h -= pic_h;
        for (n, (l, st)) in lines.iter().take(inner.h as usize).enumerate() {
            scr.put(inner.x, inner.y + n as u16, l, *st, inner.w);
        }
        if let Some(id) = self.selected() {
            self.link_assets(scr, id, inner, lines);
        }
        if pic_h > 0 {
            self.draw_pictures(scr, Rect::new(inner.x, inner.y + inner.h, inner.w, pic_h), pictures);
        }
        if lines.len() > inner.h as usize && inner.h > 0 {
            let y = inner.y + inner.h - 1;
            scr.fill(Rect::new(inner.x, y, inner.w, 1), Style::new());
            scr.links.retain(|l| l.1 != y);
            scr.put(inner.x, y, "… more: Space opens the whole task", Style::new().dim(), inner.w);
        }
    }

    fn draw_list(&self, scr: &mut Screen, list: usize, area: Rect) {
        let items = self.visible(list);
        let focused = self.list == list
            && matches!(self.mode, Mode::Normal | Mode::Input { .. } | Mode::Search | Mode::Command(_) | Mode::Retry { .. });
        let color = quad_color(list);
        let (name, desc) = if list == INBOX {
            ("Inbox".to_string(), "new".to_string())
        } else {
            let (id, n, d) = QUADRANTS[list - 1];
            (format!("{id} {n}"), d.to_string())
        };
        let open = items.len();
        let border = if focused { Style::new().fg(color).bold() } else { Style::new().fg(color).dim() };
        let title = vec![(format!(" {name} "), Style::new().fg(color).bold()), (format!("{desc} "), Style::new().dim())];
        draw_box(scr, area, &title, Some((format!(" {open} "), Style::new().fg(color))), border, focused);
        let inner = area.inner();
        if inner.h == 0 || inner.w == 0 {
            return;
        }
        if items.is_empty() {
            if !self.search.is_empty() {
                scr.put(inner.x + inner.w.saturating_sub(10) / 2, inner.y, "no matches", Style::new().dim(), inner.w);
            }
            return;
        }
        let blocks: Vec<Vec<Vec<(String, Style)>>> = items.iter().map(|i| item_lines(i, inner.w as usize, self.history.draft(i.id).is_some())).collect();
        // scroll so the selected block is fully visible
        let sel = self.cursor[list].min(blocks.len() - 1);
        let sel_end = blocks[..sel].iter().map(Vec::len).sum::<usize>() + blocks[sel].len();
        let offset = if focused { sel_end.saturating_sub(inner.h as usize) } else { 0 };
        let mut y = 0usize;
        for (n, b) in blocks.iter().enumerate() {
            for line in b {
                if y >= offset && y - offset < inner.h as usize {
                    let sy = inner.y + (y - offset) as u16;
                    let mut x = inner.x;
                    for (t, st) in line {
                        x += scr.put(x, sy, t, *st, inner.x + inner.w - x);
                    }
                    if focused && n == sel {
                        scr.restyle_row(inner.x, sy, inner.w, |s| s.rev());
                    }
                }
                y += 1;
            }
        }
    }

    /// The `?` screen: keyboard shortcuts first, then the guide, then the commands.
    pub fn help_lines(&self) -> Vec<(String, Style)> {
        let head = Style::new().bold();
        let mut out = vec![("KEYBOARD SHORTCUTS".to_string(), head)];
        let mut rows: Vec<(String, &str)> = HELP_ROWS
            .iter()
            .map(|(acts, desc)| (acts.iter().map(|a| self.keys.keys_label(*a)).collect::<Vec<_>>().join(" / "), *desc))
            .collect();
        rows.push(("Esc".into(), "clear the grid search"));
        rows.push(("C-c".into(), "quit"));
        let kw = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(10).min(22);
        out.extend(rows.into_iter().map(|(k, d)| (format!("  {k:<kw$}  {d}"), Style::new())));
        out.push(("  Title line (t, n): vim keys incl. text objects (ciw, da\", ci( …);".into(), Style::new().dim()));
        out.push(("  Enter saves, Esc then Esc cancels. Change grid keys with :keys.".into(), Style::new().dim()));
        out.push(("  Task view (Space): Enter new line, Esc keeps the draft; drafts become comments on quit.".into(), Style::new().dim()));
        out.push((String::new(), Style::new()));
        for l in guide::GUIDE.lines().chain(std::iter::once("")).chain(guide::USAGE.lines()) {
            let is_head = !l.is_empty() && !l.starts_with(' ') && l.chars().all(|c| !c.is_lowercase());
            let l = if l.starts_with("Usage:") { "COMMANDS (shell; for agents and scripts)\n".to_string() + l } else { l.to_string() };
            for part in l.split('\n') {
                out.push((part.to_string(), if is_head || part.starts_with("COMMANDS") { head } else { Style::new() }));
            }
        }
        out
    }

    fn draw_keys(&self, scr: &mut Screen, sel: usize, capture: bool) {
        let w = 76.min(scr.w);
        let h = (keys::ALL.len() as u16 + 4).min(scr.h);
        let r = Rect::new((scr.w - w) / 2, (scr.h - h) / 2, w, h);
        scr.fill(r, Style::new());
        let path = self.keys.path.as_ref().map(|p| p.display().to_string()).unwrap_or("(not saved)".into());
        draw_box(
            scr,
            r,
            &[(" Key bindings ".into(), Style::new().bold()), (format!("{path} "), Style::new().dim())],
            None,
            Style::new(),
            true,
        );
        let inner = r.inner();
        let list_h = inner.h.saturating_sub(1) as usize;
        let offset = (sel + 1).saturating_sub(list_h);
        for (n, a) in keys::ALL.iter().enumerate().skip(offset).take(list_h) {
            let y = inner.y + (n - offset) as u16;
            let line = format!(" {:<12} {:<14} {}", a.name(), self.keys.keys_label(*a), a.desc());
            scr.put(inner.x, y, &line, Style::new(), inner.w);
            if n == sel {
                scr.restyle_row(inner.x, y, inner.w, |s| s.rev());
            }
        }
        let foot = if capture {
            format!(" press the new key for {} (Esc cancels)", keys::ALL[sel].name())
        } else {
            " Enter add key · x clear · r reset · j k move · Esc close".into()
        };
        let st = if capture { Style::new().bold() } else { Style::new().dim() };
        scr.put(inner.x, inner.y + inner.h - 1, &foot, st, inner.w);
    }
}

/// Index of the next (`dir` 1) or previous (-1) line matching `q`, from `from`,
/// wrapping around. `from` itself counts when `dir` is 0.
fn find_line(lines: &[(String, Style)], q: &str, from: usize, dir: i32) -> Option<usize> {
    let q = q.to_lowercase();
    let hit = |i: usize| lines[i].0.to_lowercase().contains(&q);
    let n = lines.len();
    if q.is_empty() || n == 0 {
        return None;
    }
    let start = match dir {
        0 => 0,
        _ => 1,
    };
    (start..n + start).map(|k| if dir < 0 { (from + n * 2 - k) % n } else { (from + k) % n }).find(|&i| hit(i))
}

fn draw_help(scr: &mut Screen, lines: &[(String, Style)], h: &Help) {
    let r = Rect::new(0, 0, scr.w, scr.h);
    draw_box(scr, r, &[(" Help ".into(), Style::new().bold())], None, Style::new(), true);
    let inner = r.inner();
    let view = inner.h.saturating_sub(1) as usize;
    let q = h.query.to_lowercase();
    for (n, (l, st)) in lines.iter().skip(h.scroll).take(view).enumerate() {
        let y = inner.y + n as u16;
        scr.put(inner.x + 1, y, l, *st, inner.w.saturating_sub(1));
        if q.is_empty() {
            continue;
        }
        let low = l.to_lowercase();
        let mut start = 0;
        while let Some(p) = low[start..].find(&q) {
            let col = low[..start + p].chars().count() as u16;
            scr.restyle_row(inner.x + 1 + col, y, q.chars().count() as u16, |s| s.rev());
            start += p + q.len();
        }
    }
    let by = inner.y + inner.h - 1;
    let hits = if q.is_empty() { 0 } else { lines.iter().filter(|l| l.0.to_lowercase().contains(&q)).count() };
    let foot = match &h.input {
        Some(i) => format!("/{i}"),
        None if !h.note.is_empty() => h.note.clone(),
        None if !q.is_empty() => format!("/{}  {hits} matches · n / N next / previous · Esc clear", h.query),
        None => "j k scroll · / search · q close".into(),
    };
    scr.put(inner.x + 1, by, &foot, Style::new().dim(), inner.w.saturating_sub(1));
    if let Some(i) = &h.input {
        scr.cursor = Some((inner.x + 2 + i.chars().count() as u16, by, CursorShape::Bar));
    }
}

const HELP_ROWS: &[(&[Action], &str)] = &[
    (&[Action::MoveDown, Action::MoveUp], "move down / up (crosses boxes)"),
    (&[Action::MoveLeft, Action::MoveRight], "move left / right"),
    (&[Action::NextBox, Action::PrevBox], "next / previous box"),
    (&[Action::Top, Action::Bottom], "top / bottom of box"),
    (&[Action::File1, Action::File2, Action::File3, Action::File4], "file into a box"),
    (&[Action::ToInbox], "send back to inbox"),
    (&[Action::Accept], "yes, do this: approve into 3 agent now"),
    (&[Action::OpenAsset], "open the task's assets (C-o in the task view)"),
    (&[Action::Raise, Action::Lower], "raise / lower priority"),
    (&[Action::Open], "open the task full screen and comment on it"),
    (&[Action::Preview], "preview detail, questions and comments"),
    (&[Action::New], "new task (!1-!4 files it)"),
    (&[Action::EditTitle], "edit title"),
    (&[Action::Detail], "edit detail in your editor"),
    (&[Action::Questions], "answer / edit questions in your editor"),
    (&[Action::EditItem], "edit the whole task as JSON in your editor"),
    (&[Action::Archive], "archive: take the task off the grid"),
    (&[Action::Delete], "delete"),
    (&[Action::Undo, Action::Redo], "undo / redo (whole session)"),
    (&[Action::Search], "search titles and details"),
    (&[Action::Command], "command (:q quit, :keys rebind, :help)"),
    (&[Action::Help], "this help"),
    (&[Action::Quit], "quit (saved continuously)"),
];

fn draw_box(scr: &mut Screen, r: Rect, title: &[(String, Style)], right: Option<(String, Style)>, border: Style, thick: bool) {
    if r.w < 2 || r.h < 2 {
        return;
    }
    let (tl, tr, bl, br, hz, vt) = if thick { ('┏', '┓', '┗', '┛', '━', '┃') } else { ('╭', '╮', '╰', '╯', '─', '│') };
    let (x2, y2) = (r.x + r.w - 1, r.y + r.h - 1);
    for x in r.x + 1..x2 {
        scr.set(x, r.y, hz, border);
        scr.set(x, y2, hz, border);
    }
    for y in r.y + 1..y2 {
        scr.set(r.x, y, vt, border);
        scr.set(x2, y, vt, border);
    }
    scr.set(r.x, r.y, tl, border);
    scr.set(x2, r.y, tr, border);
    scr.set(r.x, y2, bl, border);
    scr.set(x2, y2, br, border);
    let right_w = right.as_ref().map(|(t, _)| t.chars().count() as u16).unwrap_or(0);
    let right_w = if right_w + 12 < r.w { right_w } else { 0 };
    let mut x = r.x + 1;
    let limit = x2.saturating_sub(right_w + 1);
    for (t, st) in title {
        if x >= limit {
            break;
        }
        x += scr.put(x, r.y, t, *st, limit - x);
    }
    if let Some((t, st)) = right {
        if right_w > 0 {
            scr.put(x2 - right_w, r.y, &t, st, right_w);
        }
    }
}

/// Word-wrap text to `w` columns, keeping its line breaks.
fn wrap_text(text: &str, w: usize) -> Vec<String> {
    let w = w.max(8);
    let mut out = Vec::new();
    for para in text.lines() {
        let mut cur = String::new();
        for word in wrap_words(para, w) {
            if !cur.is_empty() && cur.chars().count() + 1 + word.chars().count() > w {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(&word);
        }
        out.push(cur);
    }
    out
}

/// How an asset is listed in the preview and the task view.
fn asset_line(a: &str) -> String {
    format!("▣ {a}")
}

/// An item as wrapped lines of styled spans: `Q:` prefix, text indented under it,
/// then markers (≡ detail, ?N open questions, ✎N comments) and the agent's suggestion.
pub fn item_lines(i: &Item, width: usize, draft: bool) -> Vec<Vec<(String, Style)>> {
    let prefix = ("•".to_string(), Style::new().fg(term::CYAN).bold());
    let text_style = Style::new();
    let indent = 2;
    let mut lines: Vec<Vec<(String, Style)>> =
        wrap_text(&i.title, width.saturating_sub(indent)).into_iter().map(|l| vec![(l, text_style)]).collect();
    if lines.is_empty() {
        lines.push(vec![(String::new(), text_style)]);
    }

    let mut tags: Vec<(String, Style)> = Vec::new();
    if i.detail.trim().lines().count() > 1 {
        tags.push(("≡".into(), Style::new().dim()));
    }
    if !i.assets.is_empty() {
        tags.push((format!("▣{}", i.assets.len()), Style::new().fg(term::CYAN)));
    }
    if !i.questions.is_empty() {
        let open = i.open_questions();
        tags.push(if open > 0 {
            (format!("?{open}"), Style::new().fg(term::MAGENTA).bold())
        } else {
            ("?✓".into(), Style::new().dim())
        });
    }
    if !i.comments.is_empty() {
        tags.push((format!("✎{}", i.comments.len()), Style::new().fg(term::GREEN)));
    }
    if draft {
        tags.push(("✎ draft".into(), Style::new().fg(term::GREEN).italic()));
    }
    if let Some(q) = i.suggest {
        tags.push((format!("→ {q} {}?", quadrant_name(q)), Style::new().fg(quad_color(q as usize)).italic()));
    }
    for tag in tags {
        let last = lines.last_mut().unwrap();
        let used: usize = last.iter().map(|s| s.0.chars().count()).sum();
        if indent + used + 1 + tag.0.chars().count() <= width {
            last.push((" ".into(), Style::new()));
            last.push(tag);
        } else {
            lines.push(vec![tag]);
        }
    }
    // One line of context under every title, cut to fit.
    if !i.summary().is_empty() {
        let room = width.saturating_sub(indent).max(1);
        let mut s: String = i.summary().chars().take(room).collect();
        if i.summary().chars().count() > room {
            s.pop();
            s.push('…');
        }
        lines.push(vec![(s, Style::new().dim())]);
    }
    lines
        .into_iter()
        .enumerate()
        .map(|(n, mut spans)| {
            let lead = if n == 0 { vec![prefix.clone(), (" ".into(), Style::new())] } else { vec![("  ".into(), Style::new())] };
            spans.splice(0..0, lead);
            spans
        })
        .collect()
}

/// Words, with any word longer than `max` split into chunks.
fn wrap_words(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for w in text.split_whitespace() {
        let chars: Vec<char> = w.chars().collect();
        for chunk in chars.chunks(max.max(1)) {
            out.push(chunk.iter().collect());
        }
    }
    out
}

/// Lock file so `ike-grid wait` / `open` can tell a session is open.
pub struct Lock(PathBuf);

impl Lock {
    pub fn take(path: PathBuf) -> Lock {
        let l = Lock(path);
        l.beat();
        l
    }
    pub fn beat(&self) {
        let _ = std::fs::write(&self.0, std::process::id().to_string());
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(&path)
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{name}{e}"))))
        .find(|p| p.is_file())
}

/// `$VISUAL`, `$EDITOR`, else vim / nvim / vi on PATH (plus Git for Windows'
/// vim), else notepad on Windows. Returns program and leading arguments.
fn editor_command() -> Option<(String, Vec<String>)> {
    for var in ["VISUAL", "EDITOR"] {
        if let Ok(v) = std::env::var(var) {
            let v = v.trim();
            if v.is_empty() {
                continue;
            }
            // A path with spaces (C:\Program Files\...\vim.exe) is one program.
            if Path::new(v).is_file() {
                return Some((v.to_string(), Vec::new()));
            }
            let mut parts = v.split_whitespace().map(str::to_string);
            let prog = parts.next()?;
            return Some((prog, parts.collect()));
        }
    }
    for name in ["vim", "nvim", "vi"] {
        if let Some(p) = on_path(name) {
            return Some((p.display().to_string(), Vec::new()));
        }
    }
    if cfg!(windows) {
        for p in [r"C:\Program Files\Git\usr\bin\vim.exe", r"C:\Program Files (x86)\Git\usr\bin\vim.exe"] {
            if Path::new(p).is_file() {
                return Some((p.to_string(), Vec::new()));
            }
        }
        return Some(("notepad".into(), Vec::new()));
    }
    None
}

/// Run the editor on `ext.text` in a temp file; returns the saved text.
fn external_edit(ext: &Ext) -> Result<String, String> {
    let (prog, args) = editor_command().ok_or("no editor found: set $EDITOR (e.g. export EDITOR=vim)")?;
    let file = std::env::temp_dir().join(format!("{}-{}", std::process::id(), ext.file_name()));
    std::fs::write(&file, format!("{}\n", ext.text)).map_err(|e| format!("temp file: {e}"))?;
    let status = std::process::Command::new(&prog).args(&args).arg(&file).status();
    let out = match status {
        Ok(s) if s.success() => std::fs::read_to_string(&file).map_err(|e| e.to_string()),
        Ok(_) => Err(format!("{prog} exited with an error; nothing saved")),
        Err(e) => Err(format!("could not run {prog}: {e}")),
    };
    let _ = std::fs::remove_file(&file);
    out
}

pub fn run(path: PathBuf, lock: PathBuf, folder: String) -> Res<Store> {
    let (keys, errs) = Bindings::load(keys::rc_path());
    let mut app = App::new(path, folder, keys)?;
    if let Some(e) = errs.first() {
        app.flash(e.clone());
    }
    let lock = Lock::take(lock);
    let mut term = Term::new()?;
    app.graphics = term.graphics();
    let mut last_beat = Instant::now();
    loop {
        let (w, h) = term.size();
        let scr = app.draw(w, h);
        term.draw(scr);
        if app.quit {
            break;
        }
        match term.key(Duration::from_millis(250)) {
            Some(k) => app.on_key(k),
            None => app.tick(),
        }
        for a in std::mem::take(&mut app.to_open) {
            match assets::open(&app.root(), &a) {
                Ok(()) => app.flash(format!("opened {a}")),
                Err(e) => app.flash(e),
            }
        }
        if let Some(ext) = app.external.take() {
            lock.beat();
            let res = term.suspend(|| external_edit(&ext));
            app.external_done(ext, res);
        }
        if last_beat.elapsed() > Duration::from_secs(2) {
            lock.beat();
            last_beat = Instant::now();
        }
    }
    drop(term);
    // Before the lock goes, so `open` / `wait` see the comments.
    app.finish()?;
    drop(lock);
    Ok(app.store)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ike-grid-tui-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Store::path_in(&d)
    }

    fn app(path: &Path) -> App {
        App::new(path.to_path_buf(), "demo".into(), Bindings::default()).unwrap()
    }

    fn typ(app: &mut App, s: &str) {
        for c in s.chars() {
            app.on_key(match c {
                '\x1b' => Key::Esc,
                '\n' => Key::Enter,
                c => Key::Char(c),
            });
        }
    }

    fn screen(app: &mut App, w: u16, h: u16) -> String {
        app.draw(w, h).text()
    }

    fn agent_add(path: &Path, line: &str) -> u32 {
        let mut s = Store::load(path).unwrap();
        let id = s.add(parse_line(line).unwrap(), Source::Agent).unwrap();
        s.save(path).unwrap();
        id
    }

    fn disk(path: &Path) -> Store {
        Store::load(path).unwrap()
    }

    /// Simulate the run loop's hand-off: the "editor" turns the text into `out`.
    fn edit_with(app: &mut App, out: &str) {
        let ext = app.external.take().expect("an editor hand-off");
        app.external_done(ext, Ok(format!("{out}\n")));
    }

    #[test]
    fn triage_flow_files_inbox_tasks() {
        let path = tmp("triage");
        agent_add(&path, "which db? !2");
        agent_add(&path, "fix crash !1");
        let mut app = app(&path);
        assert_eq!(app.list, INBOX);
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("Inbox") && s.contains("• which db?") && s.contains("→ 2 me later?"), "{s}");
        app.on_key(Key::Char('2')); // file → me later
        app.on_key(Key::Enter); // yes, do this → agent now
        let d = disk(&path);
        assert_eq!(d.items.iter().find(|i| i.title == "which db?").unwrap().quadrant, Some(2));
        assert_eq!(d.items.iter().find(|i| i.title == "fix crash").unwrap().quadrant, Some(3));
        assert_eq!(app.list, 1, "inbox empties, focus moves to the grid");
        assert!(!screen(&mut app, 100, 30).contains("Inbox"), "empty inbox is hidden");
    }

    #[test]
    fn enter_means_yes_do_this() {
        let path = tmp("approve");
        let id = agent_add(&path, "Skip the WebKit login test in CI? !1");
        let mut s = Store::load(&path).unwrap();
        s.find_mut(id).unwrap().questions =
            questions_from_text("Q: OK to open an issue for it?\nA:\n\nQ: Which runner?\nA:\n\nQ: Should I tag it?\nA: no");
        s.save(&path).unwrap();
        let mut app = app(&path);
        app.on_key(Key::Enter);
        let i = disk(&path).find(id).cloned().unwrap();
        assert_eq!((i.quadrant, i.suggest), (Some(3), None), "suggested me now, but yes means do it");
        let answers: Vec<&str> = i.questions.iter().map(|q| q.answer.as_str()).collect();
        assert_eq!(answers, ["yes", "", "no"], "only unanswered yes/no questions");
        typ(&mut app, "u");
        let i = disk(&path).find(id).cloned().unwrap();
        assert_eq!((i.quadrant, i.open_questions()), (None, 2), "one undo takes both back");
        let drop = agent_add(&path, "Write old-format notes? !4");
        app.reload_if_changed();
        app.focus_list(INBOX);
        typ(&mut app, "G");
        assert_eq!(app.selected(), Some(drop));
        app.on_key(Key::Enter);
        assert_eq!(disk(&path).find(drop).unwrap().quadrant, Some(4), "a suggested agent later stays there");
    }

    #[test]
    fn every_task_shows_its_one_line_context_and_assets() {
        let path = tmp("assets");
        let id = agent_add(&path, "Use the new hero image?");
        let mut s = Store::load(&path).unwrap();
        let i = s.find_mut(id).unwrap();
        i.detail = "Replaces the dark banner on the landing page.\nsecond line".into();
        i.assets = vec!["art/hero v2.png".into(), "https://x.test/clip".into()];
        s.save(&path).unwrap();
        let mut app = app(&path);
        let scr = app.draw(100, 40);
        let text = scr.text();
        assert!(text.contains("Replaces the dark banner on the landing page.") && text.contains("▣2"), "{text}");
        assert!(text.contains("▣ art/hero v2.png"), "preview opens by itself for assets:\n{text}");
        assert!(scr.links.iter().any(|l| l.3.ends_with("/art/hero%20v2.png")), "{:?}", scr.links);
        assert!(scr.images.is_empty(), "no pictures unless the terminal draws them");
        typ(&mut app, "o");
        assert_eq!(app.to_open, ["art/hero v2.png", "https://x.test/clip"]);
        app.to_open.clear();
        typ(&mut app, " o");
        assert!(app.to_open.is_empty(), "o types in the comment box");
        app.on_key(Key::Ctrl('o'));
        assert_eq!(app.to_open.len(), 2);
        typ(&mut app, "\x1b");
        for (w, h) in [(80, 24), (120, 30), (100, 40)] {
            let s = screen(&mut app, w, h);
            for name in ["1 me now", "2 me later", "3 agent now", "4 agent later"] {
                assert!(s.contains(name), "{w}x{h}, {name}:\n{s}");
            }
        }
        typ(&mut app, "v");
        assert!(!screen(&mut app, 100, 40).contains("▣ art"), "v hides the preview");
        typ(&mut app, "v");
        assert!(app.preview.is_none(), "and a second v goes back to automatic");
    }

    #[test]
    fn external_add_is_not_clobbered() {
        let path = tmp("clobber");
        agent_add(&path, "first !1");
        let mut app = app(&path);
        std::thread::sleep(Duration::from_millis(20));
        agent_add(&path, "second?");
        app.on_key(Key::Char('1')); // must reload before saving
        assert_eq!(disk(&path).items.len(), 2);
    }

    #[test]
    fn undo_and_redo_the_whole_session() {
        let path = tmp("undo");
        agent_add(&path, "a");
        let mut app = app(&path);
        typ(&mut app, "2"); // file a
        typ(&mut app, "nb\n"); // new task b
        typ(&mut app, "t\x1bciwB\x1b\n"); // rename b → B
        assert_eq!(app.history.undo.len(), 3);
        std::thread::sleep(Duration::from_millis(20));
        agent_add(&path, "from agent"); // not part of the session's history
        let session = std::fs::read_to_string(path.with_file_name("session.json")).unwrap();
        assert!(session.contains("\"undo\"") && session.contains("\"title\": \"b\""), "{session}");

        typ(&mut app, "uuu");
        let d = disk(&path);
        assert_eq!(d.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), vec!["a", "from agent"]);
        assert_eq!(d.items[0].quadrant, None, "back to the start of the session");
        typ(&mut app, "u");
        assert!(app.status.as_ref().unwrap().0.contains("start of the session"));

        app.on_key(Key::Ctrl('r'));
        app.on_key(Key::Ctrl('r'));
        let d = disk(&path);
        assert!(d.items.iter().any(|i| i.title == "b") && d.find(1).unwrap().quadrant == Some(2));
        assert!(d.items.iter().any(|i| i.title == "from agent"), "redo keeps the agent's task too");
        typ(&mut app, "u");
        typ(&mut app, "x"); // a new change clears the redo list
        app.on_key(Key::Ctrl('r'));
        assert!(app.status.as_ref().unwrap().0.contains("nothing to redo"));
    }

    #[test]
    fn new_task_lands_in_inbox_and_reorders() {
        let path = tmp("new");
        let mut app = app(&path);
        assert_eq!(app.list, 1);
        typ(&mut app, "none\n");
        typ(&mut app, "ntwo\n");
        let texts = |app: &App| app.visible(INBOX).iter().map(|i| i.title.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&app), vec!["one", "two"]);
        assert_eq!(app.list, INBOX, "focus follows the new task");
        app.on_key(Key::Char('K')); // raise "two"
        assert_eq!(texts(&app), vec!["two", "one"]);
        typ(&mut app, "nfiled !4\n");
        assert_eq!(app.visible(4).len(), 1, "!4 files directly");
    }

    #[test]
    fn a_archives_t_edits_title() {
        let path = tmp("archive");
        let id = agent_add(&path, "fix the login bug");
        let mut app = app(&path);
        typ(&mut app, "t\x1bbbciwsignup\x1b\n");
        assert_eq!(disk(&path).items[0].title, "fix the signup bug");
        typ(&mut app, "t\x1bdd\x1b"); // Esc in normal mode cancels
        assert_eq!(disk(&path).items[0].title, "fix the signup bug");
        typ(&mut app, "a");
        let d = disk(&path);
        assert!(d.items.is_empty() && d.is_archived(id), "off the grid, into the archive");
        assert!(!screen(&mut app, 100, 30).contains("signup"));
        typ(&mut app, "u");
        assert_eq!(disk(&path).items.len(), 1, "undo brings it back");
    }

    #[test]
    fn space_keeps_one_draft_until_the_session_ends() {
        let path = tmp("comment");
        let id = agent_add(&path, "add caching !1");
        let mut s = Store::load(&path).unwrap();
        s.find_mut(id).unwrap().detail = "src/users.rs:get_user".into();
        s.find_mut(id).unwrap().questions = questions_from_text("Q: TTL?\nA: 5 min");
        s.save(&path).unwrap();
        let mut app = app(&path);
        typ(&mut app, " ");
        assert!(matches!(app.mode, Mode::Task(_)));
        let scr = screen(&mut app, 100, 30);
        for want in ["add caching", "suggested: 1 me now", "DETAIL", "src/users.rs:get_user", "Q: TTL?", "A: 5 min", "COMMENTS", "Comment"] {
            assert!(scr.contains(want), "{want}:\n{scr}");
        }
        // Enter is a new line; every key types, even grid keys
        typ(&mut app, "use a global cache\nand q x a 1");
        app.on_key(Key::Ctrl('w'));
        typ(&mut app, "2");
        assert!(matches!(app.mode, Mode::Task(_)), "Enter does not close");
        let scr = screen(&mut app, 100, 30);
        assert!(scr.contains("│use a global cache") && scr.contains("│and q x a 2"), "two lines in the box:\n{scr}");
        typ(&mut app, "\x1b");
        assert!(matches!(app.mode, Mode::Normal), "Esc closes");
        assert!(disk(&path).find(id).unwrap().comments.is_empty(), "not a comment until the session ends");
        assert!(screen(&mut app, 100, 30).contains("✎ draft"));
        let session = std::fs::read_to_string(path.with_file_name("session.json")).unwrap();
        assert!(session.contains("use a global cache\\nand q x a 2"), "{session}");

        // Space again: the draft is back in the box, at the bottom; still one draft
        typ(&mut app, " ");
        let scr = screen(&mut app, 100, 30);
        assert!(scr.lines().rev().take(5).any(|l| l.contains("and q x a 2")), "draft in the box:\n{scr}");
        typ(&mut app, " ok\x1b");
        assert_eq!(app.history.drafts.len(), 1);

        let before = crate::store::now();
        app.finish().unwrap();
        let c = disk(&path).find(id).unwrap().comments.clone();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].text, "use a global cache\nand q x a 2 ok");
        assert_eq!(c[0].by, Source::Human);
        assert!(c[0].at >= before.saturating_sub(5), "time-stamped");
        assert!(app.history.drafts.is_empty());
    }

    #[test]
    fn emptying_a_draft_removes_it_and_crash_drafts_are_recovered() {
        let path = tmp("draft");
        let id = agent_add(&path, "t");
        let mut app = app(&path);
        typ(&mut app, " hi\x1b");
        typ(&mut app, " ");
        app.on_key(Key::Ctrl('u'));
        typ(&mut app, "\x1b");
        assert!(app.history.drafts.is_empty());
        typ(&mut app, " left behind\x1b");
        drop(app); // a crash: finish() never runs
        let app2 = self::app(&path);
        assert_eq!(disk(&path).find(id).unwrap().comments[0].text, "left behind");
        assert!(app2.status.as_ref().unwrap().0.contains("draft"));
    }

    #[test]
    fn undo_keeps_what_an_agent_changed() {
        let path = tmp("undo-agent");
        let a = agent_add(&path, "a");
        let b = agent_add(&path, "b");
        let mut app = app(&path);
        typ(&mut app, "2"); // file a
        std::thread::sleep(Duration::from_millis(20));
        let mut s = Store::load(&path).unwrap();
        s.comment(a, "agent: on it", Source::Agent);
        s.find_mut(b).unwrap().detail = "agent detail".into();
        s.save(&path).unwrap();
        typ(&mut app, "u");
        let d = disk(&path);
        assert_eq!(d.find(a).unwrap().quadrant, None, "our filing undone");
        assert_eq!(d.find(a).unwrap().comments.len(), 1, "agent's comment kept");
        assert_eq!(d.find(b).unwrap().detail, "agent detail", "agent's edit kept");
    }

    #[test]
    fn detail_and_questions_go_to_the_editor() {
        let path = tmp("ext");
        let id = agent_add(&path, "add caching !1");
        let mut app = app(&path);
        typ(&mut app, "d");
        assert_eq!(app.external.as_ref().unwrap().field, Field::Detail);
        assert!(app.external.as_ref().unwrap().file_name().ends_with(".md"));
        edit_with(&mut app, "Cache user lookups.\nTTL 5 minutes.");
        let d = disk(&path);
        assert_eq!(d.find(id).unwrap().detail, "Cache user lookups.\nTTL 5 minutes.");
        assert_eq!(d.find(id).unwrap().title, "add caching", "other fields untouched");

        typ(&mut app, "q");
        assert_eq!(app.external.as_ref().unwrap().text, "Q: \nA: ", "empty questions get a template");
        edit_with(&mut app, "Q: per user?\nA: yes\n\nQ: TTL?\nA:");
        let q = disk(&path).find(id).unwrap().questions.clone();
        assert_eq!((q.len(), q[0].answer.as_str(), q[1].answer.as_str()), (2, "yes", ""));
        let s = screen(&mut app, 100, 30);
        assert!(s.contains("≡") && s.contains("?1"), "{s}");

        // unchanged, or the editor failed (:cq): nothing written
        let before = mtime(&path);
        std::thread::sleep(Duration::from_millis(20));
        typ(&mut app, "d");
        let ext = app.external.take().unwrap();
        let orig = ext.text.clone();
        app.external_done(ext, Ok(orig));
        typ(&mut app, "d");
        let ext = app.external.take().unwrap();
        app.external_done(ext, Err("vim exited with an error; nothing saved".into()));
        assert_eq!(mtime(&path), before);
    }

    #[test]
    fn e_edits_whole_task_as_json() {
        let path = tmp("json");
        let id = agent_add(&path, "a");
        let mut app = app(&path);
        typ(&mut app, "e");
        let text = app.external.as_ref().unwrap().text.clone();
        assert!(text.contains("\"title\": \"a\"") && text.contains("\"comments\": []"), "{text}");
        let edited = text
            .replace("\"title\": \"a\"", "\"title\": \"renamed\"")
            .replace("\"quadrant\": null", "\"quadrant\": 2")
            .replace(&format!("\"id\": {id}"), "\"id\": 999");
        edit_with(&mut app, &edited);
        let i = disk(&path).find(id).cloned().expect("id cannot change");
        assert_eq!((i.title.as_str(), i.quadrant), ("renamed", Some(2)));

        // broken JSON → retry prompt, Enter reopens with the broken text
        app.focus_list(2);
        typ(&mut app, "e");
        edit_with(&mut app, "{ \"title\": oops }");
        assert!(matches!(app.mode, Mode::Retry { .. }));
        assert!(screen(&mut app, 100, 30).contains("invalid JSON"));
        app.on_key(Key::Enter);
        assert_eq!(app.external.as_ref().unwrap().text, "{ \"title\": oops }");
        edit_with(&mut app, "{\"title\": \"\"}");
        assert!(matches!(&app.mode, Mode::Retry { err, .. } if err.contains("title")));
        app.on_key(Key::Esc);
        assert!(matches!(app.mode, Mode::Normal));
        assert_eq!(disk(&path).find(id).unwrap().title, "renamed");
    }

    #[test]
    fn preview_shows_detail_questions_comments() {
        let path = tmp("preview");
        let id = agent_add(&path, "a !1");
        let mut s = Store::load(&path).unwrap();
        s.find_mut(id).unwrap().detail = "Some longer description.".into();
        s.find_mut(id).unwrap().questions = questions_from_text("Q: why?\nA: because");
        s.comment(id, "noted", Source::Human);
        s.save(&path).unwrap();
        let mut app = app(&path);
        typ(&mut app, " pending\x1bv");
        let s = screen(&mut app, 100, 40);
        for want in ["Some longer description.", "Q: why?", "A: because", "you · ", "noted", "you (draft): pending", "1 me now "] {
            assert!(s.contains(want), "{want}:\n{s}");
        }
        let short = screen(&mut app, 80, 14);
        assert!(short.contains("Some longer") && !short.contains("me later"), "grid hides when short:\n{short}");
    }

    #[test]
    fn help_shows_keys_then_guide_and_searches() {
        let path = tmp("help");
        let mut app = app(&path);
        typ(&mut app, "?");
        let s = screen(&mut app, 100, 40);
        let keys_at = s.find("KEYBOARD SHORTCUTS").unwrap();
        assert!(s.find("HOW IT WORKS").is_none_or(|g| g > keys_at), "keys come first:\n{s}");
        typ(&mut app, "/succinct\n");
        let s = screen(&mut app, 100, 40);
        assert!(s.contains("matches"), "{s}");
        assert!(s.lines().nth(1).unwrap().to_lowercase().contains("succinct"), "jumped to the match:\n{s}");
        typ(&mut app, "/agent\nn");
        assert_ne!(s, screen(&mut app, 100, 40), "n moves to the next match");
        typ(&mut app, "x");
        assert!(!app.quit && matches!(app.mode, Mode::Help(_)), "keys inside help do not act");
        typ(&mut app, "\x1b\x1b");
        assert!(matches!(app.mode, Mode::Normal));
    }

    #[test]
    fn rebinding_keys_in_app_writes_rc() {
        let path = tmp("keys");
        let rc = path.with_file_name("test.ike-gridrc");
        let mut s = Store::default();
        s.add(parse_line("a !1").unwrap(), Source::Human);
        s.save(&path).unwrap();
        let (b, _) = Bindings::load(Some(rc.clone()));
        let mut app = App::new(path.clone(), "demo".into(), b).unwrap();
        typ(&mut app, ":keys\n");
        let row = keys::ALL.iter().position(|a| *a == Action::Archive).unwrap();
        for _ in 0..row {
            app.on_key(Key::Down);
        }
        typ(&mut app, "\nX"); // Enter, then press X → bound to archive
        assert!(std::fs::read_to_string(&rc).unwrap().contains("bind X archive"));
        typ(&mut app, "\x1bX");
        assert!(disk(&path).items.is_empty());
    }

    #[test]
    fn long_tasks_wrap_inside_a_quadrant() {
        let path = tmp("wrap");
        let mut s = Store::default();
        s.add(parse_line("Fix the flaky login end-to-end test that times out in auth.spec.ts on WebKit !1").unwrap(), Source::Human);
        s.add(parse_line("Should the agent suggestion fit on the last wrapped line? !2").unwrap(), Source::Agent);
        s.save(&path).unwrap();
        let mut app = app(&path);
        let screen = screen(&mut app, 100, 30);
        for word in ["Fix the flaky", "auth.spec.ts", "WebKit", "me later?"] {
            assert!(screen.contains(word), "{word} cut off:\n{screen}");
        }
        let lines = item_lines(app.store.find(1).unwrap(), 30, false);
        assert!(lines.len() >= 3);
        assert!(lines.iter().all(|l| l.iter().map(|s| s.0.chars().count()).sum::<usize>() <= 30), "{lines:?}");
    }

    #[test]
    fn quit_paths() {
        let path = tmp("quit");
        for keys in [":q\n", "Q"] {
            let mut a = app(&path);
            typ(&mut a, keys);
            assert!(a.quit, "{keys}");
        }
        let mut b = app(&path);
        b.on_key(Key::Ctrl('c'));
        assert!(b.quit);
    }

    #[test]
    fn narrow_terminal_stacks_quadrants() {
        let path = tmp("narrow");
        let mut app = app(&path);
        let s = screen(&mut app, 50, 30);
        for n in ["1 me now", "2 me later", "3 agent now", "4 agent later", "you do it", "not done"] {
            assert!(s.contains(n), "{n} missing:\n{s}");
        }
    }
}
