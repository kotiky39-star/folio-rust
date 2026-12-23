#!/bin/sh
# Real Slint software frames and pointer events; no emulator, APK or network.
# Pass an optional output directory to keep the screenshots for inspection.
set -eu
out=
if [ "$#" -gt 0 ]; then
    mkdir -p "$1"
    out=$(cd "$1" && pwd)
fi
cd "$(dirname "$0")/.."
for size in 320x640 393x800 430x932 640x320 800x393 932x430; do
    echo "Folio viewport: $size"
    if [ -n "$out" ]; then
        FOLIO_FRAME_DIR="$out/$size"
        export FOLIO_FRAME_DIR
    fi
    FOLIO_FRAME_SIZE="$size" cargo test --locked --offline -p svecha --lib \
        frame_tests::software_frames_show_distinct_catalog_reader_and_theme_at_phone_width -- --exact
done
