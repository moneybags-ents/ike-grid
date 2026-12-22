mod assets;
mod editor;
mod guide;
mod history;
mod json;
mod keys;
mod store;
mod term;
mod tui;

use json::Json;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use store::{
    assets_from_json, data_dir, parse_line, parse_quadrant, questions_from_json, questions_from_text, quadrant_name, Item, Parsed,
    Question, Res, Source, Store, WriteLock, LOCK, QUADRANTS,
};


/// Arguments after the global `-C` is taken out.
struct Args {
    pos: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(raw: Vec<String>, valued: &[&str]) -> Res<Args> {
        let mut a = Args { pos: Vec::new(), flags: Vec::new() };
        let mut it = raw.into_iter();
        let mut only_pos = false;
        while let Some(s) = it.next() {
            if only_pos || !s.starts_with("--") || s == "-" {
                if s == "--" {
                    only_pos = true;
                    continue;
                }
                a.pos.push(s);
                continue;
            }
            let (name, inline) = match s.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (s.clone(), None),
            };
            let name = name.trim_start_matches('-').to_string();
            if valued.contains(&name.as_str()) {
                let v = match inline {
                    Some(v) => v,
                    None => it.next().ok_or(format!("--{name} needs a value"))?,
                };
                a.flags.push((name, Some(v)));
            } else {
                a.flags.push((name, inline));
            }
        }
        Ok(a)
    }
    fn has(&self, f: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == f)
    }
    fn values(&self, f: &str) -> Vec<String> {
        self.flags.iter().filter(|(n, _)| n == f).filter_map(|(_, v)| v.clone()).collect()
    }
    fn only(&self, allowed: &[&str]) -> Res<()> {
        match self.flags.iter().find(|(n, _)| !allowed.contains(&n.as_str())) {
            Some((n, _)) => Err(format!("unknown option --{n}")),
            None => Ok(()),
        }
    }
}

