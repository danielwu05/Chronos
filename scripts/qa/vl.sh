#!/usr/bin/env bash
# vl.sh dump|click "texto" [n]|set "campo" "valor" — tela do Chronos na VM Linux release (AT-SPI). Ver vl-at.py.
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
IP="$(bash "$ROOT/scripts/vm-linux-run.sh" ip)"
scp -q "$ROOT/scripts/qa/vl-at.py" "tester@$IP:vl-at.py"
args=""; for x in "$@"; do args="$args $(printf '%q' "$x")"; done
bash "$ROOT/scripts/vm-linux-run.sh" ssh "python3 ~/vl-at.py $args"
