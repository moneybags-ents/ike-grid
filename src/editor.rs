//! A small vim: normal / insert / command-line modes over a text buffer. Used for
//! the one-line inputs (new item, title). Longer text goes to the real editor.
//!
//! Normal: h j k l w b e W B E 0 ^ $ gg G (counts work), i a I A o O, x X s S
//! r<c> J D C, d/c/y + motion or text object (iw aw iW aW i" a" i' a' i( a( ib
//! i[ i{ iB i< …), dd cc yy, p P, u Ctrl-R, ZZ ZQ, : commands.
//! Insert: text, Enter, Backspace, Del, arrows, Ctrl-W, Ctrl-U, Esc.
//! Commands: :w :q :q! :wq :x.

use crate::term::{Key, Rect, Screen, Style};

#[derive(Debug, Clone, PartialEq)]
pub enum VMode {
    Normal,
    Insert,
    Command(String),
}

/// What the editor asks its owner to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdEvent {
    None,
    Save,
    Quit,
    ForceQuit,
    SaveQuit,
    /// Single-line mode: Enter.
    Submit,
    /// Single-line mode: Esc in normal mode.
    Cancel,
}

type Buf = Vec<Vec<char>>;

#[derive(Debug, Clone)]
pub struct Editor {
    pub lines: Buf,
    pub row: usize,
    pub col: usize,
    pub mode: VMode,
    pub single_line: bool,
    pending: Vec<char>,
    count: String,
    undo: Vec<(Buf, usize, usize)>,
    redo: Vec<(Buf, usize, usize)>,
    reg: (String, bool), // text, linewise
    pub msg: Option<String>,
    scroll: usize,
    want_col: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char, big: bool) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if big || c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

fn to_buf(text: &str) -> Buf {
    let mut b: Buf = text.split('\n').map(|l| l.trim_end_matches('\r').chars().collect()).collect();
    if b.is_empty() {
        b.push(Vec::new());
    }
    b
}

impl Editor {
    pub fn new(text: &str, single_line: bool) -> Editor {
        let text = if single_line { text.replace('\n', " ") } else { text.to_string() };
        let lines = to_buf(&text);
        Editor {
            lines,
            row: 0,
            col: 0,
            mode: VMode::Normal,
            single_line,
            pending: Vec::new(),
            count: String::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            reg: (String::new(), false),
            msg: None,
            scroll: 0,
            want_col: 0,
        }
    }

    /// Start in insert mode with the cursor at the end of the text.
    pub fn insert_at_end(mut self) -> Editor {
        self.row = self.lines.len() - 1;
        self.col = self.lines[self.row].len();
        self.mode = VMode::Insert;
        self
    }

