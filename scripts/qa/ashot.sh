#!/bin/bash
# Captura da tela do Android em build/qa/a.png (+ a_s.png reduzida 50%).
D="$(cd "$(dirname "$0")/../.." && pwd)/build/qa"; mkdir -p "$D"
adb exec-out screencap -p > "$D/a.png" && magick "$D/a.png" -resize 50% "$D/a_s.png"
