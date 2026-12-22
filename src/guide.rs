//! Help text, shared by `ike-grid --help` and the in-app `?` screen.
//! The README's "How to use" section follows GUIDE; a test checks the headings.

pub const INTRO: &str = "ike-grid: an Eisenhower priority grid for processing tasks, one per folder.";

pub const GUIDE: &str = "\
HOW IT WORKS
  One grid per folder, kept in .ike-grid/. Everything on it is a task,
  including a question an agent needs answered. New tasks land in the
  Inbox; you file each into a box:
                 now          later
    me      1 me now     2 me later
    agent   3 agent now  4 agent later
  me: whoever runs the grid and sorts it, a human or an agent.
  agent: an agent that does the work without the sorter.
  3 agent now: the agent starts on these when you quit the grid.
  4 agent later: not done; the agent logs each as Deleted.
  Order inside a box is priority: the top task comes first.
  When a task needs no more attention, archive it (a): it leaves the grid
  for the archive list and is ignored from then on. There is no status.

TASKS
  title      one line, shown in the grid
  detail     the context needed to act on the task. ≡ marks it
  questions  questions for the human, each with an answer.
             ?2 = two unanswered, ?✓ = all answered
  comments   notes on the task, mostly the human's for the agent, each
             time-stamped. ✎2 marks them
  assets     files or URLs to look at before deciding. ▣2 marks them
  An agent can suggest a box (→ 1 me now?): a number files it there or
  elsewhere.

SAYING YES
  Enter means \"yes, do this\". It files the task into 3 agent now, so the
  agent does it, and answers \"yes\" to its unanswered yes/no questions.
  u undoes both. For work only you can do, use 1 or 2 instead. One exception:
  on a task suggested for 4 agent later, Enter files it there.
  Agents word every title so that \"yes, do this\" answers it.

APPROVING ASSETS
  A task with assets opens the preview by itself. o opens them in your
  viewer (Ctrl+O in the full-screen view); their paths are clickable.
  Terminals that draw Sixel (Windows Terminal 1.22+) also show images and
  a video frame in place, if ffmpeg is on PATH.

READING AND COMMENTING
  Space opens the whole task full screen with a comment box at the bottom.
  Type, or dictate with your operating system's dictation shortcut
  (Windows: Win+H; macOS: press Fn twice or the mic key); dictated words
  arrive as typing. Enter starts a new line. Esc keeps what you wrote and
  closes. Each task has one comment in progress (a draft, ✎ draft): Space
  opens it again in the box. When you quit the grid, each draft becomes a
  comment on its task, stamped with the time you last edited it, and goes
  back to the agent. Empty the box to drop a draft.
  v shows a smaller preview between the inbox and the grid.

EDITING
  t edits the title on the bottom line with vim keys (starts in insert
  mode; Esc for normal mode, Enter saves, Esc again cancels).
  d, q and e open your editor full screen ($VISUAL, $EDITOR, else vim or
  vi) on the detail, the questions, or the whole task as JSON. Save and
  quit to apply. Quit without saving (:q!) or with an error (:cq) to
  discard. Questions are edited as pairs:
      Q: Which database?
      A: Postgres, we run it already.
  u undoes any change made since the grid was opened, Ctrl+R redoes.

