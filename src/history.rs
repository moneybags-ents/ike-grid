//! One grid session: undo / redo, and the comment drafts.
//!
//! Undo works per task. Each step records only the tasks a change touched,
//! as they were before it, so undoing never reverts what another process
//! (an agent) changed meanwhile on other tasks. Comments are never undone.
//!
//! Drafts: each task has at most one comment being written. It is kept here
//! (and in session.json, so a crash loses nothing) and becomes a comment on
//! the task, time-stamped, when the session ends.

use crate::json::Json;
use crate::store::{write_atomic, Item, Res, Source, Store};
use std::path::PathBuf;

/// Where a task sits: grid or archive, and the task just before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Loc {
    pub archived: bool,
    pub after: Option<u32>,
    /// Index in its list, for ordering and as a fallback position.
    pub pos: usize,
}

/// One task's state to restore: None = the task did not exist.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: u32,
    pub state: Option<(Item, Loc)>,
    /// False when only its place changed (a neighbour moved): restoring it
    /// then keeps the task's current content, which others may have edited.
    pub content: bool,
}

pub type Step = Vec<Change>;

fn locate(s: &Store, id: u32) -> Option<(Item, Loc)> {
    for (archived, list) in [(false, &s.items), (true, &s.archive)] {
        if let Some(pos) = list.iter().position(|i| i.id == id) {
            let after = pos.checked_sub(1).map(|p| list[p].id);
            return Some((list[pos].clone(), Loc { archived, after, pos }));
        }
    }
    None
}

/// The tasks that differ between two stores (content or place), as they were in `before`.
pub fn diff(before: &Store, after: &Store) -> Step {
    let mut ids: Vec<u32> = before.items.iter().chain(&before.archive).map(|i| i.id).collect();
    ids.extend(after.items.iter().chain(&after.archive).map(|i| i.id));
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            let b = locate(before, id);
            let a = locate(after, id);
            let (same, content) = match (&b, &a) {
                (Some((bi, bl)), Some((ai, al))) => (bi == ai && bl.archived == al.archived && bl.after == al.after, bi != ai),
                (None, None) => (true, false),
                _ => (false, true),
            };
            (!same).then_some(Change { id, state: b, content })
        })
        .collect()
}

/// Put the step's tasks back as recorded. Returns the step that reverses this.
pub fn apply(s: &mut Store, step: &Step) -> Step {
    let inverse: Step = step.iter().map(|c| Change { id: c.id, state: locate(s, c.id), content: c.content }).collect();
    let mut current = Vec::new();
    for c in step {
        if let Some((cur, _)) = locate(s, c.id) {
            current.push((c.id, c.content, cur));
        }
        s.items.retain(|i| i.id != c.id);
        s.archive.retain(|i| i.id != c.id);
    }
    let mut back: Vec<&(Item, Loc)> = step.iter().filter_map(|c| c.state.as_ref()).collect();
    back.sort_by_key(|(_, l)| l.pos);
    for (item, loc) in back {
        let mut item = item.clone();
        if let Some((_, content, cur)) = current.iter().find(|(id, _, _)| *id == item.id) {
            if !content {
                item = cur.clone();
            }
            // Comments are a log, not an edit: keep the ones there now.
            item.comments = cur.comments.clone();
        }
        let list = if loc.archived { &mut s.archive } else { &mut s.items };
        let at = match loc.after {
            None => 0,
            Some(p) => list.iter().position(|i| i.id == p).map(|n| n + 1).unwrap_or(loc.pos.min(list.len())),
        };
        list.insert(at, item);
    }
    inverse
}

/// A comment being written. `at` is when it was last edited.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub id: u32,
    pub text: String,
    pub at: u64,
}

pub struct History {
    path: Option<PathBuf>,
    started: u64,
    pub undo: Vec<Step>,
    pub redo: Vec<Step>,
    pub drafts: Vec<Draft>,
}

fn drafts_from(v: &Json) -> Vec<Draft> {
    v.get("drafts")
        .and_then(Json::as_arr)
        .unwrap_or(&[])
        .iter()
        .filter_map(|d| {
            Some(Draft {
                id: d.get("id").and_then(Json::as_u64)? as u32,
                text: d.get("text").and_then(Json::as_str)?.to_string(),
                at: d.get("at").and_then(Json::as_u64).unwrap_or(0),
            })
        })
        .collect()
}

