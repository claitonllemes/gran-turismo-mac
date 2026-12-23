#!/bin/bash
# Collect the runtime's profile again (#369): what CMakeLists.txt gives to -fprofile-use. When: docs/building.md, "The runtime's profile".
#
#   tools/pgo.sh <dir> [<out.profdata>]     default output: runtime/pgo/ps2runtime.profdata; <dir> must have no spaces
#
# Builds an instrumented libps2runtime.a in <dir>, relinks the installed game against it (tools/relink.sh) and runs three save states
# in a window, about a minute in all. Windowed because a plain headless run has no render thread, VU thread or queue: that code
# would be marked cold. Needs an unlocked screen, a prepared game and the states of GT4-dev (docs/testing.md); takes run.lock.
set -eu

die() { echo "pgo: $*" >&2; exit 2; }
[ $# -ge 1 ] && [ $# -le 2 ] || die "usage: tools/pgo.sh <dir without spaces> [<out.profdata>]"
case "$1" in *" "*) die "<dir> has a space: $1" ;; esac
REPO=$(cd "$(dirname "$0")/.." && pwd)
GAME="$HOME/Library/Application Support/GT4" STATES="$HOME/Library/Application Support/GT4-dev"
mkdir -p "$1"
dir=$(cd "$1" && pwd) out=${2:-$REPO/runtime/pgo/ps2runtime.profdata}
# state, frames, first frame of the held Cross (a race has to be driven) or -
RUNS="issue322/newyork-12700 900 12700
issue322/tokyo-12800 900 12800
issue346/car1 300 -"
echo "$RUNS" | while read -r state _; do [ -f "$STATES/$state.state" ] || die "no $STATES/$state.state"; done

deps=()  # the sources the normal build already downloaded
for d in sdl2 ninja; do [ -d "$REPO/build/_deps/$d-src" ] && deps+=("-DFETCHCONTENT_SOURCE_DIR_$(echo $d | tr a-z A-Z)=$REPO/build/_deps/$d-src"); done
cmake -S "$REPO" -B "$dir/build" -G Ninja -DGT4_PGO_GENERATE=ON ${deps[@]+"${deps[@]}"} > "$dir/build.log" 2>&1 \
    && cmake --build "$dir/build" --target ps2runtime gt4runner gt4hooks >> "$dir/build.log" 2>&1 || die "the build failed, see $dir/build.log"

# The window leaves through _Exit, which skips the atexit that writes the profile: this one writes it first.
echo '#include <unistd.h>
int __llvm_profile_write_file(void);
void _Exit(int code) { __llvm_profile_write_file(); _exit(code); }' > "$dir/exit.c"
clang -O2 -mmacosx-version-min=14.0 -c "$dir/exit.c" -o "$dir/exit.o"
RELINK_BUILD="$dir/build" RELINK_ARGS="$dir/exit.o -fprofile-generate" "$REPO/tools/relink.sh" "$dir"
rm -rf "$dir/GT4.app"
cp -R "$GAME/build/GT4.app" "$dir/GT4.app"
cp "$dir/gt4-run" "$dir/GT4.app/Contents/MacOS/gt4-run"
codesign --force --deep -s - "$dir/GT4.app" 2> /dev/null

mkdir "$GAME/run.lock" 2> /dev/null || die "run.lock is held by PID $(cat "$GAME/run.lock/pid" 2> /dev/null)"
echo $$ > "$GAME/run.lock/pid"
trap 'rm -r "$GAME/run.lock"' EXIT
rm -f "$dir"/*.profraw
echo "$RUNS" | while read -r state frames press; do
    name=$(basename "$state") args=()
    [ "$press" = - ] || args=(--press "$press:cross:4000")
    cp "$GAME/memcard.ps2" "$dir/card.ps2"  # never the player's own card
    open -n -W --env PS2_SCALE=2.5 --env PS2_HW_COLOR32=1 --env "LLVM_PROFILE_FILE=$dir/$name.profraw" ${CFFIXED_USER_HOME:+--env "CFFIXED_USER_HOME=$CFFIXED_USER_HOME"} \
        --stdout "$dir/$name.log" --stderr "$dir/$name.log" -a "$dir/GT4.app" --args "$GAME/core.elf" --disc "$GAME/disc.iso" --memcard "$dir/card.ps2" \
        --progressive --widescreen --load-state "$STATES/$state.state" ${args[@]+"${args[@]}"} --window --fullscreen --upscale metalfx \
        --sharpen 50 --bloom 100 --grain 50 --crt 50 --run "$frames" < /dev/null
    [ -s "$dir/$name.profraw" ] || die "$name wrote no profile, see $dir/$name.log"
    echo "pgo: $name, $frames frames"
done
rm -f "$dir/card.ps2"
xcrun llvm-profdata merge -o "$out" "$dir"/*.profraw
echo "pgo: $out ($(xcrun llvm-profdata show "$out" | sed -n 's/^Total functions: //p') functions)"
