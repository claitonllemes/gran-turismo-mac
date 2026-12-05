#!/bin/sh
# Size caps for the files an AI session loads as context (#289, #290).
#   Root CLAUDE.md: 6 KB. Every nested CLAUDE.md: 8 KB. Both are read from the git index, so the check sees what
#   is about to be committed. Claude's MEMORY.md index for this repo, when present: 3 KB, warning only (it is not
#   in the repo).
# Exit status 1 when a repo file is over its cap. Run by tools/hooks/pre-commit; can be run by hand.
root=$(git rev-parse --show-toplevel) || exit 2
cd "$root" || exit 2
fail=0
for f in $(git ls-files -- 'CLAUDE.md' '*/CLAUDE.md'); do
  size=$(git cat-file -s ":$f" 2>/dev/null) || continue
  if [ "$f" = CLAUDE.md ]; then cap=6144; else cap=8192; fi
  if [ "$size" -gt "$cap" ]; then
    echo "context-size: $f is $size bytes, cap $cap: move detail to docs/ (rules only in CLAUDE.md)" >&2
    fail=1
  fi
done
mem="$HOME/.claude/projects/$(printf '%s' "$root" | tr '/ ' '--')/memory/MEMORY.md"
if [ -f "$mem" ]; then
  size=$(wc -c < "$mem" | tr -d ' ')
  if [ "$size" -gt 3072 ]; then
    echo "context-size: warning: Claude's MEMORY.md index is $size bytes, cap 3072" >&2
  fi
fi
exit $fail
