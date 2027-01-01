#!/bin/sh
# Installs or updates Mako Client on Linux or macOS for the current user (no root):
#   curl -fsSL https://makoclient.com/install.sh | sh
# Downloads the newest AppImage from https://github.com/makoclient/makoclient/releases, checks its
# SHA-256, keeps it as ~/.local/share/mako-client/MakoClient.AppImage (one file, so the launcher can
# update itself) and adds Mako Launcher to the application menu. Without FUSE the AppImage runs by
# unpacking itself to a temporary folder on each start. Run this again to reinstall.
# Remove: rm -rf ~/.local/share/mako-client ~/.local/bin/mako-launcher
# ~/.local/share/applications/eu.makomc.launcher.desktop
# On macOS (not tested on a Mac yet) it downloads the newest universal disk image instead, checks its SHA-256 and
# copies Mako Client.app to /Applications, or to ~/Applications if that is not writable. A build made with the
# macOS update key updates itself; for any other build run this again. Remove: delete Mako Client.app.
set -eu

repo="makoclient/makoclient"
home_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
dest="$home_dir/mako-client"
bin="$HOME/.local/bin"
apps="$home_dir/applications"

say() { printf '%s\n' "$*"; }
fail() { say "mako: $*" >&2; exit 1; }

case "$(uname -s)" in
  Linux) os=linux; system=Linux ;;
  Darwin) os=macos; system=macOS ;;
  *) fail "this installer is for Linux and macOS. Windows: https://makoclient.com/download" ;;
esac
if [ "$os" = macos ]; then
  # One disk image for Apple silicon and Intel.
  sums=SHA256SUMS-macos
  asset='-macos-universal\.dmg'
else
  case "$(uname -m)" in
    x86_64 | amd64) arch=x86_64; sums=SHA256SUMS-linux ;;
    aarch64 | arm64) arch=aarch64; sums=SHA256SUMS-linux-aarch64 ;;
    *) fail "Mako Client has Linux builds for x86_64 and ARM64 only ($(uname -m) is not supported)." ;;
  esac
  asset="-linux-$arch\.AppImage"
fi

if command -v curl >/dev/null 2>&1; then
  get() { curl -fsSL --proto '=https' --tlsv1.2 "$1"; }
  save() { curl -fL --proto '=https' --tlsv1.2 --progress-bar -o "$2" "$1"; }
elif command -v wget >/dev/null 2>&1; then
  get() { wget -qO- --https-only "$1"; }
  save() { wget -q --show-progress --https-only -O "$2" "$1"; }
else
  fail "curl or wget is needed."
fi
if [ "$os" = macos ]; then
  sha256_check() { shasum -a 256 -c - >/dev/null; }
else
  command -v sha256sum >/dev/null 2>&1 || fail "sha256sum is needed (coreutils)."
  sha256_check() { sha256sum -c --status -; }
fi

say "Looking for the newest Mako Client release..."
releases="$(get "https://api.github.com/repos/$repo/releases?per_page=20")" || fail "cannot reach GitHub."
# Files of a pre-release are still being tested, so the newest full release counts. "prerelease" stands before the files.
url="$(printf '%s\n' "$releases" | grep -oE '"prerelease": *(true|false)|"browser_download_url": *"[^"]*"' |
  awk '/^"prerelease"/ { full = /false/; next } full' |
  grep -o "\"https://github.com/$repo/releases/download/[^\"]*$asset\"" | head -n1 | tr -d '"')"
[ -n "$url" ] || fail "no $system build found. A new version may be building right now: try again in a few minutes. Releases: https://github.com/$repo/releases"
sums_url="${url%/*}/$sums"
file="${url##*/}"

tmp="$(mktemp -d)"
mounted=""
cleanup() {
  [ -z "$mounted" ] || hdiutil detach "$mounted" -quiet || true
  rm -rf "$tmp"
}
trap cleanup EXIT INT TERM
say "Downloading $file"
save "$url" "$tmp/$file"
get "$sums_url" > "$tmp/$sums" || fail "cannot download the checksum file."
(cd "$tmp" && grep " $file\$" "$sums" | sha256_check) || fail "checksum mismatch, the download is broken or was changed. Nothing was installed."
say "Checksum OK."

if [ "$os" = macos ]; then
  mkdir "$tmp/mount"
  hdiutil attach "$tmp/$file" -nobrowse -readonly -mountpoint "$tmp/mount" -quiet || fail "cannot open the disk image."
  mounted="$tmp/mount"
  app="Mako Client.app"
  [ -d "$mounted/$app" ] || fail "the disk image holds no $app."
  target=/Applications
  [ -w "$target" ] || target="$HOME/Applications"
  mkdir -p "$target"
  rm -rf "$target/$app.new"
  ditto "$mounted/$app" "$target/$app.new" || fail "cannot copy the app to $target."
  rm -rf "${target:?}/$app"
  mv "$target/$app.new" "$target/$app"
  say ""
  say "Mako Client is installed. Open it from $target. If the app does not offer updates itself, run this installer again."
  exit 0
fi

chmod +x "$tmp/$file"
# Unpack once only to take the icon out; the launcher runs from the AppImage file itself.
(cd "$tmp" && "./$file" --appimage-extract >/dev/null) || fail "cannot unpack the AppImage."
[ -x "$tmp/squashfs-root/AppRun" ] || fail "the AppImage has no AppRun."

mkdir -p "$home_dir" "$bin" "$apps"
rm -rf "$dest.new"
mkdir -p "$dest.new"
mv "$tmp/$file" "$dest.new/MakoClient.AppImage"
icon_src="$tmp/squashfs-root/.DirIcon"
[ -e "$icon_src" ] || icon_src="$(find "$tmp/squashfs-root" -maxdepth 1 -name '*.png' | head -n1)"
if [ -n "$icon_src" ]; then cp -L "$icon_src" "$dest.new/icon.png" 2>/dev/null || true; fi
rm -rf "$dest"
mv "$dest.new" "$dest"

cat > "$bin/mako-launcher" <<EOF
#!/bin/sh
# Runs Mako Launcher from its AppImage. Without FUSE the AppImage unpacks itself for each start.
if [ ! -e /dev/fuse ] || ! { command -v fusermount3 >/dev/null 2>&1 || command -v fusermount >/dev/null 2>&1; }; then
  export APPIMAGE_EXTRACT_AND_RUN=1
fi
# The launcher replaces this file when it updates; set the path in case the runtime does not.
export APPIMAGE="$dest/MakoClient.AppImage"
exec "$dest/MakoClient.AppImage" "\$@"
EOF
chmod +x "$bin/mako-launcher"

icon="$dest/icon.png"
cat > "$apps/eu.makomc.launcher.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Mako Launcher
Comment=Free, open-source Minecraft client for 1.8.9 PvP and 1.21.11
Exec=$bin/mako-launcher
Icon=$icon
Terminal=false
Categories=Game;
StartupWMClass=mako-launcher
EOF
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$apps" >/dev/null 2>&1 || true

say ""
say "Mako Client is installed. Open Mako Launcher from your application menu, or run: mako-launcher"
case ":$PATH:" in *":$bin:"*) ;; *) say "(Add $bin to your PATH to start it from a terminal.)" ;; esac
say "The launcher updates itself from now on."