fn main() {
    if let Err(e) = real_main() {
        eprintln!("ike-grid: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Res<()> {
    let mut raw: Vec<String> = std::env::args().skip(1).collect();
    let mut dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < raw.len() {
        let a = raw[i].clone();
        if a == "-C" || a == "--dir" {
            let v = raw.get(i + 1).ok_or("-C needs a folder")?.clone();
            dir = Some(v.into());
            raw.drain(i..i + 2);
        } else if let Some(v) = a.strip_prefix("--dir=").or(a.strip_prefix("-C=")) {
            dir = Some(v.into());
            raw.remove(i);
        } else if a == "--" {
            break;
        } else {
            i += 1;
        }
    }
    let first = raw.first().map(String::as_str);
    if matches!(first, Some("help")) || raw.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", help_text());
        return Ok(());
    }
    if matches!(first, Some("-V" | "--version" | "version")) {
        println!("ike-grid {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let dir = match dir {
        Some(d) => d,
        None => std::env::current_dir().map_err(|e| e.to_string())?,
    };
    let dir = std::path::absolute(&dir).map_err(|e| e.to_string())?;
    if !dir.is_dir() {
        return Err(format!("no such folder: {}", dir.display()));
    }
    store::migrate(&dir)?;
    let path = Store::path_in(&dir);
    let cmd = if raw.is_empty() { "tui".to_string() } else { raw.remove(0) };

    match cmd.as_str() {
        "tui" => {
            if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
                return Err("no terminal here. run `ike-grid open` to open the grid in a new window".into());
            }
            let folder = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let s = tui::run(path, data_dir(&dir).join(LOCK), folder)?;
            println!("{}", summary(&s));
        }
        "add" => cmd_add(&dir, &path, Args::parse(raw, &["detail", "question", "asset"])?)?,
        "attach" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            if a.pos.len() < 2 {
                return Err("usage: ike-grid attach <id> PATH|URL...".into());
            }
            let new = a.pos[1..].to_vec();
            check_assets(&dir, &new)?;
            edit(&path, id, |i| {
                for x in new {
                    if !i.assets.contains(&x) {
                        i.assets.push(x);
                    }
                }
                Ok(())
            })?;
        }
        "list" | "ls" => {
            let a = Args::parse(raw, &[])?;
            a.only(&["json", "all", "full"])?;
            print_grid(&Store::load(&path)?, a.has("json"), a.has("all"), a.has("full"));
        }
        "show" => {
            let a = Args::parse(raw, &[])?;
            a.only(&["json"])?;
            let s = Store::load(&path)?;
            let item = s.find(id_arg(a.pos.first())?).ok_or_else(|| no_item(a.pos.first()))?;
            if a.has("json") {
                println!("{}", item.to_json().pretty());
            } else {
                print!("{}", show_text(item, s.is_archived(item.id)));
            }
        }
        "set" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            let field = a.pos.get(1).ok_or("usage: ike-grid set <id> title|detail|questions TEXT|-")?;
            let text = text_arg(&a.pos[2..])?;
            edit(&path, id, |i| {
                match field.as_str() {
                    "title" => i.title = parse_line(&text).ok_or("empty title")?.text,
                    "detail" => i.detail = text.trim_end().to_string(),
                    "questions" => i.questions = questions_from_text(&text),
                    f => return Err(format!("unknown field `{f}` (title, detail, questions)")),
                }
                Ok(())
            })?;
        }
        "ask" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            if a.pos.len() < 2 {
                return Err("usage: ike-grid ask <id> QUESTION...".into());
            }
            let qs: Vec<String> = a.pos[1..].to_vec();
            let n = edit(&path, id, |i| {
                for q in &qs {
                    if !i.questions.iter().any(|x| x.question.eq_ignore_ascii_case(q.trim())) {
                        i.questions.push(Question { question: q.trim().to_string(), answer: String::new() });
                    }
                }
                Ok((i.questions.len(), i.open_questions()))
            })?;
            println!("#{id}: {} questions, {} unanswered", n.0, n.1);
        }
        "answer" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            let n: usize = a.pos.get(1).and_then(|s| s.parse().ok()).ok_or("usage: ike-grid answer <id> <n> TEXT|-")?;
            let text = text_arg(&a.pos[2..])?;
            edit(&path, id, |i| {
                let total = i.questions.len();
                let q = i.questions.get_mut(n.wrapping_sub(1)).ok_or(format!("#{id} has {total} questions"))?;
                q.answer = text.trim().to_string();
                Ok(())
            })?;
        }
        "move" | "mv" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            let to = a.pos.get(1).ok_or("usage: ike-grid move <id> <0-4>")?;
            let q = match to.as_str() {
                "0" | "inbox" => None,
                t => Some(parse_quadrant(t).ok_or(format!("unknown box `{t}` (0-4)"))?),
            };
            Store::update(&path, |s| {
                s.find(id).ok_or_else(|| no_item(a.pos.first()))?;
                if s.is_archived(id) {
                    return Err(format!("#{id} is archived; `ike-grid unarchive {id}` first"));
                }
                s.set_quadrant(id, q);
                Ok(())
            })?;
        }
        "comment" => {
            let a = Args::parse(raw, &[])?;
            let id = id_arg(a.pos.first())?;
            let text = text_arg(&a.pos[1..])?;
            Store::update(&path, |s| {
                if s.comment(id, &text, Source::Agent) {
                    Ok(())
                } else {
                    Err(if s.find(id).is_none() { no_item(a.pos.first()) } else { "empty comment".into() })
                }
            })?;
        }
        "archive" | "unarchive" | "rm" => {
            let a = Args::parse(raw, &[])?;
            let ids = a.pos.iter().map(|p| id_arg(Some(p))).collect::<Res<Vec<u32>>>()?;
            let missing = Store::update(&path, |s| {
                let mut missing = Vec::new();
                for &id in &ids {
                    let found = match cmd.as_str() {
                        "archive" => s.archive(id),
                        "unarchive" => s.unarchive(id),
                        _ => s.delete(id).is_some(),
                    };
                    if !found {
                        missing.push(format!("#{id}"));
                    }
                }
                Ok(missing)
            })?;
            if !missing.is_empty() {
                let where_ = match cmd.as_str() {
                    "archive" => " on the grid",
                    "unarchive" => " in the archive",
                    _ => "",
                };
                return Err(format!("no task {}{where_}", missing.join(", ")));
            }
        }
        "open" => {
            let a = Args::parse(raw, &[])?;
            a.only(&["json"])?;
            if session_open(&dir) {
                eprintln!("grid already open for this folder; waiting for it to close");
            } else {
                open_window(&dir)?;
                let start = Instant::now();
                while !session_open(&dir) {
                    if start.elapsed() > Duration::from_secs(30) {
                        return Err(format!(
                            "grid window did not start. ask the human to run `ike-grid` in {}",
                            dir.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
            wait_closed(&dir, Duration::from_secs(24 * 3600));
            print_result(&path, a.has("json"))?;
        }
        "wait" => {
            let a = Args::parse(raw, &["timeout"])?;
            a.only(&["json", "timeout"])?;
            let timeout: u64 = match a.values("timeout").last() {
                Some(t) => t.parse().map_err(|_| "--timeout takes seconds")?,
                None => 3600,
            };
            let limit = Duration::from_secs(timeout);
            let start = Instant::now();
            while !session_open(&dir) {
                if start.elapsed() > limit {
                    return Err(format!("no grid session opened within {timeout}s"));
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            if !wait_closed(&dir, limit.saturating_sub(start.elapsed())) {
                return Err(format!("grid still open after {timeout}s"));
            }
            print_result(&path, a.has("json"))?;
        }
        "keys" => {
            let (b, errs) = keys::Bindings::load(keys::rc_path());
            for e in errs {
                eprintln!("{e}");
            }
            for a in keys::ALL {
                println!("{:<12} {:<16} {}", a.name(), b.keys_label(*a), a.desc());
            }
            match &b.path {
                Some(p) => println!("\nrc file: {}{}", p.display(), if p.exists() { "" } else { " (not created yet)" }),
                None => println!("\nno home folder: bindings cannot be saved"),
            }
        }
        "bind" | "unbind" => {
            let line = format!("{cmd} {}", raw.join(" "));
            let (mut b, _) = keys::Bindings::load(keys::rc_path());
            b.apply_line(&line)?;
            let p = b.save()?;
            println!("saved {}", p.display());
        }
        other => return Err(format!("unknown command `{other}`. run `ike-grid --help`")),
    }
    Ok(())
}

fn id_arg(s: Option<&String>) -> Res<u32> {
    let s = s.ok_or("missing task id")?;
    s.trim_start_matches('#').parse().map_err(|_| format!("not a task id: `{s}`"))
}

fn no_item(s: Option<&String>) -> String {
    format!("no task #{}", s.map(|s| s.trim_start_matches('#')).unwrap_or("?"))
}

/// Text from the arguments, or stdin when it is `-` (or missing and stdin is piped).
fn text_arg(rest: &[String]) -> Res<String> {
    if rest.is_empty() || rest == ["-"] {
        if rest.is_empty() && std::io::stdin().is_terminal() {
            return Err("missing text (pass it, or `-` to read stdin)".into());
        }
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).map_err(|e| e.to_string())?;
        return Ok(buf);
    }
    Ok(rest.join(" "))
}

/// Load, change one task, save (under the write lock).
fn edit<T>(path: &Path, id: u32, f: impl FnOnce(&mut Item) -> Res<T>) -> Res<T> {
    Store::update(path, |s| f(s.find_mut(id).ok_or(format!("no task #{id}"))?))
}

/// What the agent gets when the human closes the grid: everything, then what to do next.
fn print_result(path: &Path, json: bool) -> Res<()> {
    print_grid(&Store::load(path)?, json, false, true);
    let next = "\"me\" (1, 2) is whoever sorted the grid; \"agent\" (3, 4) is the agent doing the work. Next: act on the comments and answers above. Everything in 3 agent now is approved \
                (yes, do this): start it now, top first, without asking again; \
                where a question has no answer or comment, decide it yourself and say so. \
                Don't do the 4 agent later tasks: log each as Deleted, then archive it. \
                Record the decisions (what was decided, why, task id) in docs/decision-log.md \
                in the repo; create it if missing.";
    if json {
        eprintln!("{next}");
    } else {
        println!("\n{next}");
    }
    Ok(())
}

/// Every local asset must exist now, so the human never gets a dead link.
fn check_assets(dir: &Path, list: &[String]) -> Res<()> {
    if let Some(a) = list.iter().find(|a| assets::is_network(a)) {
        return Err(format!("network paths are not allowed: {a} (copy the file into {})", dir.display()));
    }
    match list.iter().find(|a| !assets::is_url(a) && !assets::resolve(dir, a).is_file()) {
        Some(a) => Err(format!("no such asset file: {a} (paths are relative to {})", dir.display())),
        None => Ok(()),
    }
}

/// Every task an agent adds says in one line what is being decided or changed.
fn need_summary(source: Source, title: &str, detail: &str) -> Res<()> {
    if source == Source::Agent && detail.trim().is_empty() {
        return Err(format!(
            "`{title}` needs a detail: at least one line saying what is decided or changed. nothing was added"
        ));
    }
    Ok(())
}

fn cmd_add(dir: &Path, path: &Path, a: Args) -> Res<()> {
    a.only(&["agent", "json", "detail", "question", "asset"])?;
    let source = if a.has("agent") { Source::Agent } else { Source::Human };
    let _lock = WriteLock::take(path)?;
    let mut s = Store::load(path)?;
    let (mut added, mut dup) = (Vec::new(), Vec::new());
    let mut put = |s: &mut Store, p: Parsed, detail: String, qs: Vec<Question>, assets: Vec<String>, extra: Vec<(String, Json)>| match s
        .add(p.clone(), source)
    {
        Some(id) => {
            let i = s.find_mut(id).unwrap();
            i.detail = detail;
            i.questions = qs;
            i.assets = assets;
            i.extra = extra;
            added.push(format!("#{id}"));
        }
        None => dup.push(format!("#{}", s.duplicate_of(&p).unwrap_or(0))),
    };
    if a.has("json") {
        if !a.pos.is_empty() || a.has("detail") || a.has("question") || a.has("asset") {
            return Err("--json reads everything from stdin; no other arguments".into());
        }
        let mut buf = String::new();
        std::io::stdin().read_to_string(&mut buf).map_err(|e| e.to_string())?;
        let v = Json::parse(&buf)?;
        let objs = match &v {
            Json::Arr(a) => a.clone(),
            o => vec![o.clone()],
        };
        for o in objs {
            let title = o.get("title").or(o.get("text")).and_then(Json::as_str).ok_or("each task needs a \"title\"")?;
            let mut p = parse_line(title).ok_or("empty title")?;
            let quad = o.get("quadrant").or(o.get("suggest")).or(o.get("box")).and_then(Json::as_u64);
            if let Some(q) = quad.filter(|q| (1..=4).contains(q)) {
                p.quadrant = Some(q as u8);
            }
            let detail = o.get("detail").and_then(Json::as_str).unwrap_or("").to_string();
            let qs = o.get("questions").and_then(Json::as_arr).map(questions_from_json).unwrap_or_default();
            let files = o.get("assets").and_then(Json::as_arr).map(assets_from_json).unwrap_or_default();
            need_summary(source, &p.text, &detail)?;
            check_assets(dir, &files)?;
            // Any other key (an add-on's) is stored on the task as it is.
            let extra = store::unknown_keys(
                &o,
                &["title", "text", "quadrant", "suggest", "box", "detail", "assets", "questions", "id", "comments", "source", "created"],
            );
            put(&mut s, p, detail, qs, files, extra);
        }
    } else {
        let lines: Vec<String> = if a.pos.is_empty() || a.pos == ["-"] {
            if a.values("detail").iter().any(|d| d == "-") {
                return Err("--detail - reads stdin, so give the task as an argument".into());
            }
            let mut buf = String::new();
            std::io::stdin().read_to_string(&mut buf).map_err(|e| e.to_string())?;
            buf.lines().map(str::to_string).collect()
        } else {
            a.pos.clone()
        };
        let parsed: Vec<Parsed> = lines.iter().filter_map(|l| parse_line(l)).collect();
        let extra = a.has("detail") || a.has("question") || a.has("asset");
        if extra && parsed.len() != 1 {
            return Err("--detail / --question / --asset go with exactly one task".into());
        }
        let detail = match a.values("detail").last() {
            Some(d) if d == "-" => text_arg(&["-".to_string()])?,
            Some(d) => d.clone(),
            None => String::new(),
        };
        let qs: Vec<Question> = a
            .values("question")
            .into_iter()
            .filter(|q| !q.trim().is_empty())
            .map(|q| Question { question: q.trim().to_string(), answer: String::new() })
            .collect();
        let files = a.values("asset");
        check_assets(dir, &files)?;
        for p in parsed {
            need_summary(source, &p.text, &detail)?;
            put(&mut s, p, detail.trim_end().to_string(), qs.clone(), files.clone(), Vec::new());
        }
    }
    s.save(path)?;
    let mut out = format!("added {}", if added.is_empty() { "nothing".into() } else { added.join(" ") });
    if !dup.is_empty() {
        out.push_str(&format!(" (already there: {})", dup.join(" ")));
    }
    println!("{out}");
    Ok(())
}

fn show_text(i: &Item, archived: bool) -> String {
    let mut out = format!("#{} {}\n", i.id, i.title);
    let place = match (archived, i.quadrant, i.suggest) {
        (true, _, _) => "archived".to_string(),
        (_, Some(q), _) => format!("{q} {}", quadrant_name(q)),
        (_, None, Some(q)) => format!("inbox (suggested: {q} {})", quadrant_name(q)),
        _ => "inbox".into(),
    };
    out.push_str(&format!("box: {place}\n"));
    out.push_str(&details_text(i));
    out
}

/// Detail, questions with answers, and comments, indented.
fn details_text(i: &Item) -> String {
    let mut out = String::new();
    let indent = |t: &str, pad: &str| t.replace('\n', &format!("\n{pad}"));
    if !i.detail.is_empty() {
        out.push_str(&format!("\ndetail:\n  {}\n", indent(&i.detail, "  ")));
    }
    if !i.assets.is_empty() {
        out.push_str("\nassets:\n");
        for a in &i.assets {
            out.push_str(&format!("  {a}\n"));
        }
    }
    if !i.questions.is_empty() {
        out.push_str("\nquestions:\n");
        for (n, q) in i.questions.iter().enumerate() {
            out.push_str(&format!("  {}. {}\n", n + 1, indent(&q.question, "     ")));
            if q.answer.is_empty() {
                out.push_str("     (unanswered)\n");
            } else {
                out.push_str(&format!("     → {}\n", indent(&q.answer, "       ")));
            }
        }
    }
    if !i.comments.is_empty() {
        out.push_str("\ncomments:\n");
        for c in &i.comments {
            let who = if c.by == Source::Agent { "agent" } else { "human" };
            out.push_str(&format!("  {who} ({}): {}\n", store::fmt_time(c.at), indent(&c.text, "    ")));
        }
    }
    out
}

/// A live session rewrites the lock every 2s; older than 10s means it died.
fn session_open(dir: &Path) -> bool {
    std::fs::metadata(data_dir(dir).join(LOCK))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(10))
}

fn wait_closed(dir: &Path, limit: Duration) -> bool {
    let start = Instant::now();
    while session_open(dir) {
        if start.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    true
}

/// Launch the grid in a new terminal window. Returns once launched; callers
/// track the session through the lock file, since `wt.exe` returns at once.
#[cfg(windows)]
fn open_window(dir: &Path) -> Res<()> {
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let on_path =
        |name: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    let mut cmd = if on_path("wt.exe") {
        let mut c = Command::new("wt.exe");
        c.args(["-w", "new", "new-tab", "--title", "Ike Grid"]);
        c
    } else {
        // `start` gives the program a fresh console rather than our redirected handles.
        let mut c = Command::new("cmd");
        c.args(["/c", "start", "Ike Grid"]);
        c
    };
    cmd.arg(&exe).arg("-C").arg(dir).arg("tui");
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.status().map_err(|e| format!("opening a terminal window: {e}"))?;
    Ok(())
}

#[cfg(not(windows))]
fn open_window(dir: &Path) -> Res<()> {
    if std::env::var_os("TMUX").is_none() {
        return Err(format!("no window to open outside tmux. ask the human to run `ike-grid` in {}", dir.display()));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cmd = format!("'{}' -C '{}' tui", exe.display(), dir.display());
    std::process::Command::new("tmux")
        .args(["new-window", "-n", "ike-grid", &cmd])
        .status()
        .map_err(|e| format!("running tmux: {e}"))?;
    Ok(())
}

fn summary(s: &Store) -> String {
    let n = |q: Option<u8>| s.in_list(q).len();
    let mut parts: Vec<String> =
        QUADRANTS.iter().map(|(id, name, _)| format!("{} {}", n(Some(*id)), name.to_lowercase())).collect();
    parts.push(format!("{} inbox", n(None)));
    format!("ike-grid: {}", parts.join(" · "))
}

/// The grid in priority order. `full` adds questions, answers and comments
/// under each task (what `open` / `wait` print for the agent); `all` adds the archive.
fn print_grid(s: &Store, json: bool, all: bool, full: bool) {
    let lists: Vec<(String, Vec<&Item>)> = std::iter::once(None)
        .chain(QUADRANTS.iter().map(|q| Some(q.0)))
        .map(|q| {
            let key = q.map(|q| quadrant_name(q).to_lowercase().replace(' ', "_")).unwrap_or("inbox".into());
            (key, s.in_list(q))
        })
        .chain(all.then(|| ("archive".to_string(), s.archive.iter().collect())))
        .collect();
    if json {
        let obj = lists.iter().map(|(k, items)| (k.clone(), Json::Arr(items.iter().map(|i| i.to_json()).collect()))).collect();
        println!("{}", Json::Obj(obj).pretty());
        return;
    }
    for (n, (_, items)) in lists.iter().enumerate() {
        if n == 0 && items.is_empty() {
            continue;
        }
        let head = match n {
            0 => "Inbox (not yet prioritised)".to_string(),
            5 => "Archive (off the grid)".to_string(),
            q => format!("{q} {}", quadrant_name(q as u8)),
        };
        println!("{head}");
        if items.is_empty() {
            println!("  -");
        }
        for i in items {
            let sug = i.suggest.map(|q| format!("  (suggested: {q} {})", quadrant_name(q))).unwrap_or_default();
            let mut extra = Vec::new();
            if !i.assets.is_empty() {
                let n = i.assets.len();
                extra.push(format!("{n} asset{}", if n == 1 { "" } else { "s" }));
            }
            if !i.questions.is_empty() {
                let n = i.questions.len();
                extra.push(format!("{n} question{}, {} unanswered", if n == 1 { "" } else { "s" }, i.open_questions()));
            }
            if !i.comments.is_empty() {
                let n = i.comments.len();
                extra.push(format!("{n} comment{}", if n == 1 { "" } else { "s" }));
            }
            let extra = if extra.is_empty() || full { String::new() } else { format!("  [{}]", extra.join(", ")) };
            println!("  #{} {}{sug}{extra}", i.id, i.title);
            if !full && !i.summary().is_empty() {
                println!("      {}", i.summary());
            }
            if full {
                for l in details_text(i).lines().filter(|l| !l.is_empty()) {
                    println!("  {l}");
                }
            }
        }
    }
}

/// `--help`: commands, then how to use it, then the current keys.
fn help_text() -> String {
    let (b, _) = keys::Bindings::load(keys::rc_path());
    let mut out = format!("{}\n\n{}\n{}\nKEYS\n", guide::INTRO, guide::USAGE, guide::GUIDE);
    for a in keys::ALL {
        out.push_str(&format!("  {:<12} {:<14} {}\n", a.name(), b.keys_label(*a), a.desc()));
    }
    out
}
