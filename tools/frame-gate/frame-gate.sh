#!/bin/bash
# Frame gate (issue #142): did this change alter any frame?
#
# Runs the game's save states (gt4-run) and the GS captures (gs-replay, hw renderer at 1x and 2.5x) headless,
# hashes every dumped frame with SHA-256 and compares the hashes with a manifest kept next to the installed game.
# Frames come from the game, so the manifest and the frames never go into the repository.
#
# Exit status: 0 no frame changed, 1 a frame changed or a run failed, 2 the gate could not run (see the message).
# Usage and options: tools/frame-gate/README.md, or --help.
set -u

REPO=$(cd "$(dirname "$0")/../.." && pwd)
GT4="$HOME/Library/Application Support/GT4"
# What the gate keeps lives in the development folder, beside the player's GT4 folder and never in it (#276): the
# launcher counts everything in GT4 as the player's.
DEV="$HOME/Library/Application Support/GT4-dev"
GATE="$DEV/frame-gate"
MANIFEST="$GATE/manifest.tsv"
LOCK="$GT4/run.lock"

# State runs: id, state file, presses, and optionally a controller recording (#146), frames and dump interval. All at
# PS2_SCALE=2.5 with --progressive --widescreen (the launcher's settings), STATE_FRAMES frames after the state (or the
# run's own count), a frame dumped every STATE_EVERY (or the run's own). A run whose recording is not there yet is
# skipped, not failed: recordings are made by hand (gt4-run --record-input) and stay next to the states. Both kinds of run compile pipelines synchronously
# (PS2_HW_PIPELINES=sync, --hw-pipelines sync): with async ones, ubershader or specialised pipeline depends on timing.
STATE_SCALE=2.5
STATE_FRAMES=600
STATE_EVERY=2
STATES="race-5300|states/race-5300.state|5300:cross:2200
grid-5360|states/grid-5360.state|5300:cross:2200
laguna-4400|states/laguna-4400.state|4400:cross:2200
tsukuba-4100|states/tsukuba-4100.state|4100:cross:2200
route5-5300|states/route5-5300.state|5300:cross:2200
newyork-12700|states/newyork-12700.state|12700:cross:2200
tokyo-12800|states/tokyo-12800.state|12800:cross:2200
car-select|frame-gate/car-select.state|
tsukuba-lap|states/tsukuba-4100.state||states/tsukuba-lap.input|6300|30"
# Capture runs: every frame of each capture, gs-replay --renderer hw --hw-game at each scale.
CAPTURES="carselect grid lagunaseca_race menu race replay route5_race start title tsukuba_race video"
CAPTURE_SCALES="1 2.5"

usage() {
    cat <<'EOF'
usage: tools/frame-gate/frame-gate.sh [--update] [--only <regex>] [--installed | --runner <gt4-run>]
                                      [--gs-replay <gs-replay>] [--no-build] [--keep] [--list]

  (none)        compare every run with the manifest; exit 1 on any changed frame
  --update      rewrite the manifest (only the selected runs) after an intended change
  --only R      run only the ids matching the extended regex R (see --list)
  --installed   use the installed gt4-run instead of relinking the game against this checkout's build/ libraries
  --runner P    use the gt4-run at P
  --gs-replay P use the gs-replay at P (default: build/gs-replay of this checkout)
  --no-build    do not run `cmake --build build` first
  --keep        keep every dumped frame (by default only the frames of runs that changed are kept)
  --list        print the run ids and exit

A run whose input (state, recording, capture) is missing is reported as skipped, not failed; its references stay in
the manifest. The relink needs the kit headers the installed game objects were compiled with (from the install's ninja
deps log) to match runtime/include/ps2; other runtime headers may differ. The gate takes run.lock itself: do not hold
it while calling the gate, or it stops with "run.lock is held".
EOF
}

update=0 build=1 keep=0 only="" runner="" gsreplay="$REPO/build/gs-replay" installed=0 list=0
while [ $# -gt 0 ]; do
    case "$1" in
        --update) update=1 ;;
        --only) [ $# -ge 2 ] || { usage >&2; exit 2; }; only=$2; shift ;;
        --installed) installed=1 ;;
        --runner) [ $# -ge 2 ] || { usage >&2; exit 2; }; runner=$2; shift ;;
        --gs-replay) [ $# -ge 2 ] || { usage >&2; exit 2; }; gsreplay=$2; shift ;;
        --no-build) build=0 ;;
        --keep) keep=1 ;;
        --list) list=1 ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac
    shift
