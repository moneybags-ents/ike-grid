# Decision log

Decisions about ike-grid itself, newest first. Agents using ike-grid keep one of these in each repo they work in (see "For agents" in the README).

## 2026-12-22 · Boxes named by row and column: me / agent, now / later

- Decision: rows are me (top) and agent, columns now (left) and later: 1 me now, 2 me later, 3 agent now, 4 agent later. "me" is whoever runs the grid and sorts it, a human or an agent; "agent" is an agent that does the work without the sorter. Box behaviour is unchanged: 3 starts when the grid closes, 4 is not done.
- Why: the names say who and when; the sorter can be an agent as well as a human.
- Source: user request (0.8)

## 2026-12-14 · Enter means "yes, do this"

- Decision: Enter files the task into 3 Delegate and answers its unanswered yes/no questions "yes". It no longer accepts a suggested 1 or 2, or edits the title (`t` does). A suggested 4 Delete is still accepted, so Enter never starts work proposed for deletion. Titles are worded so yes is a complete answer.
- Why: decisions should take one key; a suggestion of 1 Do or 2 Defer would have left an approved task waiting.
- Source: user request (0.7); the Delegate target was the agent's reading of it

## 2026-12-14 · Every task carries one line of context

- Decision: the first line of `detail` is shown under the title; `add --agent` rejects a task without one.
- Why: enough context to decide without opening the task.
- Source: user request (0.7)

## 2026-12-14 · Assets: link and open always, pictures with Sixel and ffmpeg

- Decision: tasks have `assets`; paths are clickable, `o` opens them, and Sixel terminals show images and a video frame decoded by ffmpeg.
- Why: approvals need to be seen; ffmpeg keeps the crate free of dependencies.
- Source: user request (0.7)

## 2026-12-06 · Agents start Delegate, never do Delete; boxes renamed

- Decision: boxes are Do, Defer, Delegate, Delete; the "important" axis is user / agent. Agents start Delegate tasks when the grid closes and decide unanswered questions themselves (said in chat, logged here). Delete tasks are not done: each is logged as Deleted and archived.
- Why: Delegate means the agent can act without the user; Delete is agent work not worth doing.
- Source: user request (0.6)

## 2026-12-05 · Comments are drafted during a session, saved at its end

- Decision: one draft comment per task while the grid is open; Enter is a new line; each draft becomes a time-stamped comment when the grid closes.
- Why: long comments and dictation need new lines; the agent reads comments after the session anyway.
- Source: user request (0.5)

## 2026-12-05 · Undo works per task

- Decision: undo restores only the tasks a change touched, and never removes comments.
- Why: whole-grid snapshots erased an agent's comments and edits made during the session.
- Source: code review (0.5)

## 2026-12-05 · Grid and archive in one file, writes under a lock

- Decision: `grid.json` holds both lists; every load-change-save holds `.ike-grid/write.lock`.
- Why: two files written one after the other could lose an archived task; concurrent writers could overwrite each other.
- Source: code review (0.5)

## 2026-12-05 · Add-ons build on the CLI and the JSON file

- Decision: add-ons (e.g. GitHub) are separate programs using `add --json` / `list --json`; unknown JSON keys are kept so they can store their own data.
- Why: keeps the base std-only; any language can extend it.
- Source: code review (0.5)

## 2026-12-04 · Archive, not done

- Decision: `a` moves a task off the grid into the archive; there is no done status.
- Why: ike-grid processes and prioritises tasks; it is not a status tracker.
- Source: user request (0.4)

## 2026-12-04 · Everything is a task

- Decision: no `Q:` / `T:` kinds. A question for the human is a task titled as the question, or a question on a task.
- Source: user request (0.4)

## 2026-12-04 · Minimal context per task

- Decision: an agent's task detail holds only low-level facts that bear directly on it (paths, functions, exact errors, recommendation); assume the human knows the high- and medium-level plan.
- Why: each task is read and acted on separately.
- Source: user request (0.4)

## 0.2 · No dependencies

- Decision: Rust standard library only; editor hand-off to the user's vim for long text.
- Why: a bare base that builds offline; integrations come as add-ons.
- Source: user request (0.2)
