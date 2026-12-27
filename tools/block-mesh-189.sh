#!/bin/bash
# Compares our 1.8.9 block meshes with the real client's: see docs/block-mesh-oracle.md.
#   tools/block-mesh-189.sh            compares, recording first if there is no recording
#   tools/block-mesh-189.sh --record   records again (opens the real client for about 40 seconds)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
[ -x "$(command -v cygpath)" ] && root="$(cygpath -m "$root")"
recording="$root/oracle-traces/block-mesh-189.bin.gz"
if [ "${1:-}" = "--record" ] || [ ! -f "$recording" ]; then
    "$root/tools/oracle-189/gradlew" -p "$root/tools/oracle-189" --console=plain -q runClient -PmeshOut="$recording"
fi
cargo test --manifest-path "$root/Cargo.toml" -p mako-difftest --test mesh_189 -- --ignored