done

die() { echo "frame-gate: $*" >&2; exit 2; }

# The selected runs, one per line: kind|id|arg1|arg2[|recording|frames|every] (state: file, presses; capture: name, scale).
all_runs() {
    echo "$STATES" | while IFS='|' read -r name file press input frames every; do
        echo "state|state/$name|$file|$press|$input|${frames:-$STATE_FRAMES}|${every:-$STATE_EVERY}"
    done
    for c in $CAPTURES; do for s in $CAPTURE_SCALES; do echo "capture|capture/$c@${s}x|$c|$s"; done; done
}
RUNS=$(all_runs | while IFS= read -r line; do
    id=$(echo "$line" | cut -d'|' -f2)
    if [ -z "$only" ] || echo "$id" | grep -Eq -- "$only"; then echo "$line"; fi
done)
if [ "$list" = 1 ]; then all_runs | cut -d'|' -f2; exit 0; fi
[ -n "$RUNS" ] || die "no run matches --only '$only' (see --list)"

[ -d "$GT4/build" ] || die "no installed game in $GT4 (run prep first)"
if [ "$update" = 0 ] && [ ! -f "$MANIFEST" ]; then die "no manifest yet: run with --update on a known-good build first"; fi

# One game run at a time across sessions (CLAUDE.md): the lock is a directory holding the owner's PID.
LOCKED=0 WORK="" KEEP_WORK=0
cleanup() {
    [ "$LOCKED" = 1 ] && rm -rf "$LOCK"
    if [ -n "$WORK" ] && [ "$keep" = 0 ] && [ "$KEEP_WORK" = 0 ]; then rm -rf "$WORK"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM
if ! mkdir "$LOCK" 2>/dev/null; then
    pid=$(cat "$LOCK/pid" 2>/dev/null)
    [ -n "$pid" ] || { sleep 1; pid=$(cat "$LOCK/pid" 2>/dev/null); }
    if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then die "run.lock is held by PID $pid: wait for that run to end"; fi
    echo "frame-gate: removing a stale run.lock (PID ${pid:-none})" >&2
    rm -rf "$LOCK"
    mkdir "$LOCK" 2>/dev/null || die "could not take run.lock"
fi
echo $$ > "$LOCK/pid"
LOCKED=1

WORK=$(mktemp -d "${TMPDIR:-/tmp}/gt4-frame-gate.XXXXXX") || die "mktemp failed"
mkdir -p "$WORK/logs" "$WORK/frames" "$GATE"
started=$(date +%s)

if [ "$build" = 1 ]; then
    cmake --build "$REPO/build" > "$WORK/logs/build.log" 2>&1 || { KEEP_WORK=1; die "cmake --build failed, see $WORK/logs/build.log"; }
fi
[ -x "$gsreplay" ] || die "no gs-replay at $gsreplay"

# The game: by default the installed objects relinked against this checkout's libraries (the change under test),
# in a path without spaces. The generated code was compiled against the kit's headers, so they must match.
B="$GT4/build"
if [ -n "$runner" ]; then
    how="given runner $runner"
elif [ "$installed" = 1 ]; then
    runner="$B/GT4.app/Contents/MacOS/gt4-run"
    how="installed gt4-run"
else
    objs=$(sed -n 's/^build GT4\.app\/Contents\/MacOS\/gt4-run: link \(.*\) | .*/\1/p' "$B/build.ninja")
    ldflags=$(sed -n 's/^ldflags = //p' "$B/build.ninja")
    libs=$(sed -n 's/^libs = //p' "$B/build.ninja")
    [ -n "$objs" ] && [ -n "$libs" ] || die "cannot read the link line of $B/build.ninja"
    # Only the kit headers the game objects were compiled with must match: ninja's deps log lists them per object.
    # When the log does not cover every object on the link line (no ninja, no log, a stale entry), all of
    # kit/include/ps2 must match, as before.
    hdrs=""
    if command -v ninja > /dev/null && deps=$(cd "$B" && ninja -f build.ninja -t deps 2> /dev/null); then
        covered=$(echo "$deps" | sed -n 's/^\([^ ][^:]*\): #deps [0-9]*, deps mtime [0-9]* (VALID)$/\1/p' | sort -u)
        missing=$(echo "$objs" | tr ' ' '\n' | grep -v '^$' | sort -u | comm -23 - <(echo "$covered"))
        [ -n "$missing" ] || hdrs=$(echo "$deps" | sed -n 's|^ .*kit/include/ps2/||p' | sort -u)
    fi
    if [ -n "$hdrs" ]; then
        bad="" ignored="" hdrs1=" $(echo "$hdrs" | tr '\n' ' ') "
        for h in $hdrs; do cmp -s "$B/kit/include/ps2/$h" "$REPO/runtime/include/ps2/$h" || bad="$bad $h"; done
        [ -z "$bad" ] || die "runtime/include/ps2 differs from the installed kit in headers the game includes:$bad (run prep first, or use --installed)"
        for f in $(cd "$REPO/runtime/include/ps2" && find . -type f | sed 's|^\./||' | sort); do
            case "$hdrs1" in *" $f "*) ;; *) cmp -s "$B/kit/include/ps2/$f" "$REPO/runtime/include/ps2/$f" || ignored="$ignored $f" ;; esac
        done
        [ -z "$ignored" ] || echo "frame-gate: runtime headers that differ from the kit but no game object includes (ignored):$ignored"
    else
        diff -rq "$B/kit/include/ps2" "$REPO/runtime/include/ps2" > /dev/null \
            || die "runtime/include differs from the installed kit's headers and the install's ninja deps log cannot tell which ones the game includes: run prep first, or use --installed"
    fi
    link="$WORK/link"
    mkdir -p "$link"
    for l in gt4runner gt4hooks ps2runtime; do cp "$REPO/build/lib$l.a" "$link/" || die "no build/lib$l.a (build first)"; done
    for l in gt4runner gt4hooks ps2runtime; do libs=${libs//kit\/lib\/lib$l.a/$link\/lib$l.a}; done
    # shellcheck disable=SC2086 # word splitting is intended: relative object paths and flags, no spaces
    (cd "$B" && clang++ $ldflags -o "$link/gt4-run" $objs $libs) > "$WORK/logs/link.log" 2>&1 \
        || { KEEP_WORK=1; die "relink failed, see $WORK/logs/link.log"; }
    runner="$link/gt4-run"
    how="installed game relinked against build/ libraries"
fi
[ -x "$runner" ] || die "no gt4-run at $runner"

# Inputs the gate owns, frozen at the first --update: a memory card (each run gets a scratch copy, the game writes it
# at exit) and the car-select state (slot1, the user's quick-save slot, which the user may overwrite).
# Each is needed only when a run that uses it is selected; a missing car-select state skips that run.
if echo "$RUNS" | grep -q '^state|' && [ ! -f "$GATE/memcard.ps2" ]; then
    [ "$update" = 1 ] || die "missing $GATE/memcard.ps2: run with --update"
    cp "$GT4/memcard.ps2" "$GATE/memcard.ps2" || die "cannot copy memcard.ps2"
fi
if echo "$RUNS" | grep -q '^state|state/car-select|' && [ ! -f "$GATE/car-select.state" ] && [ "$update" = 1 ] \
    && [ -f "$GT4/states/slot1.state" ]; then
    cp "$GT4/states/slot1.state" "$GATE/car-select.state" || die "cannot copy slot1.state"
fi

commit=$(git -C "$REPO" rev-parse --short HEAD 2>/dev/null)
git -C "$REPO" diff --quiet HEAD 2>/dev/null || commit="$commit+dirty"
echo "frame-gate: $(echo "$RUNS" | wc -l | tr -d ' ') runs at $commit, $how"
envs=$(env | grep '^PS2_' | tr '\n' ' ')
[ -z "$envs" ] || echo "frame-gate: environment: $envs"

CUR="$WORK/current.tsv"
INPUTS="$WORK/inputs.tsv"
: > "$CUR"
: > "$INPUTS"
SUMMARY="$WORK/summary.tsv"
: > "$SUMMARY"
failed=0 changed_runs=0 total_frames=0 total_changed=0 stale=""

# Input hashes: a state or capture that changed since the manifest makes its reference meaningless.
# An input's path: frame-gate/... is the gate's own, under GT4-dev; the rest is under GT4.
at() {
    case "$1" in
        frame-gate/*) printf '%s/%s' "$DEV" "$1" ;;
        *) printf '%s/%s' "$GT4" "$1" ;;
    esac
}

input_hash() { # relative path, as at() takes it
    local rel=$1 h
    h=$(shasum -a 256 "$(at "$rel")" | cut -d' ' -f1)
    printf 'input\t%s\t%s\n' "$rel" "$h" >> "$INPUTS"
    if [ "$update" = 0 ]; then
        local ref
        ref=$(awk -F'\t' -v p="$rel" '$1 == "input" && $2 == p { print $3 }' "$MANIFEST")
        if [ -n "$ref" ] && [ "$ref" != "$h" ]; then stale="$stale $rel"; fi
    fi
}

compare() { # id file-with-current-lines -> frames changed extra missing first refcount
    awk -F'\t' -v id="$1" '
        NR == FNR { if ($1 == id) { ref[$2] = $3; nref++ } next }
        { seen[$2] = 1; n++
          if (!($2 in ref)) { extra++; if (first == "") first = $2 }
          else if (ref[$2] != $3) { changed++; if (first == "") first = $2 } }
        END { for (f in ref) if (!(f in seen)) missing++
              printf "%d %d %d %d %s %d\n", n, changed, extra, missing, (first == "" ? "-" : first), nref }' "$MANIFEST" "$2"
}

# A run whose input is missing is skipped, not failed: inputs are made by hand and some are gone (#229). Skipped runs
# keep their references in the manifest on --update; RAN lists the ids that ran.
skipped=0
RAN="$WORK/ran"
: > "$RAN"
skip_run() { # id reason
    printf '  %-28s skipped: %s\n' "$1" "$2"
    printf '%s\tskipped (%s)\n' "$1" "$2" >> "$SUMMARY"
    skipped=$((skipped + 1))
}
while IFS='|' read -r kind id a b input frames every; do
    safe=$(echo "$id" | tr '/@' '__')
    dir="$WORK/frames/$safe"
    log="$WORK/logs/$safe.log"
    t0=$(date +%s)
    if [ "$kind" = state ]; then
        if [ ! -f "$(at "$a")" ]; then
            case "$a" in
                frame-gate/car-select.state) skip_run "$id" "no gate copy of states/slot1.state (--update takes one when slot1 exists)" ;;
                *) skip_run "$id" "no $a" ;;
            esac
            continue
        fi
        if [ -n "$input" ] && [ ! -f "$(at "$input")" ]; then skip_run "$id" "no recording $input"; continue; fi
        mkdir -p "$dir"
        echo "$id" >> "$RAN"
        input_hash "$a"
        cp "$GATE/memcard.ps2" "$WORK/card.ps2"
        set -- --load-state "$(at "$a")" --run "$frames" --frame-every "$every" --frames-dir "$dir"
        [ -z "$b" ] || set -- "$@" --press "$b"
        if [ -n "$input" ]; then input_hash "$input"; set -- "$@" --play-input "$(at "$input")"; fi
        PS2_SCALE=$STATE_SCALE PS2_HW_PIPELINES=sync "$runner" "$GT4/core.elf" --disc "$GT4/disc.iso" --memcard "$WORK/card.ps2" \
            --progressive --widescreen "$@" < /dev/null > "$log" 2>&1
        status=$?
    else
        rel="captures/$a.gsr"
        [ -f "$GT4/$rel" ] || { skip_run "$id" "no $rel"; continue; }
        mkdir -p "$dir"
        echo "$id" >> "$RAN"
        case " $(cut -f2 "$INPUTS" | tr '\n' ' ') " in *" $rel "*) ;; *) input_hash "$rel" ;; esac
        "$gsreplay" "$GT4/$rel" --renderer hw --hw-game --hw-pipelines sync --hw-scale "$b" --frames-dir "$dir" < /dev/null > "$log" 2>&1
        status=$?
    fi
    secs=$(( $(date +%s) - t0 ))
    one="$WORK/one.tsv"
    : > "$one"
    if ls "$dir" | grep -q '^frame_[0-9]*\.ppm$'; then
        (cd "$dir" && shasum -a 256 frame_*.ppm) \
            | awk -v id="$id" '{ f = $2; sub(/^frame_/, "", f); sub(/\.ppm$/, "", f); printf "%s\t%s\t%s\n", id, f, $1 }' > "$one"
    fi
    cat "$one" >> "$CUR"
    nframes=$(wc -l < "$one" | tr -d ' ')
    if [ "$status" != 0 ] || [ "$nframes" = 0 ]; then
        echo "frame-gate: $id: exit $status, $nframes frames, see $log" >&2
        failed=$((failed + 1)); KEEP_WORK=1
        printf '%s\tfailed (exit %s)\t%ss\n' "$id" "$status" "$secs" >> "$SUMMARY"
        continue
    fi
    total_frames=$((total_frames + nframes))
    if [ -f "$MANIFEST" ]; then
        read -r n ch ex mi first nref <<EOF
$(compare "$id" "$one")
EOF
    else
        n=$nframes ch=0 ex=0 mi=0 first=- nref=0
    fi
    if [ "$nref" = 0 ]; then
        note="no reference"
        [ "$update" = 1 ] || { failed=$((failed + 1)); KEEP_WORK=1; }
    else
        diff=$((ch + ex + mi))
        note=""
        [ "$ex" = 0 ] || note="$note, $ex new"
        [ "$mi" = 0 ] || note="$note, $mi missing"
        if [ "$diff" != 0 ]; then
            total_changed=$((total_changed + ch + ex))
            changed_runs=$((changed_runs + 1))
            [ "$update" = 1 ] || KEEP_WORK=1
        elif [ "$keep" = 0 ]; then
            rm -rf "$dir"
        fi
        note="${note#, }"
    fi
    [ "$keep" = 1 ] || [ "$update" = 0 ] || rm -rf "$dir"
    printf '%s\t%s\t%s\t%s\t%s\t%ss\n' "$id" "$n" "$((ch + ex))" "$first" "$note" "$secs" >> "$SUMMARY"
    printf '  %-28s %4s frames  %4s changed  first %-6s %s\n' "$id" "$n" "$((ch + ex))" "$first" "$note"
done <<EOF
$RUNS
EOF

elapsed=$(( $(date +%s) - started ))
echo
echo "frame-gate: $total_frames frames compared, $total_changed changed in $changed_runs runs, $failed failed, $skipped skipped, ${elapsed}s"
[ -z "$stale" ] || echo "frame-gate: inputs changed since the manifest:$stale (their references are stale: --update them)"

if [ "$update" = 1 ]; then
    [ "$failed" = 0 ] || { echo "frame-gate: not updating the manifest: $failed runs failed (logs in $WORK/logs)" >&2; KEEP_WORK=1; exit 1; }
    cp "$RAN" "$WORK/ids"
    cut -f2 "$INPUTS" > "$WORK/inputs"
    new="$GATE/manifest.tsv.new"
    {
        printf '# frame-gate manifest (issue #142): id, frame, SHA-256 of the dumped PPM; input lines hash the states and captures\n'
        printf '# last update %s at %s, %s\n' "$(date '+%Y-%m-%d %H:%M')" "$commit" "$how"
        if [ -f "$MANIFEST" ]; then
            # Keep the runs and inputs this update did not touch (BSD awk takes no newline in -v, hence the files).
            awk -F'\t' '
                FILENAME == ARGV[1] { run[$0] = 1; next }
                FILENAME == ARGV[2] { inp[$0] = 1; next }
                /^#/ { next }
                $1 == "input" { if (!($2 in inp)) print; next }
                !($1 in run) { print }' "$WORK/ids" "$WORK/inputs" "$MANIFEST"
        fi
        cat "$INPUTS" "$CUR"
    } > "$new" && mv "$new" "$MANIFEST" || die "could not write $MANIFEST"
    echo "frame-gate: manifest updated: $MANIFEST"
    exit 0
fi

if [ "$KEEP_WORK" = 1 ] || [ "$keep" = 1 ]; then echo "frame-gate: frames of changed runs and logs kept in $WORK"; fi
[ -z "$stale" ] || exit 2
[ "$failed" = 0 ] && [ "$changed_runs" = 0 ] && exit 0
exit 1
