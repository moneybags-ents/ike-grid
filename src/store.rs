//! Per-folder store: everything lives in `.ike-grid/` in the working folder.
//!
//! ```text
//! .ike-grid/grid.json      the tasks: `items` (inbox + four boxes) and `archive`
//!                          (off the grid, ignored), in one file so one rename saves both
//! .ike-grid/session.json   the current (or last) session: undo / redo, comment drafts
//! .ike-grid/lock           exists while a grid is open
//! .ike-grid/write.lock     held for the moment a process loads, changes and saves
//! ```
//!
//! Keys this program does not know (an add-on's, say) are kept as they are,
//! on each task and at the top level.

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Res<T> = Result<T, String>;

pub const DIR_NAME: &str = ".ike-grid";
const GRID: &str = "grid.json";
/// 0.4.0 kept the archive in its own file; it is merged into grid.json.
const LEGACY_ARCHIVE: &str = "archive.json";
const WRITE_LOCK: &str = "write.lock";
pub const SESSION: &str = "session.json";
pub const LOCK: &str = "lock";
/// Before 0.4 the grid was one file next to the folder's other files.
const LEGACY_FILE: &str = ".ike-grid.json";
const LEGACY_LOCK: &str = ".ike-grid.lock";

pub const QUADRANTS: [(u8, &str, &str); 4] = [
    (1, "me now", "you do it"),
    (2, "me later", "you, later"),
    (3, "agent now", "starts on quit"),
    (4, "agent later", "not done"),
];

pub fn quadrant_name(q: u8) -> &'static str {
    QUADRANTS.iter().find(|(id, _, _)| *id == q).map(|(_, n, _)| *n).unwrap_or("Inbox")
}

/// `.ike-grid/` in `dir`.
pub fn data_dir(dir: &Path) -> PathBuf {
    dir.join(DIR_NAME)
}

/// Move a pre-0.4 `.ike-grid.json` into `.ike-grid/grid.json`.
pub fn migrate(dir: &Path) -> Res<()> {
    let old = dir.join(LEGACY_FILE);
    let new = data_dir(dir).join(GRID);
    if old.is_file() && !new.exists() {
        std::fs::create_dir_all(data_dir(dir)).map_err(|e| format!("creating {DIR_NAME}: {e}"))?;
        // Load + save converts the format (done tasks go to the archive).
        let s = Store::load_file(&old, None)?;
        s.save(&new)?;
        std::fs::remove_file(&old).map_err(|e| format!("removing {LEGACY_FILE}: {e}"))?;
        let _ = std::fs::remove_file(dir.join(LEGACY_LOCK));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Human,
    Agent,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Human => "human",
            Source::Agent => "agent",
        }
    }
    fn parse(s: Option<&str>) -> Source {
        if s == Some("agent") { Source::Agent } else { Source::Human }
    }
}

/// A question attached to a task (typically from an agent), with the human's answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Question {
    pub question: String,
    pub answer: String,
}

/// A comment on a task: the human's notes for the agent, or the agent's reply.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub text: String,
    pub by: Source,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: u32,
    pub title: String,
    /// The context needed to act on the task. Free text, may be multi-line.
    pub detail: String,
    /// Files or URLs the human looks at to decide: paths relative to the folder.
    pub assets: Vec<String>,
    pub questions: Vec<Question>,
    pub comments: Vec<Comment>,
    /// None = inbox (not yet prioritised). 1..=4 = quadrant.
    pub quadrant: Option<u8>,
    /// Quadrant the agent proposes; the human accepts or overrides it.
    pub suggest: Option<u8>,
    pub source: Source,
    pub created: u64,
    /// Set while the task is in the archive.
    pub archived_at: Option<u64>,
    /// Keys this program does not know, kept for add-ons.
    pub extra: Vec<(String, Json)>,
}

/// Task keys this program reads; anything else goes to `Item::extra`.
/// `text`, `kind`, `done` and `done_at` are pre-0.4 names, read and dropped.
const ITEM_KEYS: &[&str] = &[
    "id", "title", "detail", "assets", "questions", "comments", "quadrant", "suggest", "source", "created", "archived_at", "text",
    "kind", "done", "done_at",
];
const STORE_KEYS: &[&str] = &["version", "next_id", "items", "archive"];

