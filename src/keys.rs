//! Grid key bindings: defaults, plus overrides from `~/.ike-gridrc`.
//!
//! rc format, one per line (`#` starts a comment):
//!
//! ```text
//! bind <key> <action>     # e.g. `bind x archive`, `bind C-d detail`
//! unbind <key>
//! ```
//!
//! The title line uses fixed vim keys; d / q / e use your own editor.

use crate::store::Res;
use crate::term::Key;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

macro_rules! actions {
    ($($v:ident $name:literal [$($k:literal),*] $desc:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Action { $($v),* }
        pub const ALL: &[Action] = &[$(Action::$v),*];
        impl Action {
            pub fn name(self) -> &'static str { match self { $(Action::$v => $name),* } }
            pub fn desc(self) -> &'static str { match self { $(Action::$v => $desc),* } }
            pub fn defaults(self) -> &'static [&'static str] { match self { $(Action::$v => &[$($k),*]),* } }
        }
    };
}

actions! {
    MoveDown "down" ["j", "Down"] "move down (crosses into the next box)";
    MoveUp "up" ["k", "Up"] "move up";
    MoveLeft "left" ["h", "Left"] "move left";
    MoveRight "right" ["l", "Right"] "move right";
    NextBox "next_box" ["Tab"] "next box";
    PrevBox "prev_box" ["S-Tab"] "previous box";
    Top "top" ["g"] "top of box";
    Bottom "bottom" ["G"] "bottom of box";
    File1 "file_1" ["1"] "file into 1 me now";
    File2 "file_2" ["2"] "file into 2 me later";
    File3 "file_3" ["3"] "file into 3 agent now";
    File4 "file_4" ["4"] "file into 4 agent later";
    ToInbox "inbox" ["0", "i"] "send back to inbox";
    Accept "accept" ["Enter"] "yes, do this: approve into 3 agent now, answer yes/no questions yes";
    OpenAsset "open_asset" ["o"] "open the task's assets in the OS viewer";
    Raise "raise" ["K", "S-Up"] "raise priority within box";
    Lower "lower" ["J", "S-Down"] "lower priority within box";
    New "new" ["n"] "new task  (!1-!4 files it)";
    Open "open" ["Space"] "open the whole task full screen; write its comment (saved on quit)";
    Preview "preview" ["v"] "show / hide the detail + questions preview";
    EditTitle "title" ["t"] "edit the title (vim keys, bottom line)";
    Detail "detail" ["d"] "edit the detail in your editor (vim)";
    Questions "questions" ["q"] "answer / edit the questions in your editor (vim)";
    EditItem "edit" ["e"] "edit the whole task as JSON in your editor (vim)";
    Archive "archive" ["a"] "archive: take the task off the grid";
    Delete "delete" ["x", "Del"] "delete";
    Undo "undo" ["u", "C-z"] "undo (back to the start of the session)";
    Redo "redo" ["C-r"] "redo";
    Search "search" ["/"] "search (Enter keeps, Esc clears)";
    Help "help" ["?"] "this help";
    Command "command" [":"] "command line  (:q quit, :keys rebind)";
    Quit "quit" ["Q"] "quit (saved continuously)";
}