impl History {
    /// A new session. Returns drafts a crashed session left behind; the
    /// caller saves them as comments. The last session's file is replaced.
    pub fn new(path: Option<PathBuf>) -> (History, Vec<Draft>) {
        let left = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| Json::parse(&t).ok())
            .map(|v| drafts_from(&v))
            .unwrap_or_default();
        let h = History { path, started: crate::store::now(), undo: Vec::new(), redo: Vec::new(), drafts: Vec::new() };
        (h, left)
    }

    pub fn record(&mut self, step: Step) {
        if !step.is_empty() {
            self.undo.push(step);
            self.redo.clear();
            self.save();
        }
    }

    pub fn draft(&self, id: u32) -> Option<&Draft> {
        self.drafts.iter().find(|d| d.id == id)
    }

    /// Set (or, when blank, remove) the task's draft.
    pub fn set_draft(&mut self, id: u32, text: &str) {
        let old = self.draft(id).map(|d| d.text.clone());
        if old.as_deref() == Some(text) || (old.is_none() && text.trim().is_empty()) {
            return;
        }
        self.drafts.retain(|d| d.id != id);
        if !text.trim().is_empty() {
            self.drafts.push(Draft { id, text: text.to_string(), at: crate::store::now() });
        }
        self.save();
    }

    /// Written after every change, so session.json always holds the session.
    pub fn save(&self) {
        let Some(p) = &self.path else { return };
        let _ = write_atomic(p, &(self.to_json().pretty() + "\n"));
    }

    fn to_json(&self) -> Json {
        let change = |c: &Change| {
            let (task, archived, after) = match &c.state {
                Some((i, l)) => (i.to_json(), Json::Bool(l.archived), l.after.map(Json::num).unwrap_or(Json::Null)),
                None => (Json::Null, Json::Null, Json::Null),
            };
            Json::Obj(vec![
                ("id".into(), Json::num(c.id)),
                ("before".into(), task),
                ("archived".into(), archived),
                ("after".into(), after),
            ])
        };
        let steps = |v: &[Step]| Json::Arr(v.iter().map(|s| Json::Arr(s.iter().map(change).collect())).collect());
        let drafts = self
            .drafts
            .iter()
            .map(|d| {
                Json::Obj(vec![
                    ("id".into(), Json::num(d.id)),
                    ("text".into(), Json::str(&d.text)),
                    ("at".into(), Json::Num(d.at as f64)),
                ])
            })
            .collect();
        Json::Obj(vec![
            ("started".into(), Json::Num(self.started as f64)),
            ("drafts".into(), Json::Arr(drafts)),
            ("undo".into(), steps(&self.undo)),
            ("redo".into(), steps(&self.redo)),
        ])
    }
}

/// Save drafts as the human's comments, stamped with when each was last edited.
/// Returns how many were saved (a draft on a deleted task is dropped).
pub fn commit_drafts(path: &std::path::Path, drafts: &[Draft]) -> Res<usize> {
    if drafts.is_empty() {
        return Ok(0);
    }
    Store::update(path, |s| Ok(drafts.iter().filter(|d| s.comment_at(d.id, &d.text, Source::Human, d.at)).count()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::parse_line;

    fn store(titles: &[&str]) -> Store {
        let mut s = Store::default();
        for t in titles {
            s.add(parse_line(t).unwrap(), Source::Human);
        }
        s
    }

    fn order(s: &Store) -> Vec<&str> {
        s.items.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn undo_redo_one_step() {
        let mut s = store(&["a !1", "b !1", "c !2"]);
        let before = s.clone();
        s.shift(2, -1); // b above a
        s.archive(3);
        let step = diff(&before, &s);
        assert_eq!(step.iter().map(|c| c.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        let after = s.clone();
        let inv = apply(&mut s, &step);
        assert_eq!(s, before);
        apply(&mut s, &inv);
        assert_eq!(s, after);
    }

    #[test]
    fn leaves_other_changes_alone() {
        let mut s = store(&["a !1", "b !1"]);
        let before = s.clone();
        s.set_quadrant(1, Some(3)); // ours: a moves to 3
        let step = diff(&before, &s);
        // meanwhile, an agent: edits b, comments on a, adds c
        s.find_mut(2).unwrap().detail = "agent's detail".into();
        s.comment(1, "agent note", Source::Agent);
        s.add(parse_line("c").unwrap(), Source::Agent);
        apply(&mut s, &step);
        assert_eq!(s.find(1).unwrap().quadrant, Some(1), "ours undone");
        assert_eq!(order(&s), vec!["a", "b", "c"], "a back in its old place");
        assert_eq!(s.find(2).unwrap().detail, "agent's detail");
        assert_eq!(s.find(1).unwrap().comments.len(), 1, "comments are never undone");
    }

    #[test]
    fn new_and_deleted_tasks() {
        let mut s = store(&["a"]);
        let before = s.clone();
        s.add(parse_line("b").unwrap(), Source::Human);
        s.delete(1);
        let step = diff(&before, &s);
        let inv = apply(&mut s, &step);
        assert_eq!(order(&s), vec!["a"]);
        apply(&mut s, &inv);
        assert_eq!(order(&s), vec!["b"]);
    }

    #[test]
    fn drafts_survive_a_crash() {
        let p = std::env::temp_dir().join(format!("ike-grid-hist-{}.json", std::process::id()));
        let (mut h, left) = History::new(Some(p.clone()));
        assert!(left.is_empty());
        h.set_draft(3, "first\nsecond line");
        h.set_draft(4, "   ");
        assert_eq!(h.drafts.len(), 1);
        let (_, left) = History::new(Some(p.clone()));
        assert_eq!(left[0].text, "first\nsecond line");
        let _ = std::fs::remove_file(p);
    }
}
