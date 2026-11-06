---
name: grilling
description: Relentless interview that settles every open decision in a GT4 plan, epic, issue, sub-issue or loose idea before work starts, then records the result where it belongs (a new epic with sub-issues, an edit to the issue, or a decision table). Use when the user names it ("grilling", "grill", "use a skill grill", "/grilling") or says "me sabatina", "me questiona", "me entrevista"; also when they say "vamos discutir", "vamos decidir", "vamos planejar" or "quero pensar com você" about how to do something in this project (a feature, an epic, an issue, a technical choice), and when they want to plan or open an epic or settle the open points of an issue. Not for a plain question that has a direct answer.
---

Adapted from `mattpocock/skills` (`skills/productivity/grilling`, MIT), via the `reclipse` version.

Interview the user relentlessly until you reach a shared understanding. Map it as a **decision tree**: each decision branches into the decisions that depend on it. Talk to the user in Portuguese (Brazilian); anything written to GitHub stays in English.

## Where it is used

The interview is the same everywhere; what changes is where it starts and what it leaves behind. Pick from the user's words, and ask only if it is truly unclear.

- **New epic** ("quero abrir um epic", "vamos planejar X"): walk the whole tree, then draft the epic (see *Epic*).
- **An existing issue or sub-issue** ("me sabatina sobre a #58", or mid-work on one): read the issue, its parent epic and its sibling sub-issues first. Decisions already written in the epic are settled: do not ask them again, only flag a conflict when new facts contradict one. Walk the tree of what that issue still leaves open, then propose the edit to the issue (see *Recording*).
- **A loose idea or decision** (no issue yet, e.g. "vale a pena trocar X por Y?"): walk the tree and end with the decision table. Offer to open an issue or an epic only if the outcome calls for one.
- **Quick check before implementing** (Claude notices an open decision mid-task, without the user asking for a grilling): a single short round with only what would change the code, the defaults, the numbers or the done criteria. Routine choices follow the project's patterns. Then go back to the task.

## Facts are your job

Never ask the user something you can check. Before the first round, and whenever a question needs a fact, look it up:

- The project memory (stack decisions, quality target, fast race measure, issue for every change, widescreen hunt, bloodborne lessons).
- The epics and their sub-issues: `gh issue list --label epic --state all`, then `gh issue view <n>`. #63 is the current epic and the model for new ones. #17 and #45 hold the reference numbers; read them before proposing any measurement.
- The code under `recomp/`, `runtime/`, `runner/`, `prep/`, `launcher/`, `package/`, plus `README.md` and git history.

Do not run the game during the interview unless a decision really hangs on a number nobody has. If you do, say the configuration first and use the fast race measure (save state at frame 5300). A search still running only blocks the questions that depend on it; ask the rest of the round now. Decisions are the user's: put each one to them and wait.

## Branches this project always has

Check each one; skip a branch only when it truly does not apply, and say so in the closing table.

- **Outcome and numbers**: what the user sees when it is done, in numbers (fps, frame time p99, resolution, internal scale, seconds, MB). Quality target on an M3 Pro: 1080p60 floor, 4K60 ceiling.
- **Baseline and measurement**: today's number, where it comes from (#17, #45, a later issue), how it will be measured (fast race measure, `PS2_GPU_PROFILE`, Metal System Trace), window in front.
- **Scope**: what is in, what is explicitly out (and where it goes instead: later epic, parked idea).
- **Stack**: C++/Rust/CMake stay; GPU work is Metal + MSL; launcher is GPUI. Anything that bends this is its own decision.
- **Accuracy**: exact PS2 behaviour or a GT4-specific shortcut; how it is checked (frame diffs against the reference renderer, deterministic replays).
- **What can break**: save, load and quick states, widescreen, progressive mode, menus, car select, replays, other scales.
- **Player-facing**: launcher option, default value, what the player needs installed (Command Line Tools only), DMG size.
- **Licensing**: the repo is MIT; GPL projects (PCSX2, bloodborne-runtime) are read for ideas only.
- **Risk and order**: the cheapest step that proves or kills the idea (go / no-go), what must come before what, what can run in parallel.
- **Done when**: checkable criteria, each with its number and condition.

## Rounds and frontier

Work the tree in **rounds**. The **frontier** is every decision whose prerequisites are settled: the questions you can ask now without guessing at answers you have not heard. Ask the whole frontier in one round, then wait for the answers. A question that depends on another one still open belongs to a later round. Each answered round reshapes the tree; recompute the frontier and ask again.

Ask with the `AskUserQuestion` tool, never as plain text:

- At most 4 questions per call. A bigger frontier becomes consecutive calls in the same round, the decisions most others depend on first.
- `question` starts with the number and title, numbering continues across rounds: `P3 — Qual é a meta de frame time?`.
- `header` is a short label (up to 12 characters).
- 2 to 4 mutually exclusive options. The recommended one comes first with `(Recommended)` at the end of the `label`; each `description` gives the consequence and the cost, with the facts you found. No "Other" option: the UI already offers free text.
- Context that does not fit an option (verified facts, numbers from issues, conflicts with earlier decisions) goes in a short text before the call.

Read every answer carefully: free text may ask for clarification, change the question or postpone it ("vou medir", "voltamos depois"). A postponed question stays open in the tree. If the user dismisses the cards, stop and wait; do not repeat the questions. Without `AskUserQuestion`, ask in text, one question per block, each with your recommended answer, worded so "sim" accepts it.

## Closing

The interview ends when the frontier is empty: every branch visited, nothing assumed silently. Summarize the decisions in a table (decision, choice, why) and confirm with a final card that you share the same understanding. Do not act on the interview before that confirmation.

## Epic

For a new epic, after the confirmation, draft it in English following #63's structure:

- Title: `Epic: <outcome> - <key number or target>`.
- Body sections: **Goal** (the outcome with numbers), **Why** (what earlier issues measured, with links), **Decisions** (each settled decision and its reason), **Plan** (order, parallel steps, the go / no-go step first), **Measuring** (method and conditions), **Done when** (checkboxes). No **Sub-issues** list: GitHub already shows the linked sub-issues under the parent, so a list in the body only duplicates it.
- Each sub-issue starts with `Part of #<epic>.`, then **Goal**, the work in parts, and its own done criteria.
- Labels: `epic` plus the area labels (`runtime`, `recomp`, `runner`, `prep`, `launcher`, `packaging`); sub-issues get only their area labels.

Show the full draft in the chat and ask with a card before creating anything on GitHub. After the yes: create the epic, create the sub-issues, link each one as a GitHub sub-issue (`gh api repos/{owner}/{repo}/issues/<epic>/sub_issues -F sub_issue_id=<sub-issue id, from gh api repos/{owner}/{repo}/issues/<n> --jq .id>`). Do not edit the epic body to list them. Reply with the links.

## Recording

For an existing issue or sub-issue, after the confirmation, draft the change to its body in English: settled decisions under **Decisions** (each with its reason), new or sharper criteria under **Done when**, and new work as checkboxes or as proposed new sub-issues. Show the diff of the body and ask with a card before editing it on GitHub. A decision that changes the parent epic (its goal, numbers, order or scope) goes into the epic too, in the same approval.

Record only what is durable or changes a contract; do not turn the discussion itself into documentation. A quick check before implementing usually records nothing.