/// The entries of a JSON object whose keys are not in `known`.
pub fn unknown_keys(v: &Json, known: &[&str]) -> Vec<(String, Json)> {
    match v {
        Json::Obj(kv) => kv.iter().filter(|(k, _)| !known.contains(&k.as_str())).cloned().collect(),
        _ => Vec::new(),
    }
}

impl Item {
    pub fn open_questions(&self) -> usize {
        self.questions.iter().filter(|q| q.answer.trim().is_empty()).count()
    }

    /// The one line shown under the title: the first line of the detail.
    pub fn summary(&self) -> &str {
        self.detail.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("")
    }

    pub fn to_json(&self) -> Json {
        let opt = |v: Option<u8>| v.map(Json::num).unwrap_or(Json::Null);
        let mut o = vec![
            ("id".into(), Json::num(self.id)),
            ("title".into(), Json::str(&self.title)),
            ("detail".into(), Json::str(&self.detail)),
            (
                "questions".into(),
                Json::Arr(
                    self.questions
                        .iter()
                        .map(|q| {
                            Json::Obj(vec![
                                ("question".into(), Json::str(&q.question)),
                                ("answer".into(), Json::str(&q.answer)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "comments".into(),
                Json::Arr(
                    self.comments
                        .iter()
                        .map(|c| {
                            Json::Obj(vec![
                                ("text".into(), Json::str(&c.text)),
                                ("by".into(), Json::str(c.by.name())),
                                ("at".into(), Json::Num(c.at as f64)),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("quadrant".into(), opt(self.quadrant)),
        ];
        if self.suggest.is_some() {
            o.push(("suggest".into(), opt(self.suggest)));
        }
        o.push(("source".into(), Json::str(self.source.name())));
        o.push(("created".into(), Json::Num(self.created as f64)));
        if let Some(t) = self.archived_at {
            o.push(("archived_at".into(), Json::Num(t as f64)));
        }
        if !self.assets.is_empty() {
            o.push(("assets".into(), Json::Arr(self.assets.iter().map(|a| Json::str(a)).collect())));
        }
        o.extend(self.extra.iter().cloned());
        Json::Obj(o)
    }

    pub fn from_json(v: &Json) -> Res<Item> {
        let id = v.get("id").and_then(Json::as_u64).ok_or("task without id")? as u32;
        // `text` was the field name before 0.2.
        let title = v.get("title").or(v.get("text")).and_then(Json::as_str).unwrap_or("").to_string();
        let quad = |k: &str| v.get(k).and_then(Json::as_u64).filter(|q| (1..=4).contains(q)).map(|q| q as u8);
        let comments = v
            .get("comments")
            .and_then(Json::as_arr)
            .unwrap_or(&[])
            .iter()
            .filter_map(|c| {
                let text = c.as_str().or(c.get("text").and_then(Json::as_str))?.trim().to_string();
                (!text.is_empty()).then(|| Comment {
                    text,
                    by: Source::parse(c.get("by").and_then(Json::as_str)),
                    at: c.get("at").and_then(Json::as_u64).unwrap_or(0),
                })
            })
            .collect();
        Ok(Item {
            id,
            title,
            detail: v.get("detail").and_then(Json::as_str).unwrap_or("").to_string(),
            assets: v.get("assets").and_then(Json::as_arr).map(assets_from_json).unwrap_or_default(),
            questions: v.get("questions").and_then(Json::as_arr).map(questions_from_json).unwrap_or_default(),
            comments,
            quadrant: quad("quadrant"),
            suggest: quad("suggest"),
            source: Source::parse(v.get("source").and_then(Json::as_str)),
            created: v.get("created").and_then(Json::as_u64).unwrap_or(0),
            archived_at: v.get("archived_at").or(v.get("done_at")).and_then(Json::as_u64),
            extra: unknown_keys(v, ITEM_KEYS),
        })
    }
}

pub fn assets_from_json(a: &[Json]) -> Vec<String> {
    a.iter().filter_map(Json::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// Can "yes" answer this question? True when it opens like a yes/no question
/// (or ends in `(y/n)`) and offers no alternative. Anything doubtful is false:
/// a missed one stays unanswered, a wrong one would invent an answer.
pub fn is_yes_no(question: &str) -> bool {
    let q = question.trim().to_lowercase();
    if q.trim_end_matches('?').trim_end().ends_with("(y/n)") {
        return true;
    }
    let words: Vec<&str> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    const OPENERS: &[&str] = &[
        "ok", "okay", "is", "are", "am", "was", "were", "do", "does", "did", "can", "could", "should", "shall",
        "will", "would", "may", "might", "must", "has", "have", "had",
    ];
    q.ends_with('?')
        && q.matches('?').count() == 1
        && words.first().is_some_and(|w| OPENERS.contains(w))
        && !words.iter().any(|w| ["or", "vs", "which", "what", "how", "why", "where", "who"].contains(w))
        // "Redis/Memcached" offers a choice; a path has a dot or a leading slash.
        && !q.split_whitespace().any(|w| w.contains('/') && !w.contains('.') && !w.starts_with('/'))
        // "Do you know where…", "Can you tell me how long…" ask for more than yes.
        && !words.windows(2).any(|w| w[0] == "you" && ["know", "tell", "say"].contains(&w[1]))
}

/// Questions as JSON: strings or `{question, answer}` objects.
pub fn questions_from_json(a: &[Json]) -> Vec<Question> {
    a.iter()
        .filter_map(|q| match q {
            Json::Str(s) => Some(Question { question: s.clone(), answer: String::new() }),
            Json::Obj(_) => Some(Question {
                question: q.get("question").and_then(Json::as_str).unwrap_or("").to_string(),
                answer: q.get("answer").and_then(Json::as_str).unwrap_or("").to_string(),
            }),
            _ => None,
        })
        .filter(|q| !q.question.trim().is_empty() || !q.answer.trim().is_empty())
        .collect()
}

/// Questions as editable text:
///
/// ```text
/// Q: Which database?
/// A: Postgres.
///
/// Q: Deadline?
/// A:
/// ```
pub fn questions_to_text(qs: &[Question]) -> String {
    let mut out = Vec::new();
    for (n, q) in qs.iter().enumerate() {
        if n > 0 {
            out.push(String::new());
        }
        out.push(format!("Q: {}", q.question));
        out.push(format!("A: {}", q.answer).trim_end().to_string());
    }
    out.join("\n")
}

pub fn questions_from_text(text: &str) -> Vec<Question> {
    let mut qs: Vec<Question> = Vec::new();
    let mut in_answer = false;
    let tag = |l: &str, t: &str| l.len() >= 2 && l.is_char_boundary(2) && l[..2].eq_ignore_ascii_case(t);
    for line in text.lines() {
        let l = line.trim();
        if tag(l, "q:") {
            qs.push(Question { question: l[2..].trim().to_string(), answer: String::new() });
            in_answer = false;
        } else if tag(l, "a:") {
            if qs.is_empty() {
                qs.push(Question::default());
            }
            let q = qs.last_mut().unwrap();
            if !q.answer.is_empty() {
                q.answer.push('\n');
            }
            q.answer.push_str(l[2..].trim());
            in_answer = true;
        } else if !l.is_empty() {
            match qs.last_mut() {
                Some(q) if in_answer => {
                    q.answer.push('\n');
                    q.answer.push_str(l);
                }
                Some(q) => {
                    q.question.push('\n');
                    q.question.push_str(l);
                }
                None => qs.push(Question { question: l.to_string(), answer: String::new() }),
            }
        }
    }
    for q in &mut qs {
        q.question = q.question.trim().to_string();
        q.answer = q.answer.trim().to_string();
    }
    qs.retain(|q| !q.question.is_empty() || !q.answer.is_empty());
    qs
}

#[derive(Debug, Clone, PartialEq)]
pub struct Store {
    pub next_id: u32,
    /// The grid. Vec order is priority order within each quadrant.
    pub items: Vec<Item>,
    /// Archived tasks, oldest first.
    pub archive: Vec<Item>,
    /// Top-level keys this program does not know, kept for add-ons.
    pub extra: Vec<(String, Json)>,
}

impl Default for Store {
    fn default() -> Self {
        Store { next_id: 1, items: Vec::new(), archive: Vec::new(), extra: Vec::new() }
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Unix seconds as `2026-12-05 14:03 UTC` (no time-zone database in std).
pub fn fmt_time(t: u64) -> String {
    let (days, secs) = ((t / 86_400) as i64, t % 86_400);
    // Days to civil date: Howard Hinnant's algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", secs / 3600, secs % 3600 / 60)
}

/// A parsed one-liner: the title, plus an optional `!1`..`!4` token.
#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub text: String,
    pub quadrant: Option<u8>,
}

pub fn parse_line(raw: &str) -> Option<Parsed> {
    let mut quadrant = None;
    let mut kept = Vec::new();
    for w in raw.split_whitespace() {
        match quad_token(w) {
            Some(q) => quadrant = Some(q),
            None => kept.push(w),
        }
    }
    let text = kept.join(" ");
    if text.is_empty() {
        return None;
    }
    Some(Parsed { text, quadrant })
}

pub fn parse_quadrant(w: &str) -> Option<u8> {
    quad_token(&format!("!{}", w.trim_start_matches('!')))
}

fn quad_token(w: &str) -> Option<u8> {
    let t = w.strip_prefix('!')?.to_ascii_lowercase();
    match t.as_str() {
        // Names before 0.8 (do, defer, delegate, delete) and 0.6 (first, schedule, eliminate) still work.
        "1" | "do" | "first" | "me-now" | "me_now" => Some(1),
        "2" | "defer" | "sch" | "sched" | "schedule" | "me-later" | "me_later" => Some(2),
        "3" | "delegate" | "agent" | "agent-now" | "agent_now" => Some(3),
        "4" | "delete" | "elim" | "eliminate" | "drop" | "agent-later" | "agent_later" => Some(4),
        _ => None,
    }
}

fn read_json(path: &Path) -> Res<Option<Json>> {
    match std::fs::read_to_string(path) {
        Ok(s) if s.trim().is_empty() => Ok(None),
        Ok(s) => Json::parse(&s).map(Some).map_err(|e| format!("reading {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

fn items_of(v: Option<&Json>, path: &Path) -> Res<Vec<Item>> {
    v.and_then(Json::as_arr)
        .unwrap_or(&[])
        .iter()
        .map(Item::from_json)
        .collect::<Res<Vec<Item>>>()
        .map_err(|e| format!("reading {}: {e}", path.display()))
}

/// Write via temp file + rename so a reader never sees half a file.
pub fn write_atomic(path: &Path, text: &str) -> Res<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("creating {}: {e}", d.display()))?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Held while a process loads, changes and saves the grid, so two writers
/// (the open grid and an agent's command) never overwrite each other.
/// Released on drop. A lock older than 10s is left over from a crash.
pub struct WriteLock(PathBuf);

impl WriteLock {
    pub fn take(grid: &Path) -> Res<WriteLock> {
        let p = grid.with_file_name(WRITE_LOCK);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| format!("creating {}: {e}", d.display()))?;
        }
        let start = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&p) {
                Ok(_) => return Ok(WriteLock(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&p)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > std::time::Duration::from_secs(10));
                    if stale {
                        let _ = std::fs::remove_file(&p);
                    } else if start.elapsed() > std::time::Duration::from_secs(5) {
                        return Err(format!("{} is held by another process; try again", p.display()));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
                Err(e) => return Err(format!("creating {}: {e}", p.display())),
            }
        }
    }
}

impl Drop for WriteLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Store {
    /// Load, change and save under the write lock. Saves only if `f` changed something.
    pub fn update<T>(path: &Path, f: impl FnOnce(&mut Store) -> Res<T>) -> Res<T> {
        let _lock = WriteLock::take(path)?;
        let mut s = Store::load(path)?;
        let before = s.clone();
        let r = f(&mut s)?;
        if s != before {
            s.save(path)?;
        }
        Ok(r)
    }

    /// `.ike-grid/grid.json` in `dir`.
    pub fn path_in(dir: &Path) -> PathBuf {
        data_dir(dir).join(GRID)
    }

    fn legacy_archive(grid: &Path) -> PathBuf {
        grid.with_file_name(LEGACY_ARCHIVE)
    }

    pub fn load(path: &Path) -> Res<Store> {
        Store::load_file(path, Some(&Store::legacy_archive(path)))
    }

    fn load_file(path: &Path, archive: Option<&Path>) -> Res<Store> {
        let v = read_json(path)?.unwrap_or(Json::Obj(Vec::new()));
        let raw = v.get("items").and_then(Json::as_arr).unwrap_or(&[]);
        let mut items = Vec::new();
        let mut archived = Vec::new();
        for (r, i) in raw.iter().zip(items_of(v.get("items"), path)?) {
            // Before 0.4, finished tasks stayed on the grid marked done.
            if r.get("done").and_then(Json::as_bool) == Some(true) {
                archived.push(Item { archived_at: i.archived_at.or(Some(now())), ..i });
            } else {
                items.push(i);
            }
        }
        let mut archive_items = items_of(v.get("archive"), path)?;
        archive_items.extend(archived);
        // 0.4.0's separate archive file; the next save folds it in.
        if let Some(a) = archive.map(read_json).transpose()?.flatten() {
            for i in items_of(a.get("items"), path)? {
                if !items.iter().chain(&archive_items).any(|x| x.id == i.id) {
                    archive_items.push(i);
                }
            }
        }
        let archive = archive_items;
        let max_id = items.iter().chain(&archive).map(|i| i.id).max().unwrap_or(0);
        let next_id = v.get("next_id").and_then(Json::as_u64).unwrap_or(1) as u32;
        Ok(Store { next_id: next_id.max(max_id + 1), items, archive, extra: unknown_keys(&v, STORE_KEYS) })
    }

    pub fn to_json(&self) -> Json {
        let list = |v: &[Item]| Json::Arr(v.iter().map(Item::to_json).collect());
        let mut o = vec![
            ("version".into(), Json::num(5)),
            ("next_id".into(), Json::num(self.next_id)),
            ("items".into(), list(&self.items)),
            ("archive".into(), list(&self.archive)),
        ];
        o.extend(self.extra.iter().cloned());
        Json::Obj(o)
    }

    /// One file, one rename: the grid and the archive change together.
    pub fn save(&self, path: &Path) -> Res<()> {
        write_atomic(path, &(self.to_json().pretty() + "\n"))?;
        let legacy = Store::legacy_archive(path);
        if legacy.exists() {
            std::fs::remove_file(&legacy).map_err(|e| format!("removing {}: {e}", legacy.display()))?;
        }
        Ok(())
    }

    /// A task on the grid or in the archive.
    pub fn find(&self, id: u32) -> Option<&Item> {
        self.items.iter().chain(&self.archive).find(|i| i.id == id)
    }

    pub fn find_mut(&mut self, id: u32) -> Option<&mut Item> {
        self.items.iter_mut().chain(self.archive.iter_mut()).find(|i| i.id == id)
    }

    pub fn is_archived(&self, id: u32) -> bool {
        self.archive.iter().any(|i| i.id == id)
    }

    /// Task on the grid with the same title, if any.
    pub fn duplicate_of(&self, p: &Parsed) -> Option<u32> {
        self.items.iter().find(|i| i.title.eq_ignore_ascii_case(&p.text)).map(|i| i.id)
    }

    /// Add a task. Agent `!N` becomes a suggestion; human `!N` files it directly.
    /// Returns None when a task with the same title is already on the grid.
    pub fn add(&mut self, p: Parsed, source: Source) -> Option<u32> {
        if self.duplicate_of(&p).is_some() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let (quadrant, suggest) = match source {
            Source::Human => (p.quadrant, None),
            Source::Agent => (None, p.quadrant),
        };
        self.items.push(Item {
            id,
            title: p.text,
            detail: String::new(),
            assets: Vec::new(),
            questions: Vec::new(),
            comments: Vec::new(),
            quadrant,
            suggest,
            source,
            created: now(),
            archived_at: None,
            extra: Vec::new(),
        });
        Some(id)
    }

    /// Move to a quadrant (or inbox). Lands at the bottom of the target list.
    pub fn set_quadrant(&mut self, id: u32, q: Option<u8>) {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return };
        if self.items[pos].quadrant == q {
            return;
        }
        let mut item = self.items.remove(pos);
        item.quadrant = q;
        item.suggest = None;
        self.items.push(item);
    }

    /// "Yes, do this": answer the unanswered yes/no questions with "yes" and
    /// file the task into 3 agent now. Returns how many questions it answered.
    /// A task the agent suggests deleting is filed into 4 agent later instead, so
    /// that one key never starts work nobody proposed doing.
    pub fn approve(&mut self, id: u32) -> usize {
        let Some(i) = self.items.iter_mut().find(|i| i.id == id) else { return 0 };
        if i.suggest == Some(4) {
            self.set_quadrant(id, Some(4));
            return 0;
        }
        let mut n = 0;
        for q in i.questions.iter_mut().filter(|q| q.answer.trim().is_empty() && is_yes_no(&q.question)) {
            q.answer = "yes".into();
            n += 1;
        }
        i.suggest = None;
        self.set_quadrant(id, Some(3));
        n
    }

    /// Take a task off the grid into the archive.
    pub fn archive(&mut self, id: u32) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return false };
        let mut item = self.items.remove(pos);
        item.archived_at = Some(now());
        self.archive.push(item);
        true
    }

    /// Put an archived task back at the bottom of its old box.
    pub fn unarchive(&mut self, id: u32) -> bool {
        let Some(pos) = self.archive.iter().position(|i| i.id == id) else { return false };
        let mut item = self.archive.remove(pos);
        item.archived_at = None;
        self.items.push(item);
        true
    }

    pub fn set_title(&mut self, id: u32, p: Parsed) {
        if let Some(item) = self.find_mut(id) {
            item.title = p.text;
        }
        if let Some(q) = p.quadrant {
            self.set_quadrant(id, Some(q));
        }
    }

    pub fn comment(&mut self, id: u32, text: &str, by: Source) -> bool {
        self.comment_at(id, text, by, now())
    }

    pub fn comment_at(&mut self, id: u32, text: &str, by: Source, at: u64) -> bool {
        let text = text.trim();
        match self.find_mut(id) {
            Some(i) if !text.is_empty() => {
                i.comments.push(Comment { text: text.to_string(), by, at });
                true
            }
            _ => false,
        }
    }

    /// Delete from the grid or the archive.
    pub fn delete(&mut self, id: u32) -> Option<Item> {
        if let Some(pos) = self.items.iter().position(|i| i.id == id) {
            return Some(self.items.remove(pos));
        }
        let pos = self.archive.iter().position(|i| i.id == id)?;
        Some(self.archive.remove(pos))
    }

    /// Swap with the previous (-1) or next (+1) task in the same list.
    pub fn shift(&mut self, id: u32, dir: i32) -> bool {
        let Some(pos) = self.items.iter().position(|i| i.id == id) else { return false };
        let q = self.items[pos].quadrant;
        let same = |i: &Item| i.quadrant == q;
        let other = if dir < 0 {
            self.items[..pos].iter().rposition(same)
        } else {
            self.items[pos + 1..].iter().position(same).map(|p| p + pos + 1)
        };
        match other {
            Some(o) => {
                self.items.swap(pos, o);
                true
            }
            None => false,
        }
    }

    /// Tasks in a list (None = inbox), priority order.
    pub fn in_list(&self, q: Option<u8>) -> Vec<&Item> {
        self.items.iter().filter(|i| i.quadrant == q).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Parsed {
        parse_line(s).unwrap()
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ike-grid-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_tokens() {
        assert_eq!(p("fix login !1"), Parsed { text: "fix login".into(), quadrant: Some(1) });
        assert_eq!(p("x !schedule").quadrant, Some(2));
        assert_eq!(p("x !defer").quadrant, Some(2));
        assert_eq!(p("x !delegate").quadrant, Some(3));
        assert_eq!(p("x !delete").quadrant, Some(4));
        assert_eq!(p("x !del").quadrant, None, "ambiguous: delegate or delete");
        assert_eq!(p("é accents ok").text, "é accents ok");
        assert!(parse_line("   ").is_none());
        assert!(parse_line("!2").is_none());
    }

    #[test]
    fn agent_tokens_are_suggestions_human_tokens_file() {
        let mut s = Store::default();
        let a = s.add(p("agent thing !1"), Source::Agent).unwrap();
        let h = s.add(p("human thing !3"), Source::Human).unwrap();
        assert_eq!((s.find(a).unwrap().quadrant, s.find(a).unwrap().suggest), (None, Some(1)));
        assert_eq!(s.find(h).unwrap().quadrant, Some(3));
    }

    #[test]
    fn dedups_grid_tasks_only() {
        let mut s = Store::default();
        let id = s.add(p("same"), Source::Agent).unwrap();
        assert!(s.add(p("SAME"), Source::Agent).is_none());
        s.archive(id);
        assert!(s.add(p("same"), Source::Agent).is_some(), "archived tasks do not block");
    }

    #[test]
    fn yes_no_questions() {
        for q in ["OK to skip the test on WebKit?", "Should I delete the branch?", "Is 5 minutes enough?", "Ship it (y/n)?", "OK to merge when green?", "OK to delete src/old.rs?"] {
            assert!(is_yes_no(q), "{q}");
        }
        for q in ["Which database?", "What TTL?", "Should it be per user or global?", "Deadline?", "Can you say which one?", "Do you know where the config goes?", "Should we use Redis/Memcached?", "Can you confirm how many retries?", "Do we know why it fails?", "Can you tell me how long the TTL is?", "OK? And the TTL?"] {
            assert!(!is_yes_no(q), "{q}");
        }
    }

    #[test]
    fn archive_moves_off_the_grid_and_back() {
        let mut s = Store::default();
        let a = s.add(p("a !1"), Source::Human).unwrap();
        let b = s.add(p("b !1"), Source::Human).unwrap();
        assert!(s.archive(a));
        assert_eq!(s.in_list(Some(1)).len(), 1);
        assert!(s.is_archived(a) && s.find(a).unwrap().archived_at.is_some());
        assert!(s.unarchive(a));
        let ids: Vec<u32> = s.in_list(Some(1)).iter().map(|i| i.id).collect();
        assert_eq!(ids, vec![b, a], "back at the bottom of its box");
        assert!(!s.archive(99));
    }

    #[test]
    fn ids_never_reused() {
        let mut s = Store::default();
        let a = s.add(p("a"), Source::Human).unwrap();
        s.delete(a);
        let b = s.add(p("b"), Source::Human).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn shift_reorders_within_list_skipping_others() {
        let mut s = Store::default();
        let a = s.add(p("a !1"), Source::Human).unwrap();
        let _x = s.add(p("x !2"), Source::Human).unwrap();
        let b = s.add(p("b !1"), Source::Human).unwrap();
        assert!(s.shift(b, -1));
        let order: Vec<u32> = s.in_list(Some(1)).iter().map(|i| i.id).collect();
        assert_eq!(order, vec![b, a]);
        assert!(!s.shift(b, -1), "already at top");
    }

    #[test]
    fn save_load_round_trip() {
        let dir = tmpdir("roundtrip");
        let path = Store::path_in(&dir);
        let mut s = Store::default();
        let id = s.add(p("round trip? !2"), Source::Agent).unwrap();
        let it = s.find_mut(id).unwrap();
        it.detail = "line one\nline \"two\"".into();
        it.questions = vec![Question { question: "a?".into(), answer: "yes".into() }];
        s.comment(id, "  looks good  ", Source::Human);
        let gone = s.add(p("old"), Source::Human).unwrap();
        s.archive(gone);
        s.save(&path).unwrap();
        let back = Store::load(&path).unwrap();
        assert_eq!(back, s);
        assert_eq!(back.find(id).unwrap().comments[0].text, "looks good");
        assert!(back.is_archived(gone), "archive lives in grid.json");
    }

    #[test]
    fn formats_times() {
        assert_eq!(fmt_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(fmt_time(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(fmt_time(1_796_475_780), "2026-12-05 13:03 UTC");
    }

    #[test]
    fn keeps_unknown_keys() {
        let dir = tmpdir("extra");
        let path = Store::path_in(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"next_id": 2, "github": {"repo": "a/b"},
                "items": [{"id": 1, "title": "t", "github": {"issue": 42}, "kind": "T"}]}"#,
        )
        .unwrap();
        Store::update(&path, |s| {
            s.set_quadrant(1, Some(2));
            Ok(())
        })
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"issue\": 42") && text.contains("\"repo\": \"a/b\""), "{text}");
        assert!(!text.contains("\"kind\""), "legacy keys are dropped: {text}");
        assert!(!dir.join(".ike-grid/write.lock").exists(), "lock released");
    }

    #[test]
    fn folds_in_the_0_4_0_archive_file() {
        let dir = tmpdir("legacy-archive");
        let path = Store::path_in(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, r#"{"next_id": 3, "items": [{"id": 1, "title": "kept"}]}"#).unwrap();
        std::fs::write(path.with_file_name("archive.json"), r#"{"items": [{"id": 2, "title": "old", "archived_at": 5}]}"#)
            .unwrap();
        let s = Store::load(&path).unwrap();
        assert_eq!(s.archive[0].title, "old");
        s.save(&path).unwrap();
        assert!(!path.with_file_name("archive.json").exists());
        assert!(Store::load(&path).unwrap().is_archived(2));
    }

    #[test]
    fn write_lock_serialises_writers() {
        let dir = tmpdir("lock");
        let path = Store::path_in(&dir);
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    Store::update(&path, |s| Ok(s.add(p(&format!("task {n}")), Source::Agent))).unwrap();
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(Store::load(&path).unwrap().items.len(), 8, "no write lost");
    }

    #[test]
    fn migrates_old_single_file() {
        let dir = tmpdir("migrate");
        let v1 = r#"{"version":2,"next_id":4,"items":[
            {"id":2,"kind":"Q","text":"old?","quadrant":null,"suggest":2,"source":"agent","done":false,"created":5},
            {"id":3,"kind":"T","title":"finished","quadrant":1,"source":"human","done":true,"created":5,"done_at":9}]}"#;
        std::fs::write(dir.join(".ike-grid.json"), v1).unwrap();
        migrate(&dir).unwrap();
        assert!(!dir.join(".ike-grid.json").exists());
        let s = Store::load(&Store::path_in(&dir)).unwrap();
        let i = s.find(2).unwrap();
        assert_eq!((i.title.as_str(), i.suggest), ("old?", Some(2)));
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.archive[0].title, "finished", "done tasks go to the archive");
        assert_eq!(s.archive[0].archived_at, Some(9));
        assert_eq!(s.next_id, 4);
    }

    #[test]
    fn questions_text_round_trip() {
        let qs = vec![
            Question { question: "Which db?".into(), answer: "Postgres.\nWe run it already.".into() },
            Question { question: "Deadline?".into(), answer: String::new() },
        ];
        let t = questions_to_text(&qs);
        assert_eq!(t, "Q: Which db?\nA: Postgres.\nWe run it already.\n\nQ: Deadline?\nA:");
        assert_eq!(questions_from_text(&t), qs);
        let loose = questions_from_text("why?\na: because\n\nq:\n");
        assert_eq!(loose, vec![Question { question: "why?".into(), answer: "because".into() }]);
    }
}
