# Ike Grid

An Eisenhower priority grid in the terminal, one per folder. Run `ike-grid` in a folder and it takes over that terminal full screen, like vim, with everything you sorted in earlier sessions plus an inbox of new tasks. Quitting returns you to the shell.

It is built for two situations: you sorting your own work, and you and a coding agent sorting what is left in a session. The agent writes its open tasks to the inbox, each with an optional detail and questions for you; you file them into the four boxes, answer, comment, and archive what needs no attention; the agent reads the result back and works in that order.

## No dependencies

Rust standard library only. `[dependencies]` is empty and `Cargo.lock` lists just this crate, so `cargo build --offline` works on a machine that has never reached crates.io. JSON, argument parsing, the terminal layer and the one-line vim input are all in `src/`.

What it calls at runtime, all optional:

- `ffmpeg`: decodes images and video frames for inline previews.
- Your editor (`$VISUAL`, `$EDITOR`, else `vim` / `nvim` / `vi`, else Git for Windows' vim, else `notepad`): when you edit a detail, questions or a whole task.
- `tmux` (Unix) or `wt.exe` / `cmd start` (Windows): only for `ike-grid open`, which opens a new window.
- The C library std already links (`tcgetattr`, `poll`, `ioctl`) on Unix, `kernel32` console calls on Windows: raw mode and window size.

No network access, no package managers.

## Install

```sh
cargo xtask install
```

This builds the release binary, runs the tests, then copies the binary over every `ike-grid` on your PATH (into `~/.cargo/bin` if there is none yet) and copies `skill/ike_grid` to `~/.claude/skills/ike_grid` (or `$CLAUDE_CONFIG_DIR/skills/`), so `/ike_grid` works in Claude Code in any folder. Run it again after pulling changes. A copy that is running when you install is renamed to `ike-grid.exe.old` and removed on the next install.

The helper lives in `xtask/`, also std only. Without it: `cargo install --path .` and `cp -r skill/ike_grid ~/.claude/skills/`.

## How to use

The same text is in `ike-grid --help` and on the in-app help screen (`?`).

### How it works

One grid per folder, kept in `.ike-grid/`. Everything on it is a task, including a question an agent needs answered. New tasks land in the Inbox; you file each into a box:

| | now | later |
| --- | --- | --- |
| **me** | 1 me now | 2 me later |
| **agent** | 3 agent now: the agent starts on these when you quit the grid | 4 agent later: not done, logged as Deleted |

"me" is whoever runs the grid and sorts it, a human or an agent; "agent" is an agent that does the work without the sorter. "now" is urgent, "later" is not. Order inside a box is priority: the top task comes first. Raise and lower with `K` and `J`.

When a task needs no more attention, archive it (`a`): it leaves the grid for the archive list and is ignored from then on. There is no status field.

### Tasks

- **title**: one line, shown in the grid.
- **detail**: the context needed to act on the task. `≡` marks it.
- **questions**: questions for the human, each with an answer. `?2` = two unanswered, `?✓` = all answered.
- **comments**: notes on the task, mostly yours for the agent, each time-stamped. `✎2` marks them.
- **assets**: files or URLs to look at before deciding. `▣2` marks them.
- An agent can suggest a box (`→ 1 me now?`): a number files it there or elsewhere.

### Saying yes

Enter means "yes, do this". It files the task into 3 agent now, so the agent does it, and answers "yes" to its unanswered yes/no questions; `u` undoes both. For work only you can do, use `1` or `2` instead. One exception: on a task suggested for 4 agent later, Enter files it there. Agents word every title so that "yes, do this" answers it.

### Approving assets

A task with assets opens the preview by itself. `o` opens them in your viewer (`Ctrl+O` in the full-screen view), and their paths are clickable. Terminals that draw Sixel, such as Windows Terminal 1.22 and later, also show images and a video frame in place when `ffmpeg` is on your PATH. Set `IKE_GRID_IMAGES=off` to turn pictures off.

### Reading and commenting

- `Space` opens the whole task full screen (title, box, detail, questions, comments) with a comment box at the bottom.
- Type, or dictate with the OS speech-to-text shortcut (Windows: `Win+H`; macOS: `Fn` twice or the mic key). Dictated words arrive as typing.
- `Enter` starts a new line, for longer comments and dictation. `Esc` keeps what you wrote and closes. Every key goes into the box, so grid keys don't fire while you write.
- One comment in progress per task (a draft, `✎ draft` in the grid). `Space` opens it again in the box at the bottom. Empty the box to drop it.
- When you quit the grid, each draft becomes a comment on its task (`by: human`, `at`: when you last edited it) and goes back to the agent. Drafts live in `session.json` until then, so a crash loses nothing: the next session saves them.
- `v` shows a smaller preview between the inbox and the grid, following the selection.

### Editing

- `t` edits the title on the bottom line with vim keys: starts in insert mode, `Esc` goes to normal mode, `Enter` saves, `Esc` again cancels. Text objects work (`ciw`, `da"`, `ci(` …).
- `d`, `q` and `e` hand the terminal to your editor (vim by default) on the detail, the questions, or the whole task as JSON. Save and quit to apply. Quit without saving (`:q!`) or with an error (`:cq`) to discard. If the JSON doesn't parse, the grid shows the error and Enter reopens the editor with your text.
- Questions are edited as pairs:

  ```text
  Q: Which database?
  A: Postgres, we run it already.

  Q: Deadline?
  A:
  ```

- `u` undoes any change made since the grid was opened, back to the start of the session; `Ctrl+R` redoes (as in vim). Tasks an agent added meanwhile are kept.

### For agents

"me" is whoever runs the grid and sorts it, a human or an agent; "agent" is an agent that does the work without the sorter. When a human sorts, you are "agent"; when you sort, 1 and 2 are yours.

Each task is read and acted on separately, so its detail carries the context needed to act on it, and nothing more:

- Every task needs a detail. Its first line is shown under the title: one sentence saying what is being decided or changed.
- Word the title so "yes, do this" answers it: the action or your recommendation ("Use server sessions for /api auth?"), never an open choice ("JWT or sessions?"). This covers asking permission to go ahead.
- Start a yes/no question with OK to / Should / Can / Is, one per question, with no "or": Enter answers it "yes".
- Attach what the human must see to decide: `--asset PATH|URL`.
- Assume the human knows the project and the high- and medium-level plan.
- Include only low-level facts that bear directly on this task: file paths, function names, the exact error, the option you recommend.
- Be succinct: a few short lines. No background, no restating the title.
- A question for the human goes in the task's `questions`. A question that stands alone is a task whose title is the question.

When the human is done, `ike-grid list --full` (or `show <id>`) returns the order, the details, answers and comments. Act on comments; don't ask about archived tasks. Reply to a comment with `ike-grid comment <id> TEXT`.

- 3 agent now: start work on these right away, top first. Where a question has no answer or comment, make the decision yourself, say so in the chat, and record it in the decision log.
- 4 agent later: don't do them. Log each as Deleted in the decision log, then archive it.
- 1 me now and 2 me later wait until the human says what to start.

Then record the decisions in `docs/decision-log.md` in the repo (create it if missing): newest first, one entry per decision, with the date, what was decided, why, and the task id. `open` and `wait` end with a reminder of these steps. Example: [`docs/decision-log.md`](docs/decision-log.md).

### Working with an agent

1. The agent adds tasks: `ike-grid add --agent --json` (JSON on stdin).
2. It runs `ike-grid open`: the grid opens in a new window (tmux or Windows Terminal) and the command waits until you quit, then prints the grid with answers and comments. Or you run `ike-grid` in your own terminal.
3. You file tasks, answer questions, comment, archive, and quit with `Q`.

The open grid reloads when the files change, so new tasks appear while you sort.

### Changing keys

In the grid, type `:keys`, pick an action with `j` / `k`, press Enter, then press the new key (`x` clears an action's keys, `r` resets it). From a shell: `ike-grid bind <key> <action>`, `ike-grid unbind <key>`, `ike-grid keys` to list them.

Both save to `~/.ike-gridrc` (`%USERPROFILE%\.ike-gridrc` on Windows; `$IKE_GRID_RC` overrides). It holds only the changes from the defaults:

```text
bind X archive
unbind Q
bind C-q quit
```

Key names: a single character (`x`, `X`, `?`), `Space`, `Enter`, `Esc`, `Tab`, `S-Tab`, `Up` `Down` `Left` `Right`, `S-Up` `S-Down`, `Home` `End` `PgUp` `PgDn` `Del` `Backspace`, `C-a`…`C-z`. `Ctrl+C` always quits.

### Files

| Path | Holds |
| --- | --- |
| `.ike-grid/grid.json` | the tasks: `items` (the grid) and `archive`, in one file so a save is one atomic rename |
| `.ike-grid/session.json` | the current or last session: undo / redo steps and comment drafts |
| `.ike-grid/lock` | exists while a grid is open; `open` / `wait` use it |
| `.ike-grid/write.lock` | held while a process loads, changes and saves, so the grid and an agent never overwrite each other |

Keys ike-grid does not know are kept as they are, on each task and at the top of `grid.json`, so add-ons can store their own data (`"github": {"issue": 42}`). `add --json` stores them too.

Add `.ike-grid/` to your `.gitignore`, or commit `grid.json` if you want the priorities shared. An old single-file `.ike-grid.json` is moved into the folder on first use; its done tasks go to the archive.

## Keys

| Key | Action |
| --- | --- |
| `j` `k` `h` `l` / arrows | move (j and k cross into the next box) |
| `Tab` / `Shift+Tab` | next / previous box |
| `g` / `G` | top / bottom of box |
| `1`–`4` | file the selected task |
| `0` / `i` | back to the inbox |
| `Enter` | yes, do this: file into 3 agent now and answer yes/no questions "yes" |
| `o` | open the task's assets (`Ctrl+O` in the full-screen view) |
| `J` `K` / `Shift+↓` `Shift+↑` | lower / raise priority |
| `n` | new task (`!1`–`!4` files it) |
| `Space` | open the task full screen and comment |
| `v` | preview |
| `t` | edit the title |
| `d` | edit the detail in your editor |
| `q` | edit / answer the questions in your editor |
| `e` | edit the whole task as JSON in your editor |
| `a` | archive (off the grid) |
| `x` / `Del` | delete |
| `u` / `Ctrl+Z` | undo |
| `Ctrl+R` | redo |
| `/` | search titles and details (`Esc` clears) |
| `:` | command line: `:q` quit, `:keys` rebind keys, `:help` |
| `?` | help: keyboard shortcuts, then this guide; `/` searches it, `n` / `N` next / previous |
| `Q` / `Ctrl+C` | quit |

## Commands

Everything is available from the shell, so agents can drive it without a terminal. `ike-grid --help` has the full list and the task JSON format.

| Command | What it does |
| --- | --- |
| `ike-grid` | open the grid in this terminal |
| `ike-grid add "…" "…"` | add one-liners (reads lines from stdin when none are given); prints the new ids |
| `ike-grid add "…" --detail TEXT --question TEXT` | one task with a detail and questions (`--detail -` reads stdin) |
| `ike-grid add --json` | tasks from JSON on stdin: `{title, detail?, questions?, quadrant?}` or an array |
| `ike-grid add --agent …` | any of the above, but the box becomes a suggestion instead of a placement |
| `ike-grid list [--json] [--full] [--all]` | the grid in priority order; `--full` adds answers and comments, `--all` the archive |
| `ike-grid show <id> [--json]` | one task with its detail, questions and comments |
| `ike-grid set <id> title\|detail\|questions TEXT\|-` | replace a field (`-` reads stdin) |
| `ike-grid ask <id> QUESTION…` | add questions to a task |
| `ike-grid attach <id> PATH\|URL…` | add assets to a task (`add` takes `--asset`) |
| `ike-grid answer <id> <n> TEXT\|-` | answer question n |
| `ike-grid comment <id> TEXT\|-` | add a comment as the agent |
| `ike-grid move <id> <0-4>` | file a task (0 = inbox) |
| `ike-grid archive <id>…` / `unarchive` / `rm` | archive / bring back / delete |
| `ike-grid open [--json]` | open the grid in a new terminal window, wait for it to close, print it |
| `ike-grid wait [--timeout S]` | wait for an open grid in this folder to close, print it |
| `ike-grid keys` / `bind` / `unbind` | list and change key bindings |

`-C <folder>` points any command at another folder. Errors go to stderr as `ike-grid: …` with exit code 1.

Task JSON: `id`, `title`, `detail`, `assets` (paths or URLs), `questions` (`[{question, answer}]`), `comments` (`[{text, by, at}]`), `quadrant` (null = inbox), `suggest`, `source`, `created`; archived tasks also have `archived_at`. Times are Unix seconds (UTC); the text output shows them as `2026-12-05 14:03 UTC`.

## Changes

- 0.8: boxes named by their row and column: rows me / agent, columns now / later; "me" is whoever runs the grid and sorts it (a human or an agent), "agent" an agent that does the work without the sorter (1 me now, 2 me later, 3 agent now, 4 agent later); `!me-now`, `!me-later`, `!agent-now`, `!agent-later` file tasks and the 0.6 names still work; `list --json` keys are now `me_now`, `me_later`, `agent_now`, `agent_later`.
- 0.7: Enter means "yes, do this" (files into 3 Delegate and answers yes/no questions) instead of accepting the suggested box; every task shows the first line of its detail, and `add --agent` requires one; tasks carry assets, shown in the preview with clickable paths, `o` to open and Sixel pictures.
- 0.6: boxes renamed Do, Defer, Delegate, Delete, and the "important" axis is now user / agent; agents start Delegate tasks as soon as the grid closes (deciding unanswered questions themselves) and log Delete tasks as Deleted instead of doing them; `!defer`, `!delegate`, `!delete` file tasks (the old names still work; `!del` no longer does, since it could mean either); `list --json` keys follow the new names (`do`, `defer`, `delegate`, `delete`); `cargo xtask install`.
- 0.5: comment box takes new lines (Enter); one draft comment per task, saved as a time-stamped comment when the grid closes; undo works per task, so it never reverts an agent's changes or comments; the archive moved into `grid.json` (one atomic write); a write lock around every save; unknown keys kept for add-ons; `move` refuses archived tasks; `list --full` / `open` / `wait` include details and comment times; agents keep `docs/decision-log.md`.
- 0.4: everything is a task (no `Q:` / `T:`); `a` archives to a separate file instead of marking done, so there is no status; files live in `.ike-grid/`; `Space` opens the task full screen with a comment box (typed or dictated), comments go back to the agent; undo back to the start of the session, `Ctrl+R` redo, history in `session.json`; keys `d` detail, `e` JSON; context rules for agents.
- 0.3: detail, questions and whole-item edits go to your real editor (vim) instead of a built-in window; `v` preview; `?` is a searchable help screen; text objects on the title line.
- 0.2: no dependencies; detail and questions per item; rebindable keys in `~/.ike-gridrc`; `show`, `set`, `ask`, `answer`, `move`, `rm`, `add --json`.
- The first version was a browser page (in git history). The terminal version drops drag and drop, task groups, due dates, browser reminders and the theme toggle. Colours come from your terminal's palette, so light and dark terminal themes both work.
