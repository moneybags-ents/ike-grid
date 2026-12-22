---
description: Prioritise the session's open tasks and questions with the human on an Eisenhower grid (ike-grid CLI). Use when the user types /ike_grid, or asks to prioritise, triage or rank what is outstanding.
---

# /ike_grid

Put every open task from this session on the folder's grid, let the human sort and comment on it, then work in the order they chose.

The grid lives in `.ike-grid/` in the current folder and keeps tasks from earlier sessions. `ike-grid` is on PATH. `ike-grid --help` lists every command.

"me" is whoever runs the grid and sorts it, a human or an agent; "agent" is an agent that does the work without the sorter. Here the human sorts, so "me" is the human and you are "agent".

## 1. Collect

- Everything is a task: work still to do (unfinished steps, bugs found, follow-ups, TODOs) and decisions or answers you need from the human.
- Leave out anything already done or already answered.
- Check the grid first so you don't re-add a task: `ike-grid list`.

## 2. Write each task

Each task is read and acted on separately, by the human now and by an agent later. Give it the context needed to act on it, and nothing more.

- **Enter means "yes, do this".** It files the task into 3 agent now (approved: you do it) and answers "yes" to its unanswered yes/no questions. Write every task so that one keypress can settle it. Exception: on a task you suggested for 4, Enter files it in 4.
- Title: one line, under ~80 characters, understandable in a week without this conversation, and worded so "yes, do this" is a complete answer. State the action or your recommendation, naming the file, feature or choice.
  - Choice: "Use server sessions for /api auth?" (not "JWT or server sessions?"). Name the alternative in the detail; the human comments if they want it.
  - Permission to go ahead: "Force-push the rebased release branch?" (not "What should I do about the branch?").
  - Plain work: "Fix the flaky login e2e test".
- A question that stands alone is a task whose title is the question. Ask one thing per title. If only an open answer will do (a name, a number), propose one: "Cache user lookups for 5 minutes?".
- `detail`, **required** on every task:
  - The first line is shown under the title in the grid: one sentence saying what is being decided or changed, readable on its own, about 70 characters.
  - Further lines only for what bears on the decision.
  - Assume the human knows the project and the high- and medium-level plan. Don't explain them.
  - Include only low-level facts that bear directly on this task: file paths, function names, the exact error, the option you recommend.
  - Be succinct: a few short lines. No background, no restating the title.
- `questions`: specific answers you need before you can do the task, one question each. The human answers them in vim (`q`).
  - Make them yes/no where you can, so Enter settles them: start with "OK to", "Should", "Can" or "Is", ask one thing, and offer no "or". A question shaped that way gets "yes" on Enter, so "yes" must be safe to act on. Open questions (which, what, "X or Y") are never auto-answered.
- `assets`: whatever the human must look at to approve: images, video, audio, mock-ups, PDFs, preview URLs. Attach every file you ask them to approve, as paths relative to the folder or as URLs. The grid shows them, links them and opens them with `o`.
- Optional: suggest a box. With `--agent` it is shown as a suggestion; the human files it with a number (Enter always means 3 agent now). Suggest 3 for anything you can do once they say yes, including permission asks; 1 or 2 only when the work is theirs.
  - 1 me now: needs the human, now.
  - 2 me later: needs the human, later.
  - 3 agent now: you can do it alone. You start it as soon as the human quits the grid.
  - 4 agent later: agent work that isn't worth doing. It won't be done.

## 3. Add

Use JSON on stdin (safe for quotes and newlines):

```bash
ike-grid add --agent --json <<'JSON'
[
  {"title": "Use server sessions for /api auth?", "quadrant": 3,
   "detail": "Auth method for /api: sessions over JWT.\nsrc/api/auth.rs already has a Redis client."},
  {"title": "Fix flaky login e2e test", "quadrant": 1,
   "detail": "Wait for the /home redirect instead of sleep(2000).\nauth.spec.ts:42 times out on WebKit.",
   "questions": ["OK to skip the test on WebKit in CI until fixed?"]},
  {"title": "Use the new landing-page hero image?", "quadrant": 3,
   "detail": "Replaces the dark banner in web/index.html.", "assets": ["art/hero-v2.png"]},
  {"title": "Write migration notes for v2 schema", "quadrant": 2,
   "detail": "Upgrade steps for the users table split."}
]
JSON
```

