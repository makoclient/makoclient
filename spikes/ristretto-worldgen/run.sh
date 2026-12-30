#!/usr/bin/env bash
set -uo pipefail
heap="$1"
here="$(cd "$(dirname "$0")" && pwd)"
work="$RUNNER_TEMP/spike"
mkdir -p "$work"
cd "$work"
if [[ "${MAKO_ACCEPT_EULA:-}" != "1" ]]; then
  echo "Re-run with MAKO_ACCEPT_EULA=1 if you accept the Minecraft EULA (https://aka.ms/MinecraftEULA)." >&2
  exit 1
fi
meta="$(curl -fsSL https://piston-meta.mojang.com/mc/game/version_manifest_v2.json | jq -r '.versions[] | select(.id == "1.21.11") | .url')"
read -r url sha < <(curl -fsSL "$meta" | jq -r '.downloads.server | "\(.url) \(.sha1)"')
curl -fsSL "$url" -o server.jar
echo "$sha  server.jar" | sha1sum -c - || exit 1
harness="$here/target/release/ristretto-worldgen-spike"
jar="$work/server.jar"

world() {
  mkdir -p "$1"
  echo "eula=true" > "$1/eula.txt"
  printf '%s\n' "server-port=$2" online-mode=false level-seed=20261230 view-distance=8 simulation-distance=8 \
    max-tick-time=-1 pause-when-empty-seconds=0 use-native-transport=false spawn-monsters=false > "$1/server.properties"
}

mkdir -p data-java data-ristretto
echo "== data generator, real Java"
(cd data-java && /usr/bin/time -v java -Xmx"$heap" -DbundlerMainClass=net.minecraft.data.Main -jar "$jar" --reports --output out) > datagen-java.log 2>&1
echo "exit $?"; grep -E "Elapsed|Maximum resident" datagen-java.log
echo "== data generator, Ristretto"
(cd data-ristretto && SPIKE_DUMP_CDS=1 /usr/bin/time -v timeout 1200 "$harness" "$heap" "$jar" -DbundlerMainClass=net.minecraft.data.Main --reports --output out) > datagen-ristretto.log 2>&1
echo "exit $?"; grep -E "harness|Elapsed|Maximum resident" datagen-ristretto.log | cut -c1-600
tail -n 40 datagen-ristretto.log | cut -c1-400
echo "== data generator output, difference"
find data-java/out -type f -not -path '*/.cache/*' | wc -l
find data-ristretto/out -type f -not -path '*/.cache/*' | wc -l
diff -rq -x .cache data-java/out data-ristretto/out | tail -n 5 && echo "diff finished"
du -sh ~/.ristretto 2>/dev/null

world java-a 25601
world java-b 25602
world ristretto 25603
echo "== server, real Java"
python3 "$here/drive.py" java-a java-a 600 java -Xmx"$heap" -jar "$jar" nogui
python3 "$here/drive.py" java-b java-b 600 java -Xmx"$heap" -jar "$jar" nogui
echo "== server, Ristretto"
python3 "$here/drive.py" ristretto ristretto 1500 "$harness" "$heap" "$jar" nogui
grep -vE "\[Server\] C-?[0-9]" ristretto.log | tail -n 80 | cut -c1-400
echo "== chunks"
python3 "$here/compare.py" java-a/world java-b/world ristretto/world
