#!/usr/bin/env bash
# Builds the Windows x64 Dev installer on Linux (x86_64-pc-windows-gnu, mingw-w64, NSIS).
# Needs: rustup target x86_64-pc-windows-gnu, x86_64-w64-mingw32-gcc on PATH, makensis, cargo-tauri, python3.
# Writes .local/launcher-windows/MakoClient-Dev-<version>-windows-x64-setup.exe and the portable zip.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
target=x86_64-pc-windows-gnu
out="$root/.local/launcher-windows"
conf="$root/crates/mako-launcher/tauri.conf.json"
version="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$conf")"
name="MakoClient-Dev-$version-windows-x64"

unset MAKO_UPDATE_ENDPOINT MAKO_UPDATE_PUBKEY TAURI_SIGNING_PRIVATE_KEY
export TAURI_CONFIG="$(python3 - "$conf" <<'EOF'
import json, sys
config = json.load(open(sys.argv[1]))
windows = config["app"]["windows"]
for window in windows:
    window["title"] = "Mako Launcher Dev"
print(json.dumps({"productName": "Mako Launcher Dev", "identifier": "eu.makomc.launcher.dev", "app": {"windows": windows}}))
EOF
)"

cd "$root"
target_dir="$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')"
build_dir="$target_dir/$target/release"
cargo build --release --target "$target" -p mako-client -p mako-launcher --features mako-client/dev,mako-launcher/dev

stage="$out/$name"
rm -rf "$stage" "$out/$name.zip"
mkdir -p "$stage"
cp "$build_dir/mako-launcher.exe" "$build_dir/mako-client.exe" "$root/THIRD_PARTY_NOTICES.md" "$stage/"
if [ -f "$build_dir/WebView2Loader.dll" ]; then cp "$build_dir/WebView2Loader.dll" "$stage/"; fi
python3 -m zipfile -c "$out/$name.zip" "$stage"/*

override="$out/tauri.windows.json"
python3 - "$build_dir/mako-client.exe" "$override" <<'EOF'
import json, os, sys
client, path = sys.argv[1], sys.argv[2]
config = {
    "bundle": {"active": True, "targets": ["nsis"], "resources": {client: "mako-client.exe"}},
    "productName": "Mako Launcher Dev",
    "identifier": "eu.makomc.launcher.dev",
}
config["app"] = json.loads(os.environ["TAURI_CONFIG"])["app"]
json.dump(config, open(path, "w"))
EOF
(cd crates/mako-launcher && cargo tauri build --target "$target" --bundles nsis --config "$override" --features dev)
setup="$(ls -t "$build_dir"/bundle/nsis/*-setup.exe | head -n 1)"
cp "$setup" "$out/$name-setup.exe"
echo "Installer: $out/$name-setup.exe"
echo "Portable zip: $out/$name.zip"
