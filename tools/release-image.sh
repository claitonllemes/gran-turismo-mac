#!/bin/zsh
# The release image (launcher/examples/release_image.rs): opens its GPUI window and captures it with
# screencapture -l, a Retina PNG. Usage: tools/release-image.sh <version> <out.png> [col,row,cols,rows]
# With a card (the arguments of its card() call), <out.png> is only that card, at most 640 px on its long side:
# check a change on the card it touched instead of reading the whole 3200 x 1800 poster.
# The image is never committed: it waits in GT4-dev/release-<version>/ for the release notes.
set -e
[[ $# -eq 2 || $# -eq 3 ]] || { echo "usage: $0 <version> <out.png> [col,row,cols,rows]" >&2; exit 2; }
here=${0:A:h}/..
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
(cd "$here/launcher" && cargo build --example release_image 2>&1 | tail -3)
"$here/launcher/target/debug/examples/release_image" "$1" 20 &
pid=$!
trap 'kill $pid 2>/dev/null' EXIT
id=""
for _ in {1..30}; do
  sleep 0.5
  id=$(swift -e '
import CoreGraphics
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
for w in list where (w[kCGWindowOwnerName as String] as? String) == "release_image" {
  if let n = w[kCGWindowNumber as String] as? Int, let b = w[kCGWindowBounds as String] as? [String: Any], (b["Width"] as? Double ?? 0) > 1000 { print(n); break }
}' 2>/dev/null)
  [[ -n "$id" ]] && break
done
[[ -n "$id" ]] || { echo "release-image: window not found" >&2; exit 1; }
sleep 3  # the images decode and the first frames draw
screencapture -x -o -l "$id" "$2"
if [[ -n "$3" ]]; then
  # The grid of release_image.rs (W 1600, M 44, G 16, 12 x 6), doubled for Retina.
  read x y w h < <(awk -F, '{ cw = (1600 - 88 - 176) / 12; rh = (900 - 88 - 80) / 6
    printf "%d %d %d %d\n", 2 * (44 + $1 * (cw + 16)), 2 * (44 + $2 * (rh + 16)),
      2 * ($3 * cw + ($3 - 1) * 16), 2 * ($4 * rh + ($4 - 1) * 16) }' <<< "$3")
  sips -c "$h" "$w" --cropOffset "$y" "$x" "$2" >/dev/null
  sips -Z 640 "$2" >/dev/null
fi
echo "release-image: $2 (window $id)"
