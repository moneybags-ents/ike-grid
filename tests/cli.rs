//! The command line as an agent uses it: plain processes, stdin, stdout, exit codes.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ike-grid-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn run(d: &PathBuf, args: &[&str], stdin: Option<&str>) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_ike-grid"));
    c.arg("-C").arg(d).args(args).env("IKE_GRID_RC", d.join("rc"));
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    drop(pipe);
    child.wait_with_output().unwrap()
}

fn ok(d: &PathBuf, args: &[&str], stdin: Option<&str>) -> String {
    let o = run(d, args, stdin);
    assert!(o.status.success(), "{args:?} failed: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn agent_round_trip() {
    let d = dir("roundtrip");
    let out = ok(&d, &["add", "--agent", "add caching !1", "--detail", "Cache user lookups.", "--question", "TTL?"], None);
    assert_eq!(out.trim(), "added #1");
    assert_eq!(ok(&d, &["add", "--agent", "which db?", "--detail", "Storage for sessions."], None).trim(), "added #2");
    // stdin lines
    assert_eq!(ok(&d, &["add"], Some("a\nb\nadd caching\n")).trim(), "added #3 #4 (already there: #1)");
    assert!(d.join(".ike-grid/grid.json").is_file());

    let show = ok(&d, &["show", "1"], None);
    assert!(show.contains("Cache user lookups.") && show.contains("1. TTL?") && show.contains("(unanswered)"), "{show}");
    assert!(show.contains("suggested: 1 me now"), "{show}");

    ok(&d, &["ask", "1", "Per user or global?"], None);
    ok(&d, &["answer", "#1", "1", "5 minutes"], None);
    ok(&d, &["set", "1", "detail", "-"], Some("Line one.\nLine two.\n"));
    ok(&d, &["set", "1", "title", "add a cache"], None);
    ok(&d, &["move", "1", "2"], None);
    ok(&d, &["comment", "1", "global is fine"], None);
    ok(&d, &["archive", "3"], None);
    assert!(!d.join(".ike-grid/archive.json").exists(), "one file holds grid and archive");
    let o = run(&d, &["move", "3", "1"], None);
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("archived"), "move on archived fails");

    let j = ok(&d, &["show", "1", "--json"], None);
    for want in [
        r#""title": "add a cache""#,
        r#""detail": "Line one.\nLine two.""#,
        r#""question": "TTL?""#,
        r#""answer": "5 minutes""#,
        r#""question": "Per user or global?""#,
        r#""quadrant": 2"#,
        r#""text": "global is fine""#,
        r#""by": "agent""#,
    ] {
        assert!(j.contains(want), "missing {want} in {j}");
    }
    assert!(!j.contains("\"done\"") && !j.contains("\"kind\""), "no status, no kind: {j}");
    let list = ok(&d, &["list"], None);
    assert!(list.contains("#1 add a cache"), "{list}");
    assert!(!list.contains("#3"), "archived hidden: {list}");
    let full = ok(&d, &["list", "--full"], None);
    assert!(full.contains("5 minutes") && full.contains("global is fine") && full.contains("Line two."), "{full}");
    assert!(full.contains("agent (20") && full.contains(" UTC): global is fine"), "comments are time-stamped: {full}");
    let all = ok(&d, &["list", "--all"], None);
    assert!(all.to_lowercase().contains("archive") && all.contains("#3 a"), "{all}");
    let lj = ok(&d, &["list", "--json"], None);
    assert!(lj.contains("\"me_later\"") && lj.contains("\"inbox\""), "{lj}");

    assert!(!run(&d, &["archive", "3"], None).status.success(), "already archived");
    ok(&d, &["unarchive", "3"], None);
    assert!(ok(&d, &["list"], None).contains("#3 a"));

    ok(&d, &["set", "1", "questions", "-"], Some("Q: only one now?\nA: yes"));
    assert!(ok(&d, &["show", "1"], None).contains("→ yes"));
    ok(&d, &["rm", "4"], None);
    assert!(!ok(&d, &["list"], None).contains("#4"));
}

