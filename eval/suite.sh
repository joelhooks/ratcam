#!/usr/bin/env bash
# The fixed eval suite: the rig sheet (the concept contact sheet's layout, every panel from the
# live session), each panel as its own PNG, and the full editor window.
#   eval/suite.sh OUT_DIR [path/to/ratcam-td]
set -euo pipefail
out=${1:?usage: eval/suite.sh OUT_DIR [ratcam-td]}
bin=${2:-target/release/ratcam-td}
mkdir -p "$out/panels"
RATCAM_PANELS_DIR="$out/panels" "$bin" --snap "$out/sheet.png" --scene rig-sheet --size 2000x1125 --scale 1.2 > "$out/sheet.log" 2>&1
"$bin" --snap "$out/editor.png" --scene eval-editor --size 1440x900 --scale 2 > "$out/editor.log" 2>&1
echo "$out/sheet.png $out/editor.png $(ls "$out/panels" | wc -l) panels"
