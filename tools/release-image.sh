#!/bin/zsh
# The release image (launcher/examples/release_image.rs): opens its GPUI window and captures it with
# screencapture -l, a Retina PNG. Usage: tools/release-image.sh <version> <out.png>
# The image is never committed: it waits in GT4-dev/release-<version>/ for the release notes.
set -e
[[ $# -eq 2 ]] || { echo "usage: $0 <version> <out.png>" >&2; exit 2; }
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
echo "release-image: $2 (window $id)"
