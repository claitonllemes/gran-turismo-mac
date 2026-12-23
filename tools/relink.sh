#!/bin/bash
# Relink the installed game against this checkout's runtime (#142, #292).
#
# Links the installed game's objects (~/Library/Application Support/GT4/build) against copies of this checkout's
# build/libgt4runner.a, libgt4hooks.a and libps2runtime.a, into <out-dir>/gt4-run. The install is never touched.
# The link step breaks on paths with spaces (the repo path has one), so <out-dir> must have none: use the scratchpad.
# The generated code was compiled against the kit's headers, so the headers the game objects include
# (kit/include/ps2, read per object from the install's ninja deps log) must match runtime/include/ps2.
#
# --force links even when those headers differ (the install lags the repo and no prep run is wanted): correct only
# while the differing headers change nothing the game objects use, so say so wherever its frames are reported.
# Exit status: 0 linked, 1 the link failed (log in <out-dir>/link.log), 2 refused (see the message).
# RELINK_BUILD=<dir> takes the libraries from another build folder and RELINK_ARGS=<args> goes to the link (tools/pgo.sh).
# Used by tools/frame-gate/frame-gate.sh; the relink skill (.claude/skills/relink) shows how to run the result.
set -u

die() { echo "relink: $*" >&2; exit 2; }
force=0
if [ "${1:-}" = --force ]; then force=1; shift; fi
[ $# -eq 1 ] || die "usage: tools/relink.sh [--force] <out-dir without spaces>   (then run <out-dir>/gt4-run)"
out=$1
# Header mismatch: refuse, or with --force only warn.
mismatch() { if [ "$force" = 1 ]; then echo "relink: warning (--force): $*" >&2; else die "$* (run prep first, or --force)"; fi; }
case "$out" in *" "*) die "<out-dir> has a space: $out (use the scratchpad)" ;; esac

REPO=$(cd "$(dirname "$0")/.." && pwd)
B="$HOME/Library/Application Support/GT4/build"
[ -f "$B/build.ninja" ] || die "no installed game in $B (run prep first)"

objs=$(sed -n 's/^build GT4\.app\/Contents\/MacOS\/gt4-run: link \(.*\) | .*/\1/p' "$B/build.ninja")
ldflags=$(sed -n 's/^ldflags = //p' "$B/build.ninja")
libs=$(sed -n 's/^libs = //p' "$B/build.ninja")
[ -n "$objs" ] && [ -n "$libs" ] || die "cannot read the link line of $B/build.ninja"

# Only the kit headers the game objects were compiled with must match: ninja's deps log lists them per object.
# When the log does not cover every object on the link line (no ninja, no log, a stale entry), all of
# kit/include/ps2 must match.
hdrs=""
if command -v ninja > /dev/null && deps=$(cd "$B" && ninja -f build.ninja -t deps 2> /dev/null); then
    covered=$(echo "$deps" | sed -n 's/^\([^ ][^:]*\): #deps [0-9]*, deps mtime [0-9]* (VALID)$/\1/p' | sort -u)
    missing=$(echo "$objs" | tr ' ' '\n' | grep -v '^$' | sort -u | comm -23 - <(echo "$covered"))
    [ -n "$missing" ] || hdrs=$(echo "$deps" | sed -n 's|^ .*kit/include/ps2/||p' | sort -u)
fi
if [ -n "$hdrs" ]; then
    bad="" ignored="" hdrs1=" $(echo "$hdrs" | tr '\n' ' ') "
    for h in $hdrs; do cmp -s "$B/kit/include/ps2/$h" "$REPO/runtime/include/ps2/$h" || bad="$bad $h"; done
    [ -z "$bad" ] || mismatch "runtime/include/ps2 differs from the installed kit in headers the game includes:$bad"
    for f in $(cd "$REPO/runtime/include/ps2" && find . -type f | sed 's|^\./||' | sort); do
        case "$hdrs1" in *" $f "*) ;; *) cmp -s "$B/kit/include/ps2/$f" "$REPO/runtime/include/ps2/$f" || ignored="$ignored $f" ;; esac
    done
    [ -z "$ignored" ] || echo "relink: runtime headers that differ from the kit but no game object includes (ignored):$ignored"
else
    diff -rq "$B/kit/include/ps2" "$REPO/runtime/include/ps2" > /dev/null \
        || mismatch "runtime/include differs from the installed kit's headers and the install's ninja deps log cannot tell which ones the game includes"
fi

mkdir -p "$out" || die "cannot create $out"
out=$(cd "$out" && pwd)
for l in gt4runner gt4hooks ps2runtime; do cp "${RELINK_BUILD:-$REPO/build}/lib$l.a" "$out/" || die "no ${RELINK_BUILD:-build}/lib$l.a (build first)"; done
for l in gt4runner gt4hooks ps2runtime; do libs=${libs//kit\/lib\/lib$l.a/$out\/lib$l.a}; done
# shellcheck disable=SC2086 # word splitting is intended: relative object paths and flags, no spaces
if ! (cd "$B" && clang++ $ldflags -o "$out/gt4-run" ${RELINK_ARGS:-} $objs $libs) > "$out/link.log" 2>&1; then
    echo "relink: link failed, see $out/link.log" >&2
    grep -m 10 -E 'error|undefined' "$out/link.log" >&2
    exit 1
fi
echo "relink: $out/gt4-run"
