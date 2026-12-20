#!/bin/bash
# Captura da VM Windows em build/qa/v.ppm (+ v.png 60%).
D="$(cd "$(dirname "$0")/../.." && pwd)/build/qa"; mkdir -p "$D"
DOM="${1:-chronos-win11}"
virsh -c qemu:///system screenshot "$DOM" "$D/v.ppm" >/dev/null && magick "$D/v.ppm" -resize 60% "$D/v.png"