impl Action {
    pub fn from_name(s: &str) -> Option<Action> {
        ALL.iter().copied().find(|a| a.name() == s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bindings {
    pub map: HashMap<Key, Action>,
    pub path: Option<PathBuf>,
}

fn defaults() -> HashMap<Key, Action> {
    let mut m = HashMap::new();
    for &a in ALL {
        for k in a.defaults() {
            m.insert(Key::from_name(k).expect("default key name"), a);
        }
    }
    m
}

/// `$IKE_GRID_RC`, else `.ike-gridrc` in the home folder (next to `.bashrc`).
pub fn rc_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("IKE_GRID_RC") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(Path::new(&home).join(".ike-gridrc"))
}

impl Default for Bindings {
    fn default() -> Self {
        Bindings { map: defaults(), path: None }
    }
}

impl Bindings {
    /// Defaults plus the rc file. Bad lines are reported, not fatal.
    pub fn load(path: Option<PathBuf>) -> (Bindings, Vec<String>) {
        let mut b = Bindings { map: defaults(), path: path.clone() };
        let mut errs = Vec::new();
        if let Some(text) = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for (n, line) in text.lines().enumerate() {
                if let Err(e) = b.apply_line(line) {
                    errs.push(format!("{} line {}: {e}", path.as_ref().unwrap().display(), n + 1));
                }
            }
        }
        (b, errs)
    }

    pub fn apply_line(&mut self, line: &str) -> Res<()> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return Ok(());
        }
        let mut words: Vec<&str> = line.split_whitespace().collect();
        let arity = if words[0].starts_with("un") { 2 } else { 3 };
        if words.len() > arity && words[arity].starts_with('#') {
            words.truncate(arity); // trailing comment
        }
        let key = |s: &str| Key::from_name(s).ok_or(format!("unknown key `{s}`"));
        match words.as_slice() {
            ["bind" | "map", k, a] => {
                let action = Action::from_name(a).ok_or(format!("unknown action `{a}` (see `ike-grid keys`)"))?;
                self.map.insert(key(k)?, action);
            }
            ["unbind" | "unmap", k] => {
                self.map.remove(&key(k)?);
            }
            _ => return Err(format!("expected `bind <key> <action>` or `unbind <key>`, got `{line}`")),
        }
        Ok(())
    }

    pub fn action(&self, k: Key) -> Option<Action> {
        self.map.get(&k).copied()
    }

    /// Keys for an action, defaults' order first.
    pub fn keys_for(&self, a: Action) -> Vec<Key> {
        let mut ks: Vec<Key> = self.map.iter().filter(|(_, v)| **v == a).map(|(k, _)| *k).collect();
        let order = |k: &Key| a.defaults().iter().position(|d| Key::from_name(d) == Some(*k)).unwrap_or(99);
        ks.sort_by_key(|k| (order(k), k.name()));
        ks
    }

    pub fn keys_label(&self, a: Action) -> String {
        let ks = self.keys_for(a);
        if ks.is_empty() { "(none)".into() } else { ks.iter().map(|k| k.name()).collect::<Vec<_>>().join(" ") }
    }

    pub fn bind(&mut self, k: Key, a: Action) {
        self.map.insert(k, a);
    }

    pub fn clear(&mut self, a: Action) {
        self.map.retain(|_, v| *v != a);
    }

    pub fn reset(&mut self, a: Action) {
        self.clear(a);
        let d = defaults();
        for (k, v) in d {
            if v == a && !self.map.contains_key(&k) {
                self.map.insert(k, v);
            }
        }
    }

    /// rc text holding only the differences from the defaults.
    pub fn rc_text(&self) -> String {
        let d = defaults();
        let mut lines = Vec::new();
        let mut keys: Vec<&Key> = d.keys().chain(self.map.keys()).collect();
        keys.sort_by_key(|k| k.name());
        keys.dedup();
        for k in keys {
            match (d.get(k), self.map.get(k)) {
                (a, Some(b)) if a != Some(b) => lines.push(format!("bind {} {}", k.name(), b.name())),
                (Some(_), None) => lines.push(format!("unbind {}", k.name())),
                _ => {}
            }
        }
        let mut out = String::from(
            "# ike-grid key bindings. Written by ike-grid (:keys); hand edits are fine.\n\
             # bind <key> <action> | unbind <key>. Actions: `ike-grid keys`.\n",
        );
        for l in lines {
            out.push_str(&l);
            out.push('\n');
        }
        out
    }

    pub fn save(&self) -> Res<PathBuf> {
        let p = self.path.clone().ok_or("no home folder to save key bindings in")?;
        std::fs::write(&p, self.rc_text()).map_err(|e| format!("writing {}: {e}", p.display()))?;
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_have_no_clashes() {
        let total: usize = ALL.iter().map(|a| a.defaults().len()).sum();
        assert_eq!(defaults().len(), total, "two actions share a default key");
    }

    #[test]
    fn rc_round_trip() {
        let mut b = Bindings::default();
        b.bind(Key::Char('X'), Action::Archive);
        b.map.remove(&Key::Char('Q'));
        b.bind(Key::Ctrl('q'), Action::Quit);
        let text = b.rc_text();
        assert!(text.contains("bind X archive") && text.contains("unbind Q") && text.contains("bind C-q quit"), "{text}");
        let mut c = Bindings::default();
        for l in text.lines() {
            c.apply_line(l).unwrap();
        }
        assert_eq!(c.map, b.map);
        assert_eq!(Bindings::default().rc_text().lines().filter(|l| !l.starts_with('#')).count(), 0);
    }

    #[test]
    fn bad_lines_are_errors() {
        let mut b = Bindings::default();
        assert!(b.apply_line("bind x nope").is_err());
        assert!(b.apply_line("bind zz archive").is_err());
        assert!(b.apply_line("frob").is_err());
        assert!(b.apply_line("  # comment").is_ok());
        b.apply_line("bind x archive # trailing").unwrap();
        assert_eq!(b.action(Key::Char('x')), Some(Action::Archive));
    }
}