FOR AGENTS
  \"me\" is whoever runs the grid and sorts it, a human or an agent;
  \"agent\" is an agent that does the work without the sorter. When a human
  sorts, you are \"agent\"; when you sort, 1 and 2 are yours.
  Each task is read and acted on separately, so its detail carries the
  context needed to act on it, and nothing more:
  - Every task needs a detail. Its first line is shown under the title: one
    sentence saying what is being decided or changed.
  - Word the title so \"yes, do this\" answers it: the action or your
    recommendation (\"Use server sessions for /api auth?\"), never an open
    choice (\"JWT or sessions?\"). This covers asking permission to go ahead.
  - Start a yes/no question with OK to / Should / Can / Is, one per
    question, with no \"or\": Enter answers it \"yes\".
  - Attach what the human must see to decide: --asset PATH|URL.
  - Assume the human knows the project and the high- and medium-level plan.
  - Include only low-level facts that bear directly on this task: file
    paths, function names, the exact error, the option you recommend.
  - Be succinct: a few short lines. No background, no restating the title.
  - A question for the human goes in the task's questions. A question
    that stands alone is a task whose title is the question.
  When the human is done: `ike-grid list --full` (or `show <id>`) returns
  the order, the details, answers and comments. Act on comments; don't ask
  about archived tasks. Reply to a comment with `ike-grid comment`.
  - 3 agent now: start work on these right away, top first. Where a
    question has no answer or comment, make the decision yourself, say so
    in the chat and record it in the decision log.
  - 4 agent later: don't do them. Log each as Deleted in the decision log,
    then archive it.
  - 1 me now and 2 me later wait until the human says what to start.
  Then record the decisions in docs/decision-log.md in the repo (create
  it if missing): newest first, one entry per decision, with the date,
  what was decided, why, and the task id.

WORKING WITH AN AGENT
  1. The agent adds tasks:  ike-grid add --agent --json  (JSON on stdin)
  2. It runs `ike-grid open`: the grid opens in a new window (tmux or
     Windows Terminal) and the command waits until you quit, then prints
     the grid with answers and comments. Or you run `ike-grid` yourself.
  3. You file tasks, answer questions, comment, archive, quit with Q.
  The open grid reloads when the files change, so new tasks appear live.

CHANGING KEYS
  In the grid: type :keys. From a shell: ike-grid bind <key> <action>.
  Saved in ~/.ike-gridrc (only the changes from the defaults).

FILES
  .ike-grid/grid.json      the tasks: the grid and the archive, in one file
  .ike-grid/session.json   the current or last session: undo / redo, drafts
  .ike-grid/lock           exists while a grid is open
  .ike-grid/write.lock     held for the moment a process saves
  Keys ike-grid does not know (an add-on's) are kept, on tasks and at the
  top of grid.json.
";

pub const USAGE: &str = "\
Usage: ike-grid [-C <folder>] [command]

With no command, opens the grid full screen in this terminal (like vim);
quitting returns to the shell.

Tasks
  add [--agent] [TITLE...]          add tasks, one per argument (stdin lines if none)
      --detail TEXT|-                 with one TITLE: its detail (- reads stdin)
      --question TEXT                 with one TITLE: a question for the human (repeatable)
      --asset PATH|URL                with one TITLE: something to look at (repeatable)
      --json                          read JSON from stdin: one task or an array (see below)
      --agent                         a box (!1-!4 or quadrant) becomes a suggestion
  list [--json] [--full] [--all]    the grid in priority order. --full: with answers
                                    and comments; --all: with the archive
  show <id> [--json]                one task with its detail, questions and comments
  set <id> title|detail|questions TEXT|-
                                    replace a field (questions as \"Q: ..\" / \"A: ..\" lines)
  ask <id> QUESTION...              add questions to a task
  attach <id> PATH|URL...           add assets to a task
  answer <id> <n> TEXT|-            answer question n (1-based)
  comment <id> TEXT|-               add a comment (as the agent)
  move <id> <0-4>                   file into a box (0 = inbox)
  archive <id>... | unarchive <id>... | rm <id>...

Sessions
  open [--json]                     open the grid in a new window (tmux / Windows
                                    Terminal), wait for it to close, print it
  wait [--timeout S] [--json]       wait for an open grid here to close, print it

Keys
  keys                              list actions, their keys and the rc file
  bind <key> <action> | unbind <key>

  -C <folder>   another folder's grid      -h, --help   this text

Task JSON (list --json, show --json, add --json)
  {\"id\": 3, \"title\": \"Cache user lookups\",
   \"detail\": \"src/users.rs:get_user hits the DB per request. Suggest a 5 min LRU.\",
   \"questions\": [{\"question\": \"Per user or global?\", \"answer\": \"\"}],
   \"comments\": [{\"text\": \"global is fine\", \"by\": \"human\", \"at\": 1796405313}],
   \"assets\": [\"art/hero.png\"],
   \"quadrant\": null, \"suggest\": 1, \"source\": \"agent\", \"created\": 1796405000}
  quadrant: null = inbox, 1-4 = box. add --json takes title, detail,
  assets, questions (strings or objects) and quadrant; other keys are stored
  as given. add --agent requires detail. Asset paths are relative to the folder.
  open / wait end with what to do next: start 3 agent now, log 4 agent later, record
  decisions in docs/decision-log.md.
  Output: \"added #3 #4\", plus \"(already there: #2)\" for duplicates.
  Errors go to stderr as \"ike-grid: ...\" with exit code 1.
";

#[cfg(test)]
mod tests {
    /// The README's "How to use" section has a heading for each GUIDE section.
    #[test]
    fn readme_follows_guide() {
        let readme = include_str!("../README.md").to_lowercase();
        for l in super::GUIDE.lines().filter(|l| !l.is_empty() && !l.starts_with(' ')) {
            let h = format!("### {}", l.to_lowercase());
            assert!(readme.contains(&h), "README is missing `{h}`");
        }
    }

    /// Owner rule (0.6): agents start 3 agent now tasks, deciding unanswered questions
    /// themselves, and log 4 agent later tasks as Deleted without doing them. Every place
    /// an agent reads its instructions says so.
    #[test]
    fn agents_start_delegate_and_log_delete() {
        let skill = include_str!("../skill/ike_grid/SKILL.md");
        let readme = include_str!("../README.md");
        for (name, text) in [("GUIDE", super::GUIDE), ("README", readme), ("SKILL.md", skill)] {
            let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for want in [
                "3 agent now: start work on these right away",
                "make the decision yourself",
                "Enter means \"yes, do this\"",
                "\"me\" is whoever runs the grid and sorts it",
                "4 agent later: don't do them",
                "Log each as Deleted in the decision log",
            ] {
                assert!(flat.contains(want), "{name} is missing `{want}`");
            }
        }
    }
}
