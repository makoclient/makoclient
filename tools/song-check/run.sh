#!/bin/bash
# usage (inside dbus-run-session): run.sh NAME VERSION PLAN MODS
# Plays made-up songs to the real game on a virtual screen and keeps the pictures and logs in out/NAME.
set -u
name=$1 version=$2 plan=$3 mods=$4
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
out="$root/out/$name"
data="$RUNNER_TEMP/song data"
config="$RUNNER_TEMP/config-$name"
mkdir -p "$out" "$config/mods"
export DISPLAY=":$((100 + RANDOM % 400))"
Xvfb "$DISPLAY" -screen 0 "${SCREEN:-1600x900}x24" > "$out/xvfb.log" 2>&1 &
screen=$!
sleep 2
openbox > /dev/null 2>&1 &
python3 "$here/service.py" "$data/answers.json" > "$out/service.log" 2>&1 &
service=$!
python3 "$here/player.py" "$out" "$data/$plan" > "$out/player.log" 2>&1 &
player=$!
sleep 1
printf '%s' "$mods" > "$config/mods/offline-MakoDev.json"
printf 'fullscreen:true\npauseOnLostFocus:false\nrenderDistance:8\nmaxFps:60\nenableVsync:false\nguiScale:2\ntutorialStep:none\n' > "$config/options.txt"
export MAKO_CONFIG_DIR="$config" MAKO_MINECRAFT_DIR="$HOME/.minecraft"
export MAKO_LYRICS_ADDRESS="http://127.0.0.1:8099/api/search"
case "$version" in
  1.8.9) args=(--singleplayer); export MAKO_CHECK_PLACE="-24 79 -26 0 -9" ;;
  *) args=(--game-version "$version" --host --host-port "$((27000 + RANDOM % 900))") ;;
esac
timeout 600 "$root/target/release/mako-client" "${args[@]}" --name MakoDev > "$out/client.log" 2>&1 &
client=$!
if [ "${QUIET:-}" = 1 ]; then
  sleep 60
  import -window root "$out/01-quiet.png"
  grep -c "asked" "$out/player.log" > /dev/null && echo "$name: the player WAS asked" || echo "$name: the player was not asked"
  kill "$player"
else
  wait "$player"
fi
if kill -0 "$client" 2>/dev/null; then echo "$name: the game still runs at the end"; else echo "$name: FAILED, the game ended early"; fi
ps -L -o comm= -p "$(pgrep -f 'target/release/mako-client' | tail -1)" 2>/dev/null | sort | uniq -c | sort -rn | head -30 > "$out/threads.log"
kill "$client" 2>/dev/null
wait "$client" 2>/dev/null
kill "$service" "$screen" 2>/dev/null
echo "== $name: what the lyrics service was sent"
cat "$out/service.log"
echo "== $name: what the player saw"
cat "$out/player.log"
echo "== $name: names of songs in the log of the game (there must be none)"
grep -inE "lantern|ferry|harbor channel|does not fit" "$out/client.log" && echo "FOUND A SONG IN THE LOG" || echo none
echo "== $name: warnings of the game"
grep -iE "warn|error|panic" "$out/client.log" | head -20