    pub fn text(&self) -> String {
        self.lines.iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    fn line(&self) -> &Vec<char> {
        &self.lines[self.row]
    }

    fn max_col(&self) -> usize {
        let len = self.line().len();
        if self.mode == VMode::Insert { len } else { len.saturating_sub(1) }
    }

    fn clamp(&mut self) {
        self.row = self.row.min(self.lines.len() - 1);
        self.col = self.col.min(self.max_col());
    }

    fn snap(&mut self) {
        self.undo.push((self.lines.clone(), self.row, self.col));
        self.redo.clear();
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
    }

    fn take_count(&mut self) -> usize {
        let n = self.count.parse().unwrap_or(1).max(1);
        self.count.clear();
        n
    }

    pub fn key(&mut self, k: Key) -> EdEvent {
        self.msg = None;
        let ev = match self.mode.clone() {
            VMode::Insert => self.insert_key(k),
            VMode::Command(mut cmd) => match k {
                Key::Esc | Key::Ctrl('c') => {
                    self.mode = VMode::Normal;
                    EdEvent::None
                }
                Key::Enter => {
                    self.mode = VMode::Normal;
                    self.run_command(cmd.trim())
                }
                Key::Backspace => {
                    if cmd.pop().is_none() {
                        self.mode = VMode::Normal;
                    } else {
                        self.mode = VMode::Command(cmd);
                    }
                    EdEvent::None
                }
                Key::Char(c) => {
                    cmd.push(c);
                    self.mode = VMode::Command(cmd);
                    EdEvent::None
                }
                _ => EdEvent::None,
            },
            VMode::Normal => self.normal_key(k),
        };
        self.clamp();
        ev
    }

    fn run_command(&mut self, cmd: &str) -> EdEvent {
        match cmd {
            "w" | "write" => EdEvent::Save,
            "q" | "quit" | "close" => EdEvent::Quit,
            "q!" | "quit!" => EdEvent::ForceQuit,
            "wq" | "x" | "xit" | "wq!" => EdEvent::SaveQuit,
            "" => EdEvent::None,
            _ => {
                self.msg = Some(format!("not a command: {cmd}  (:w :q :wq :q!)"));
                EdEvent::None
            }
        }
    }

    fn insert_key(&mut self, k: Key) -> EdEvent {
        match k {
            Key::Esc | Key::Ctrl('c') | Key::Ctrl('[') => {
                self.mode = VMode::Normal;
                self.col = self.col.saturating_sub(1);
            }
            Key::Enter if self.single_line => return EdEvent::Submit,
            Key::Enter => {
                let rest = self.lines[self.row].split_off(self.col);
                self.lines.insert(self.row + 1, rest);
                self.row += 1;
                self.col = 0;
            }
            Key::Backspace => {
                if self.col > 0 {
                    self.col -= 1;
                    self.lines[self.row].remove(self.col);
                } else if self.row > 0 {
                    let cur = self.lines.remove(self.row);
                    self.row -= 1;
                    self.col = self.lines[self.row].len();
                    self.lines[self.row].extend(cur);
                }
            }
            Key::Delete => {
                if self.col < self.line().len() {
                    self.lines[self.row].remove(self.col);
                } else if self.row + 1 < self.lines.len() {
                    let next = self.lines.remove(self.row + 1);
                    self.lines[self.row].extend(next);
                }
            }
            Key::Ctrl('w') => {
                let l = &self.lines[self.row];
                let mut c = self.col;
                while c > 0 && l[c - 1].is_whitespace() {
                    c -= 1;
                }
                if c > 0 {
                    let cl = class(l[c - 1], false);
                    while c > 0 && class(l[c - 1], false) == cl {
                        c -= 1;
                    }
                }
                self.lines[self.row].drain(c..self.col);
                self.col = c;
            }
            Key::Ctrl('u') => {
                self.lines[self.row].drain(..self.col);
                self.col = 0;
            }
            Key::Tab => {
                for _ in 0..4 {
                    self.lines[self.row].insert(self.col, ' ');
                    self.col += 1;
                }
            }
            Key::Char(c) => {
                self.lines[self.row].insert(self.col, c);
                self.col += 1;
            }
            Key::Left => self.col = self.col.saturating_sub(1),
            Key::Right => self.col += 1,
            Key::Up => self.vmove(-1),
            Key::Down => self.vmove(1),
            Key::Home => self.col = 0,
            Key::End => self.col = self.line().len(),
            _ => {}
        }
        EdEvent::None
    }

    fn vmove(&mut self, d: isize) {
        let r = self.row as isize + d;
        if r >= 0 && (r as usize) < self.lines.len() {
            self.row = r as usize;
            self.col = self.want_col;
        }
    }

    fn enter_insert(&mut self) {
        self.snap();
        self.mode = VMode::Insert;
    }

    fn normal_key(&mut self, k: Key) -> EdEvent {
        // operator-pending and two-key commands
        if !self.pending.is_empty() {
            let p = std::mem::take(&mut self.pending);
            if p.len() == 2 {
                return self.text_object_op(p[0], p[1] == 'a', k);
            }
            return self.pending_key(p[0], k);
        }
        let keep_want = matches!(k, Key::Char('j' | 'k') | Key::Up | Key::Down | Key::Ctrl('n' | 'p'));
        if let Key::Char(c @ '0'..='9') = k
            && (c != '0' || !self.count.is_empty())
        {
            self.count.push(c);
            return EdEvent::None;
        }
        let given = !self.count.is_empty();
        let n = self.take_count();
        let ev = match k {
            Key::Esc => {
                if self.single_line {
                    return EdEvent::Cancel;
                }
                EdEvent::None
            }
            Key::Enter if self.single_line => EdEvent::Submit,
            Key::Char(':') => {
                self.mode = VMode::Command(String::new());
                EdEvent::None
            }
            Key::Char(c @ ('d' | 'c' | 'y' | 'g' | 'r' | 'Z')) => {
                self.pending.push(c);
                self.count = if n > 1 { n.to_string() } else { String::new() };
                EdEvent::None
            }
            Key::Char('i') => {
                self.enter_insert();
                EdEvent::None
            }
            Key::Char('a') => {
                self.enter_insert();
                self.col = (self.col + 1).min(self.line().len());
                EdEvent::None
            }
            Key::Char('I') => {
                self.enter_insert();
                self.col = self.first_non_blank();
                EdEvent::None
            }
            Key::Char('A') => {
                self.enter_insert();
                self.col = self.line().len();
                EdEvent::None
            }
            Key::Char(c @ ('o' | 'O')) if !self.single_line => {
                self.enter_insert();
                let at = if c == 'o' { self.row + 1 } else { self.row };
                self.lines.insert(at, Vec::new());
                self.row = at;
                self.col = 0;
                EdEvent::None
            }
            Key::Char('x') | Key::Delete => {
                if !self.line().is_empty() {
                    self.snap();
                    let end = (self.col + n).min(self.line().len());
                    let cut: String = self.lines[self.row].drain(self.col..end).collect();
                    self.reg = (cut, false);
                }
                EdEvent::None
            }
            Key::Char('X') => {
                if self.col > 0 {
                    self.snap();
                    let start = self.col.saturating_sub(n);
                    let cut: String = self.lines[self.row].drain(start..self.col).collect();
                    self.reg = (cut, false);
                    self.col = start;
                }
                EdEvent::None
            }
            Key::Char('s') => {
                self.snap();
                let end = (self.col + n).min(self.line().len());
                self.lines[self.row].drain(self.col..end);
                self.mode = VMode::Insert;
                EdEvent::None
            }
            Key::Char('S') => self.pending_key('c', Key::Char('c')),
            Key::Char('D') => self.pending_key('d', Key::Char('$')),
            Key::Char('C') => self.pending_key('c', Key::Char('$')),
            Key::Char('J') if !self.single_line => {
                if self.row + 1 < self.lines.len() {
                    self.snap();
                    let next = self.lines.remove(self.row + 1);
                    let next: Vec<char> = next.into_iter().skip_while(|c| c.is_whitespace()).collect();
                    while self.lines[self.row].last().is_some_and(|c| c.is_whitespace()) {
                        self.lines[self.row].pop();
                    }
                    self.col = self.lines[self.row].len();
                    if !next.is_empty() && !self.lines[self.row].is_empty() {
                        self.lines[self.row].push(' ');
                    }
                    self.lines[self.row].extend(next);
                }
                EdEvent::None
            }
            Key::Char('p') | Key::Char('P') => {
                self.put(k == Key::Char('p'));
                EdEvent::None
            }
            Key::Char('u') => {
                self.undo_redo(true);
                EdEvent::None
            }
            Key::Ctrl('r') => {
                self.undo_redo(false);
                EdEvent::None
            }
            Key::Char('G') => {
                self.row = if given { (n - 1).min(self.lines.len() - 1) } else { self.lines.len() - 1 };
                self.col = self.first_non_blank();
                EdEvent::None
            }
            _ => {
                for _ in 0..n {
                    if let Some((r, c)) = self.motion(k) {
                        self.row = r;
                        self.col = c;
                    }
                }
                EdEvent::None
            }
        };
        if !keep_want {
            self.want_col = self.col;
        }
        ev
    }

    fn first_non_blank(&self) -> usize {
        self.line().iter().position(|c| !c.is_whitespace()).unwrap_or(0)
    }

    fn put(&mut self, after: bool) {
        let (text, linewise) = self.reg.clone();
        if text.is_empty() && !linewise {
            return;
        }
        self.snap();
        if linewise && !self.single_line {
            let new = to_buf(&text);
            let at = if after { self.row + 1 } else { self.row };
            for (n, l) in new.into_iter().enumerate() {
                self.lines.insert(at + n, l);
            }
            self.row = at.min(self.lines.len() - 1);
            self.col = self.first_non_blank();
        } else {
            let text = text.replace('\n', if self.single_line { " " } else { "\n" });
            let at = if after && !self.line().is_empty() { self.col + 1 } else { self.col };
            let tail = self.lines[self.row].split_off(at);
            let mut ins = to_buf(&text);
            let last = ins.len() - 1;
            let end_col = ins[last].len();
            ins[last].extend(tail);
            let first = ins.remove(0);
            self.lines[self.row].extend(first);
            for (n, l) in ins.into_iter().enumerate() {
                self.lines.insert(self.row + 1 + n, l);
            }
            if last == 0 {
                self.col = at + end_col.saturating_sub(1);
            } else {
                self.row += last;
                self.col = end_col.saturating_sub(1);
            }
        }
    }

    fn undo_redo(&mut self, undo: bool) {
        let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        match from.pop() {
            Some(state) => {
                to.push((self.lines.clone(), self.row, self.col));
                (self.lines, self.row, self.col) = state;
            }
            None => self.msg = Some(if undo { "already at oldest change" } else { "already at newest change" }.into()),
        }
    }

    // ----- motions

    fn char_at(&self, r: usize, c: usize) -> char {
        self.lines[r].get(c).copied().unwrap_or('\n')
    }

    fn next_pos(&self, r: usize, c: usize) -> Option<(usize, usize)> {
        if c < self.lines[r].len() {
            Some((r, c + 1))
        } else if r + 1 < self.lines.len() {
            Some((r + 1, 0))
        } else {
            None
        }
    }

    fn prev_pos(&self, r: usize, c: usize) -> Option<(usize, usize)> {
        if c > 0 {
            Some((r, c - 1))
        } else if r > 0 {
            Some((r - 1, self.lines[r - 1].len()))
        } else {
            None
        }
    }

    fn word_fwd(&self, big: bool) -> (usize, usize) {
        let (mut r, mut c) = (self.row, self.col);
        let start = class(self.char_at(r, c), big);
        if start != Class::Space {
            while let Some(p) = self.next_pos(r, c) {
                (r, c) = p;
                if class(self.char_at(r, c), big) != start {
                    break;
                }
            }
        }
        while class(self.char_at(r, c), big) == Class::Space {
            if self.lines[r].is_empty() && (r, c) != (self.row, self.col) {
                break; // vim stops on empty lines
            }
            match self.next_pos(r, c) {
                Some(p) => (r, c) = p,
                None => return (r, self.lines[r].len()), // clamped for plain motions
            }
        }
        (r, c)
    }

    fn word_end(&self, big: bool) -> (usize, usize) {
        let (mut r, mut c) = (self.row, self.col);
        if let Some(p) = self.next_pos(r, c) {
            (r, c) = p;
        }
        while class(self.char_at(r, c), big) == Class::Space {
            match self.next_pos(r, c) {
                Some(p) => (r, c) = p,
                None => return (self.row, self.col),
            }
        }
        let cl = class(self.char_at(r, c), big);
        while let Some((nr, nc)) = self.next_pos(r, c) {
            if nr != r || class(self.char_at(nr, nc), big) != cl {
                break;
            }
            (r, c) = (nr, nc);
        }
        (r, c)
    }

    fn word_back(&self, big: bool) -> (usize, usize) {
        let (mut r, mut c) = (self.row, self.col);
        match self.prev_pos(r, c) {
            Some(p) => (r, c) = p,
            None => return (r, c),
        }
        while class(self.char_at(r, c), big) == Class::Space && !(self.lines[r].is_empty() && c == 0) {
            match self.prev_pos(r, c) {
                Some(p) => (r, c) = p,
                None => return (r, c),
            }
        }
        let cl = class(self.char_at(r, c), big);
        while c > 0 && class(self.char_at(r, c - 1), big) == cl {
            c -= 1;
        }
        (r, c)
    }

    /// Where a motion key moves the cursor; None if it is not a motion.
    fn motion(&self, k: Key) -> Option<(usize, usize)> {
        let (r, c) = (self.row, self.col);
        Some(match k {
            Key::Char('h') | Key::Left | Key::Backspace => (r, c.saturating_sub(1)),
            Key::Char('l') | Key::Right | Key::Char(' ') => (r, c + 1),
            Key::Char('j') | Key::Down | Key::Ctrl('n') => ((r + 1).min(self.lines.len() - 1), self.want_col),
            Key::Char('k') | Key::Up | Key::Ctrl('p') => (r.saturating_sub(1), self.want_col),
            Key::Char('0') | Key::Home => (r, 0),
            Key::Char('^') => (r, self.first_non_blank()),
            Key::Char('$') | Key::End => (r, self.line().len().saturating_sub(1)),
            Key::Char('w') => self.word_fwd(false),
            Key::Char('W') => self.word_fwd(true),
            Key::Char('e') => self.word_end(false),
            Key::Char('E') => self.word_end(true),
            Key::Char('b') => self.word_back(false),
            Key::Char('B') => self.word_back(true),
            _ => return None,
        })
    }

    fn pending_key(&mut self, op: char, k: Key) -> EdEvent {
        let n = self.take_count();
        match (op, k) {
            ('d' | 'c' | 'y', Key::Char(m @ ('i' | 'a'))) => {
                self.pending = vec![op, m];
                self.count = if n > 1 { n.to_string() } else { String::new() };
            }
            ('Z', Key::Char('Z')) => return EdEvent::SaveQuit,
            ('Z', Key::Char('Q')) => return EdEvent::ForceQuit,
            ('g', Key::Char('g')) => {
                self.row = if n > 1 { (n - 1).min(self.lines.len() - 1) } else { 0 };
                self.col = self.first_non_blank();
                self.want_col = self.col;
            }
            ('r', Key::Char(ch)) => {
                if self.col + n <= self.line().len() {
                    self.snap();
                    for i in 0..n {
                        self.lines[self.row][self.col + i] = ch;
                    }
                    self.col += n - 1;
                }
            }
            ('d' | 'c' | 'y', Key::Char(k2)) if k2 == op => {
                // linewise on `n` lines
                let end = (self.row + n).min(self.lines.len());
                let text: String =
                    self.lines[self.row..end].iter().map(|l| l.iter().collect::<String>()).collect::<Vec<_>>().join("\n");
                self.reg = (text, !self.single_line);
                match op {
                    'y' => {}
                    'd' => {
                        self.snap();
                        self.lines.drain(self.row..end);
                        if self.lines.is_empty() {
                            self.lines.push(Vec::new());
                        }
                        self.row = self.row.min(self.lines.len() - 1);
                        self.col = self.first_non_blank();
                    }
                    _ => {
                        self.snap();
                        let indent: Vec<char> = self.line().iter().take_while(|c| c.is_whitespace()).copied().collect();
                        self.lines.drain(self.row + 1..end);
                        self.col = indent.len();
                        self.lines[self.row] = indent;
                        self.mode = VMode::Insert;
                    }
                }
            }
            ('d' | 'c' | 'y', k2) => {
                // charwise operator + motion
                let k2 = if op == 'c' && k2 == Key::Char('w') { Key::Char('e') } else { k2 };
                let k2 = if op == 'c' && k2 == Key::Char('W') { Key::Char('E') } else { k2 };
                let saved = (self.row, self.col);
                let mut target = saved;
                for _ in 0..n {
                    match self.motion(k2) {
                        Some(t) => (self.row, self.col) = t,
                        None => {
                            (self.row, self.col) = saved;
                            return EdEvent::None;
                        }
                    }
                    target = (self.row, self.col);
                }
                (self.row, self.col) = saved;
                let inclusive = matches!(k2, Key::Char('e' | 'E' | '$') | Key::End);
                let linewise = matches!(k2, Key::Char('j' | 'k') | Key::Up | Key::Down);
                if linewise {
                    let (a, b) = (saved.0.min(target.0), saved.0.max(target.0));
                    self.row = a;
                    return self.pending_with_lines(op, b - a + 1);
                }
                let (mut start, mut end) = if target < saved { (target, saved) } else { (saved, target) };
                if inclusive {
                    end = self.next_pos(end.0, end.1).unwrap_or((end.0, self.lines[end.0].len()));
                }
                // `dw` on the last word of a line stops at the line end
                if matches!(k2, Key::Char('w' | 'W')) && end.0 > start.0 {
                    end = (start.0, self.lines[start.0].len());
                }
                if start.0 == end.0 {
                    end.1 = end.1.min(self.lines[end.0].len());
                    start.1 = start.1.min(end.1);
                }
                let text = self.range_text(start, end);
                self.reg = (text, false);
                if op != 'y' {
                    self.snap();
                    self.delete_range(start, end);
                    (self.row, self.col) = start;
                    if op == 'c' {
                        self.mode = VMode::Insert;
                    }
                } else {
                    (self.row, self.col) = start;
                }
            }
            _ => {}
        }
        EdEvent::None
    }

    /// `d`/`c`/`y` + `i`/`a` + object, within the current line.
    fn text_object_op(&mut self, op: char, around: bool, k: Key) -> EdEvent {
        self.count.clear();
        let Key::Char(ch) = k else { return EdEvent::None };
        let Some((s, e)) = self.text_object(ch, around) else { return EdEvent::None };
        let text: String = self.lines[self.row][s..e].iter().collect();
        self.reg = (text, false);
        if op != 'y' {
            self.snap();
            self.lines[self.row].drain(s..e);
            if op == 'c' {
                self.mode = VMode::Insert;
            }
        }
        self.col = s;
        EdEvent::None
    }

    /// Column range (end exclusive) of a text object around the cursor.
    fn text_object(&self, ch: char, around: bool) -> Option<(usize, usize)> {
        let l = self.line();
        if l.is_empty() {
            return None;
        }
        let c = self.col.min(l.len() - 1);
        match ch {
            'w' | 'W' => {
                let big = ch == 'W';
                let cl = class(l[c], big);
                let (mut s, mut e) = (c, c + 1);
                while s > 0 && class(l[s - 1], big) == cl {
                    s -= 1;
                }
                while e < l.len() && class(l[e], big) == cl {
                    e += 1;
                }
                if around {
                    if cl == Class::Space {
                        // whitespace plus the word after it
                        if e < l.len() {
                            let cl2 = class(l[e], big);
                            while e < l.len() && class(l[e], big) == cl2 {
                                e += 1;
                            }
                        }
                    } else {
                        let e2 = (e..l.len()).find(|&i| !l[i].is_whitespace()).unwrap_or(l.len());
                        if e2 > e {
                            e = e2; // trailing space
                        } else {
                            while s > 0 && l[s - 1].is_whitespace() {
                                s -= 1; // else leading space
                            }
                        }
                    }
                }
                Some((s, e))
            }
            '"' | '\'' | '`' => {
                let qs: Vec<usize> = (0..l.len()).filter(|&i| l[i] == ch).collect();
                let pair = qs.chunks(2).filter(|p| p.len() == 2).find(|p| c <= p[1])?;
                let (a, b) = (pair[0], pair[1]);
                Some(if around { (a, b + 1) } else { (a + 1, b) })
            }
            _ => {
                let (open, close) = match ch {
                    '(' | ')' | 'b' => ('(', ')'),
                    '[' | ']' => ('[', ']'),
                    '{' | '}' | 'B' => ('{', '}'),
                    '<' | '>' => ('<', '>'),
                    _ => return None,
                };
                let mut depth = 0;
                let mut start = None;
                for i in (0..=c).rev() {
                    if l[i] == close && i != c {
                        depth += 1;
                    } else if l[i] == open {
                        if depth == 0 {
                            start = Some(i);
                            break;
                        }
                        depth -= 1;
                    }
                }
                let s = start?;
                let mut depth = 0;
                let e = (s + 1..l.len()).find(|&j| {
                    if l[j] == open {
                        depth += 1;
                    } else if l[j] == close {
                        if depth == 0 {
                            return true;
                        }
                        depth -= 1;
                    }
                    false
                })?;
                Some(if around { (s, e + 1) } else { (s + 1, e) })
            }
        }
    }

    fn pending_with_lines(&mut self, op: char, n: usize) -> EdEvent {
        self.count = n.to_string();
        self.pending_key(op, Key::Char(op))
    }

    fn range_text(&self, s: (usize, usize), e: (usize, usize)) -> String {
        let mut out = String::new();
        let (mut r, mut c) = s;
        while (r, c) < e {
            out.push(self.char_at(r, c));
            match self.next_pos(r, c) {
                Some(p) => (r, c) = p,
                None => break,
            }
        }
        out
    }

    fn delete_range(&mut self, s: (usize, usize), e: (usize, usize)) {
        if s.0 == e.0 {
            self.lines[s.0].drain(s.1..e.1);
        } else {
            let cut = e.1.min(self.lines[e.0].len());
            let tail: Vec<char> = self.lines[e.0].split_off(cut);
            self.lines[s.0].truncate(s.1);
            self.lines[s.0].extend(tail);
            self.lines.drain(s.0 + 1..=e.0);
        }
    }

    // ----- rendering

    /// Rows of (line index, start col, end col) after word-wrapping to `w`.
    fn layout(&self, w: usize) -> Vec<(usize, usize, usize)> {
        let w = w.max(1);
        let mut rows = Vec::new();
        for (li, l) in self.lines.iter().enumerate() {
            let mut s = 0;
            loop {
                if l.len() - s <= w {
                    rows.push((li, s, l.len()));
                    break;
                }
                let e = l[s..s + w].iter().rposition(|c| *c == ' ').filter(|&i| i > 0).map(|i| s + i + 1).unwrap_or(s + w);
                rows.push((li, s, e));
                s = e;
            }
        }
        rows
    }

    /// Draw the text into `area`; returns the cursor position on screen.
    pub fn draw(&mut self, scr: &mut Screen, area: Rect, style: Style, show_cursor: bool) -> Option<(u16, u16)> {
        if area.w == 0 || area.h == 0 {
            return None;
        }
        let w = area.w as usize;
        let rows = self.layout(w);
        // cursor's display row
        let mut cur = (0, 0);
        for (i, &(li, s, e)) in rows.iter().enumerate() {
            if li == self.row && self.col >= s && (self.col < e || e == self.lines[li].len()) {
                cur = (i, self.col - s);
                break;
            }
        }
        if cur.1 >= w {
            cur = (cur.0 + 1, 0);
        }
        let h = area.h as usize;
        if cur.0 < self.scroll {
            self.scroll = cur.0;
        } else if cur.0 >= self.scroll + h {
            self.scroll = cur.0 + 1 - h;
        }
        for y in 0..h {
            let sy = area.y + y as u16;
            match rows.get(self.scroll + y) {
                Some(&(li, s, e)) => {
                    let t: String = self.lines[li][s..e].iter().collect();
                    scr.put(area.x, sy, &t, style, area.w);
                }
                None if self.single_line => {}
                None => {
                    scr.put(area.x, sy, "~", Style::new().dim(), 1);
                }
            }
        }
        if !show_cursor {
            return None;
        }
        let y = cur.0 - self.scroll;
        (y < h).then_some((area.x + cur.1 as u16, area.y + y as u16))
    }

    /// Status text: `-- INSERT --`, `:cmd`, or a message.
    pub fn status(&self) -> String {
        match &self.mode {
            VMode::Command(c) => format!(":{c}"),
            _ if self.msg.is_some() => self.msg.clone().unwrap(),
            VMode::Insert => "-- INSERT --".into(),
            VMode::Normal => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ed(text: &str) -> Editor {
        Editor::new(text, false)
    }

    fn keys(e: &mut Editor, s: &str) -> EdEvent {
        let mut last = EdEvent::None;
        for c in s.chars() {
            let k = match c {
                '\x1b' => Key::Esc,
                '\n' => Key::Enter,
                c => Key::Char(c),
            };
            last = e.key(k);
        }
        last
    }

    #[test]
    fn insert_and_escape() {
        let mut e = ed("");
        keys(&mut e, "ihello\x1b");
        assert_eq!(e.text(), "hello");
        assert_eq!(e.col, 4);
        keys(&mut e, "A world\x1boline3\x1b");
        assert_eq!(e.text(), "hello world\nline3");
    }

    #[test]
    fn word_motions_and_operators() {
        let mut e = ed("one two three\nfour");
        keys(&mut e, "w");
        assert_eq!(e.col, 4);
        keys(&mut e, "dw");
        assert_eq!(e.text(), "one three\nfour");
        keys(&mut e, "cwTHREE\x1b");
        assert_eq!(e.text(), "one THREE\nfour");
        keys(&mut e, "0de");
        assert_eq!(e.text(), " THREE\nfour");
        keys(&mut e, "$b");
        assert_eq!(e.col, 1);
        keys(&mut e, "D");
        assert_eq!(e.text(), " \nfour");
        keys(&mut e, "u");
        assert_eq!(e.text(), " THREE\nfour");
        keys(&mut e, "w");
        assert_eq!((e.row, e.col), (1, 0), "w crosses lines");
    }

    #[test]
    fn lines_yank_put_join() {
        let mut e = ed("a\nb\nc");
        keys(&mut e, "ddp");
        assert_eq!(e.text(), "b\na\nc");
        keys(&mut e, "ggyyGp");
        assert_eq!(e.text(), "b\na\nc\nb");
        keys(&mut e, "ggJ");
        assert_eq!(e.text(), "b a\nc\nb");
        keys(&mut e, "2dd");
        assert_eq!(e.text(), "b");
        keys(&mut e, "u");
        assert_eq!(e.text(), "b a\nc\nb");
        e.key(Key::Ctrl('r'));
        assert_eq!(e.text(), "b");
    }

    #[test]
    fn counts_and_replace() {
        let mut e = ed("abcdef");
        keys(&mut e, "2l3x");
        assert_eq!(e.text(), "abf");
        keys(&mut e, "0rZ");
        assert_eq!(e.text(), "Zbf");
        keys(&mut e, "ccnew\x1b");
        assert_eq!(e.text(), "new");
    }

    #[test]
    fn commands() {
        let mut e = ed("x");
        assert_eq!(keys(&mut e, ":w\n"), EdEvent::Save);
        assert_eq!(keys(&mut e, ":q!\n"), EdEvent::ForceQuit);
        assert_eq!(keys(&mut e, ":wq\n"), EdEvent::SaveQuit);
        assert_eq!(keys(&mut e, "ZZ"), EdEvent::SaveQuit);
        assert_eq!(keys(&mut e, ":bogus\n"), EdEvent::None);
        assert!(e.msg.is_some());
    }

    #[test]
    fn text_objects() {
        let mut e = Editor::new(r#"call foo(bar, "baz qux") now"#, true);
        keys(&mut e, "fz"); // no f motion: stays at 0
        e.col = 18; // inside "baz qux"
        keys(&mut e, "ci\"hi\x1b");
        assert_eq!(e.text(), r#"call foo(bar, "hi") now"#);
        keys(&mut e, "da(");
        assert_eq!(e.text(), r#"call foo now"#);
        e.col = 6; // on "foo"
        keys(&mut e, "daw");
        assert_eq!(e.text(), "call now");
        keys(&mut e, "0ciwring\x1b");
        assert_eq!(e.text(), "ring now");
        keys(&mut e, "yiw$p");
        assert_eq!(e.text(), "ring nowring");
        keys(&mut e, "u0dib"); // no brackets: nothing happens
        assert_eq!(e.text(), "ring now");
    }

    #[test]
    fn single_line_submit_and_cancel() {
        let mut e = Editor::new("fix", true).insert_at_end();
        keys(&mut e, " it");
        assert_eq!(e.key(Key::Enter), EdEvent::Submit);
        assert_eq!(e.text(), "fix it");
        e.key(Key::Esc);
        keys(&mut e, "bdw");
        assert_eq!(e.text(), "fix ");
        assert_eq!(e.key(Key::Esc), EdEvent::Cancel);
    }

    #[test]
    fn wraps_and_scrolls() {
        let mut e = ed("alpha beta gamma delta\nx");
        let mut scr = Screen::new(12, 2);
        e.row = 1;
        let cur = e.draw(&mut scr, Rect::new(0, 0, 12, 2), Style::new(), true);
        assert_eq!(cur, Some((0, 1)));
        assert!(scr.text().ends_with("x           "), "{}", scr.text());
        assert_eq!(e.layout(12), vec![(0, 0, 11), (0, 11, 22), (1, 0, 1)]);
    }
}
