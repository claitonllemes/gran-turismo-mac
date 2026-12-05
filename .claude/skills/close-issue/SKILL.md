---
name: close-issue
description: Close a GT4 GitHub issue after its change is committed (commits, what was verified, outcome), and update its parent epic's body in the same pass. Use when a change is done, when the user says to close an issue, or when work had no issue yet and needs one opened and closed.
---

Every finished change ends in a closed issue (root CLAUDE.md). Everything written to GitHub is in English.

## 1. The issue

- No issue yet: open one with the area label (`runtime`, `recomp`, `runner`, `prep`, `launcher`, `packaging`, `docs`)
  and a short goal, then close it as below. If it belongs to an epic, link it through the API, never as a list in a
  body: `gh api -X POST repos/{owner}/{repo}/issues/<epic>/sub_issues -F sub_issue_id=$(gh api repos/{owner}/{repo}/issues/<n> --jq .id)`.
- Read it first with `tools/issue <n>` (body, last comments, parent epic, sub-issues).

## 2. The closing comment

`gh issue close <n> --comment "$(cat <<'EOF' ... EOF)"`, in this shape:

```
Done in <short sha>[, <sha>].

- <what changed, one line per piece, with file names and sizes or numbers where they matter>

Verified: <what was actually run: build, unit tests (counts), frame gate result, headless runs>.
Not verified: <what only the user can check, e.g. "not checked in the app">.
Outcome: improves / does not improve / still undecided (<the number or the reason>).
```

- Report only what was run; a gain nobody measured is "expected, not measured".
- Numbers go in the issue, not in CLAUDE.md or docs.

## 3. The parent epic

Find it in `tools/issue <n>` (`parent: #<epic>`). If there is one, in the same pass:

1. `gh issue view <epic> --json body --jq .body > <scratchpad>/epic.md`
2. Tick the "Done when" items this issue met, with the issue number and commit that prove them (one line each, like
   the items already ticked). Tick only what was verified; for an item still open, say what is missing.
3. Refresh the epic's status section, if it has one, with the current numbers and the date.
4. `gh issue edit <epic> --body-file <scratchpad>/epic.md`, then `tools/issue <epic>` to check.
5. If every sub-issue is closed and every box ticked, close the epic with a short summary comment.

## 4. Tell the user

One or two lines in Portuguese: which issue closed, what the epic now shows, and what is not verified.