- Prints the new ids (`added #4 #5 #6`). Exact duplicates of tasks on the grid are skipped and named (`already there: #2`).
- One-liners also work: `ike-grid add --agent "title !1" --detail "..." --question "..."`.
- A task with no `detail` is rejected, and nothing from that call is added.
- Change tasks later: `ike-grid set <id> detail -` (text on stdin), `ike-grid ask <id> "question"`, `ike-grid attach <id> art/a.png`.

## 4. Hand over to the human

Run with `run_in_background: true` (it blocks until the human quits the grid, which can take minutes):

```bash
ike-grid open
```

- It opens the grid in a new terminal window, or waits on the grid if the human already has it open in this folder (new tasks show up live).
- Tell the human in one line: the grid is open; Enter says yes, number keys file tasks, `o` opens assets, `Space` opens a task to read and comment (typed or dictated; Enter is a new line, Esc closes), `q` answers its questions, `a` archives, `u` undoes, `?` is help, `Q` quits when done.
- Comments reach you only when the human quits the grid: each task's draft is saved then, time-stamped.
- If `open` fails (no window possible), ask the human to run `ike-grid` in a terminal in this folder, and run `ike-grid wait` in the background instead.
- When the background command finishes, its output is the sorted grid with answers and comments. For structure: `ike-grid list --json`.

## 5. Read, report, start agent now

The human sorted the grid. 3 agent now tasks are yours to start now; 1 me now and 2 me later wait until the human says what to start.

- Read everything back: `ike-grid list --full` (details, answers, comments with times) or `ike-grid show <id>`. The human may also have edited titles and details.
- Comments (`by: human`) are instructions or answers for you: act on them. Reply on the task with `ike-grid comment <id> "..."` when a reply belongs with the task.
- Archived tasks are off the grid: ignore them, don't raise them again.
- If tasks are still in the inbox, say so and ask whether to carry on or reopen.
- Reply with the sorted order, short:
  - 1 me now: in order, with the answers and comments that change what you'll do, and any question still unanswered.
  - 2 me later: planned work.
  - 3 agent now: what you are starting, in order, and each decision you made yourself (see below).
  - 4 agent later: name them once as Deleted.
- Within a box, the top task comes first.
- 3 agent now: start work on these right away, top first, without waiting to be asked. A task here is approved ("yes, do this"), including any permission its title asked for. Don't ask again.
  - A question with no answer and no comment: make the decision yourself. State it in the chat ("#4: no answer on X; going with Y because Z") and record it in the decision log.
  - An answer or comment from the human overrides your own choice.
- 4 agent later: don't do them, even if they look quick. Log each as Deleted in the decision log, then `ike-grid archive <id>` so it isn't logged twice.
- Record the decisions (section 6) before starting the agent now work.
- When the agent now work is done, report it and ask which me now task to start (default offer: the top one).
- When a task is finished, `ike-grid archive <id>` (ids are `#N` in the list).

## 6. Record decisions

Append what was decided to `docs/decision-log.md` in the repo; create it (and `docs/`) if missing. Do this once the human has quit the grid, before starting work.

- One entry per decision: an answer that settles a question, a comment that sets direction, a decision you made yourself on an agent now task, each task in 4 agent later. Not every filing.
- Newest first. Keep each entry to a few lines:

```markdown
## 2026-12-05 · Server sessions for /api auth

- Decision: server sessions, not JWT.
- Why: src/api/auth.rs already has a Redis client; no token revocation to build.
- Source: ike-grid #4 (answer)
```

A decision you made on an agent now task, and an agent later task:

```markdown
## 2026-12-05 · Global cache for get_user

- Decision: one global LRU, 5 minutes. Made by the agent: the question had no answer.
- Why: per-user keys add memory for no gain at current traffic.
- Source: ike-grid #6 (agent now)

## 2026-12-05 · Deleted: Write migration notes for v2 schema

- Decision: Deleted. Not done.
- Source: ike-grid #7 (agent later)
```

- Dates from the comment and answer times in `list --full`, else today.
- Commit it with the work it relates to, or on its own if the user asks.

Don't commit `.ike-grid/` unless the user asks. Do commit `docs/decision-log.md`.