#[test]
fn add_json() {
    let d = dir("json");
    let input = r#"[
        {"title": "Fix login", "detail": "Token expires early.", "questions": ["Repro steps?"], "quadrant": 1},
        {"title": "Which cache?", "detail": "For user lookups.", "github": {"issue": 42}}
    ]"#;
    assert_eq!(ok(&d, &["add", "--agent", "--json"], Some(input)).trim(), "added #1 #2");
    ok(&d, &["move", "2", "3"], None);
    let j = ok(&d, &["list", "--json"], None);
    assert!(j.contains(r#""issue": 42"#), "add-on keys are kept: {j}");
    assert!(j.contains(r#""suggest": 1"#), "agent quadrant is a suggestion: {j}");
    assert!(j.contains(r#""question": "Repro steps?""#));
}

#[test]
fn agent_tasks_need_a_line_of_context_and_real_assets() {
    let d = dir("context");
    for (args, stdin) in [
        (&["add", "--agent", "bare"][..], None),
        (&["add", "--agent", "--json"], Some(r#"[{"title": "a", "detail": "x"}, {"title": "bare"}]"#)),
        (&["add", "--agent", "a", "--detail", "x", "--asset", "gone.png"], None),
    ] {
        assert!(!run(&d, args, stdin).status.success(), "{args:?}");
    }
    assert!(!ok(&d, &["list", "--all"], None).contains("#"), "nothing was added");
    std::fs::write(d.join("hero.png"), "x").unwrap();
    ok(&d, &["add", "--agent", "Use hero.png?", "--detail", "New banner.", "--asset", "hero.png"], None);
    ok(&d, &["attach", "1", "https://x.test/v.mp4", "hero.png"], None);
    assert!(!run(&d, &["attach", "1", "gone.png"], None).status.success());
    let list = ok(&d, &["list"], None);
    assert!(list.contains("New banner.") && list.contains("2 assets"), "{list}");
    let full = ok(&d, &["list", "--full"], None);
    assert!(full.contains("assets:") && full.contains("https://x.test/v.mp4"), "{full}");
}

#[test]
fn migrates_the_old_single_file() {
    let d = dir("migrate");
    std::fs::write(
        d.join(".ike-grid.json"),
        r#"{"next_id": 3, "items": [
            {"id": 1, "text": "T: old task", "quadrant": 1, "source": "human", "created": 1},
            {"id": 2, "text": "T: finished", "quadrant": 2, "done": true, "done_at": 5, "source": "human", "created": 1}
        ]}"#,
    )
    .unwrap();
    let list = ok(&d, &["list", "--all"], None);
    assert!(!d.join(".ike-grid.json").exists() && d.join(".ike-grid/grid.json").is_file());
    assert!(list.contains("#1") && list.contains("old task"), "{list}");
    assert!(list.contains("#2") && list.contains("finished"), "{list}");
    assert!(!ok(&d, &["list"], None).contains("finished"), "done tasks are archived");
    assert_eq!(ok(&d, &["add", "new"], None).trim(), "added #3", "ids carry on");
}

#[test]
fn errors_exit_nonzero() {
    let d = dir("errors");
    for args in [
        &["show", "9"][..],
        &["frobnicate"],
        &["move", "1", "7"],
        &["add", "a", "b", "--detail", "x"],
        &["bind", "x", "nope"],
        &["list", "--bogus"],
        &["archive", "9"],
        &["comment", "9", "hi"],
    ] {
        let o = run(&d, args, None);
        assert!(!o.status.success(), "{args:?} should fail");
        assert!(String::from_utf8_lossy(&o.stderr).starts_with("ike-grid: "), "{args:?}");
    }
    let o = run(&d, &[], None);
    assert!(!o.status.success(), "no terminal → error, not a hang");
}

#[test]
fn keys_and_bind() {
    let d = dir("keys");
    let out = ok(&d, &["keys"], None);
    assert!(out.contains("detail") && out.contains("not created yet"), "{out}");
    ok(&d, &["bind", "X", "archive"], None);
    ok(&d, &["unbind", "Q"], None);
    let rc = std::fs::read_to_string(d.join("rc")).unwrap();
    assert!(rc.contains("bind X archive") && rc.contains("unbind Q"), "{rc}");
    let out = ok(&d, &["keys"], None);
    assert!(out.lines().any(|l| l.starts_with("archive") && l.contains("a X")), "{out}");
}

#[test]
fn help_works_without_a_grid() {
    let d = dir("help");
    assert!(ok(&d, &["--help"], None).contains("add [--agent]"));
}
