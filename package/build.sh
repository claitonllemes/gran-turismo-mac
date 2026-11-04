#!/bin/bash
# Gera o Gran Turismo 4.app e o DMG em build/package/.
#
# O app leva o kit do motor em Contents/Resources/kit: recompiladores, Ninja,
# runtime, runner, SDL2 e wgpu-native. No Mac do jogador a preparação só
# precisa das Xcode Command Line Tools.
set -euo pipefail

cd "$(dirname "$0")/.."
out="$PWD/build/package"
app_name="Gran Turismo 4"

echo "== kit do motor"
cargo run --release --quiet --manifest-path prep/Cargo.toml -- kit "$out"
# O ld assina os binários só para o ld ("linker-signed"); o app leva
# assinaturas ad hoc de verdade, que o selo do pacote confere.
codesign --force --sign - "$out"/kit/bin/*

echo "== app"
version=$(sed -n 's/^  "version": "\(.*\)",$/\1/p' launcher/src-tauri/tauri.conf.json)
build=$(git rev-list --count HEAD)
config=$(printf '{"bundle":{"active":true,"targets":["app"],"resources":{"%s/kit/":"kit/"},"macOS":{"signingIdentity":"-","bundleVersion":"%s"}}}' "$out" "$build")
(cd launcher && bun install --frozen-lockfile && bun tauri build --bundles app --config "$config")
app="$out/$app_name.app"
rm -rf "$app"
ditto "launcher/src-tauri/target/release/bundle/macos/$app_name.app" "$app"
codesign --verify --deep --strict "$app"

echo "== DMG"
stage="$out/dmg"
rm -rf "$stage"
mkdir -p "$stage"
ditto "$app" "$stage/$app_name.app"
ln -s /Applications "$stage/Applications"
dmg="$out/$app_name $version.dmg"
rm -f "$dmg"
hdiutil create -quiet -volname "$app_name" -srcfolder "$stage" -format UDZO "$dmg"
rm -rf "$stage"

echo
echo "Pronto: $app"
echo "        $dmg ($(du -h "$dmg" | cut -f1 | tr -d ' '))"
